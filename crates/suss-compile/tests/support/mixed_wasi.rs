//! Explicit generic bindings over unmodified, locked WASI0.3.1 interfaces.
//! WIT source/license: vendor/wasi and docs/roadmap/wasi-wit-lock.json.
use super::*;
use std::sync::atomic::AtomicU64;

const CLOCKS: &str = include_str!("../../../../vendor/wasi/wasi-wit-0.3.1/clocks/clocks.wit");
const RANDOM: &str = include_str!("../../../../vendor/wasi/wasi-wit-0.3.1/random/random.wit");
const LOCK: &str = include_str!("../../../../docs/roadmap/wasi-wit-lock.json");
const MONOTONIC: &str = "wasi:clocks/monotonic-clock@0.3.1";
const CLOCK_TYPES: &str = "wasi:clocks/types@0.3.1";
const RANDOM_PROVIDER: &str = "wasi:random/random@0.3.1";
const WIT: &str = r#"package test:mixed-wasi;
world api {
 import wasi:clocks/types@0.3.1;
 import wasi:clocks/monotonic-clock@0.3.1;
 import wasi:random/random@0.3.1;
 export run:async func(seed:u64,when:u64,duration:u64,count:u32)->tuple<u64,u64,list<u8>>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(def seed (host/word))
(def startup-denied (try (host/wait-for 0) false (catch :default error true)))
(defn run [expected when duration count]
 (future
  (if (and startup-denied (== seed expected)) nil (throw "initialization changed"))
  (let [elapsed (host/wait-for duration) reached (host/wait-until when)]
   (await elapsed)
   (await reached)
   (list (host/now) seed (conj (host/bytes count) (host/resolution))))))"#;

#[test]
fn explicit_generic_wasi_clocks_and_random_preserve_all_selected_members() {
    use sha2::{Digest, Sha256};
    let lock: serde_json::Value = serde_json::from_str(LOCK).unwrap();
    for (name, text) in [("clocks/clocks.wit", CLOCKS), ("random/random.wit", RANDOM)] {
        assert_eq!(
            format!("{:x}", Sha256::digest(text.as_bytes())),
            lock["files"][name]["sha256"].as_str().unwrap()
        );
    }
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("wit");
    std::fs::create_dir_all(wit.join("deps/clocks")).unwrap();
    std::fs::create_dir_all(wit.join("deps/random")).unwrap();
    std::fs::write(wit.join("deps/clocks/clocks.wit"), CLOCKS).unwrap();
    std::fs::write(wit.join("deps/random/random.wit"), RANDOM).unwrap();
    std::fs::write(wit.join("api.wit"), WIT).unwrap();
    std::fs::write(&source, SOURCE).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![
            (
                format!("{RANDOM_PROVIDER}#get-random-bytes"),
                Symbol::namespaced("host", "bytes"),
            ),
            (
                format!("{MONOTONIC}#get-resolution"),
                Symbol::namespaced("host", "resolution"),
            ),
            (
                format!("{RANDOM_PROVIDER}#get-random-u64"),
                Symbol::namespaced("host", "word"),
            ),
            (
                format!("{MONOTONIC}#now"),
                Symbol::namespaced("host", "now"),
            ),
        ],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: format!("{MONOTONIC}#wait-for"),
                source: Symbol::namespaced("host", "wait-for"),
            },
            AsyncImportMapping {
                wit_name: format!("{MONOTONIC}#wait-until"),
                source: Symbol::namespaced("host", "wait-until"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        let name = format!("mixed-wasi-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_MIXED_IMPORT_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, [MONOTONIC, CLOCK_TYPES, RANDOM_PROVIDER]);
        let component_type = component.component_type();
        for (path, expected) in [
            (CLOCK_TYPES, vec!["duration"]),
            (
                MONOTONIC,
                vec![
                    "duration",
                    "get-resolution",
                    "mark",
                    "now",
                    "wait-for",
                    "wait-until",
                ],
            ),
            (RANDOM_PROVIDER, vec!["get-random-bytes", "get-random-u64"]),
        ] {
            let item = component_type
                .imports(engine())
                .find(|(name, _)| *name == path)
                .unwrap()
                .1;
            let wasmtime::component::types::ComponentItem::ComponentInstance(provider) = item.ty
            else {
                panic!("selected WASI provider")
            };
            let mut actual = provider
                .exports(engine())
                .map(|(name, _)| name.to_owned())
                .collect::<Vec<_>>();
            actual.sort();
            assert_eq!(actual, expected, "{path}: no member/type pruning");
        }
        let mut public = component_type
            .exports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        public.sort();
        assert_eq!(
            public,
            if kind == "original" {
                vec!["run"]
            } else {
                vec![
                    "async-ownership-stats",
                    "async-retirement-stats",
                    "canonical-stats",
                    "run",
                ]
            }
        );
        let order = Arc::new(Order::default());
        let clock = Arc::new(AtomicU64::new(9007199254740993));
        let current = Arc::new(Mutex::new(None::<(u64, u64, usize)>));
        let seed = Arc::new(Mutex::new(None::<u64>));
        let returned_bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let counts = Arc::new([
            AtomicUsize::new(0),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
        ]);
        let sync_gc = Arc::new(AtomicUsize::new(0));
        let sync_trace = Arc::new(Mutex::new(Vec::new()));
        let mut linker = Linker::new(engine());
        linker.instance(CLOCK_TYPES).unwrap();
        let (host, shared_clock, calls, collections, trace) = (
            order.clone(),
            clock.clone(),
            counts.clone(),
            sync_gc.clone(),
            sync_trace.clone(),
        );
        linker
            .instance(MONOTONIC)
            .unwrap()
            .func_new("now", move |mut context, _, params, results| {
                assert!(params.is_empty());
                assert_eq!(host.finished.lock().unwrap().len(), 2);
                calls[0].fetch_add(1, Ordering::SeqCst);
                trace.lock().unwrap().push("now");
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = Val::U64(shared_clock.load(Ordering::SeqCst));
                Ok(())
            })
            .unwrap();
        let (calls, collections, trace) = (counts.clone(), sync_gc.clone(), sync_trace.clone());
        linker
            .instance(MONOTONIC)
            .unwrap()
            .func_new("get-resolution", move |mut context, _, params, results| {
                assert!(params.is_empty());
                calls[1].fetch_add(1, Ordering::SeqCst);
                trace.lock().unwrap().push("resolution");
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = Val::U64(1);
                Ok(())
            })
            .unwrap();
        let (calls, collections, result) = (counts.clone(), sync_gc.clone(), seed.clone());
        linker
            .instance(RANDOM_PROVIDER)
            .unwrap()
            .func_new("get-random-u64", move |mut context, _, params, results| {
                assert!(params.is_empty());
                assert_eq!(
                    calls[2].fetch_add(1, Ordering::SeqCst),
                    0,
                    "initialization once"
                );
                let value = getrandom::u64().unwrap();
                *result.lock().unwrap() = Some(value);
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = Val::U64(value);
                Ok(())
            })
            .unwrap();
        let (calls, collections, input, output, trace) = (
            counts.clone(),
            sync_gc.clone(),
            current.clone(),
            returned_bytes.clone(),
            sync_trace.clone(),
        );
        linker
            .instance(RANDOM_PROVIDER)
            .unwrap()
            .func_new(
                "get-random-bytes",
                move |mut context, _, params, results| {
                    let count = input.lock().unwrap().unwrap().2;
                    assert_eq!(params, &[Val::U64(count as u64)]);
                    calls[3].fetch_add(1, Ordering::SeqCst);
                    trace.lock().unwrap().push("bytes");
                    let mut bytes = vec![0; count];
                    getrandom::fill(&mut bytes).unwrap();
                    *output.lock().unwrap() = bytes.clone();
                    context.as_context_mut().gc(None)?;
                    collections.fetch_add(1, Ordering::SeqCst);
                    results[0] = Val::List(bytes.into_iter().map(Val::U8).collect());
                    Ok(())
                },
            )
            .unwrap();
        for (name, until) in [("wait-for", false), ("wait-until", true)] {
            let (host, input, time) = (order.clone(), current.clone(), clock.clone());
            linker
                .instance(MONOTONIC)
                .unwrap()
                .func_new_concurrent(name, move |accessor, _, params, results| {
                    let (when, duration, _) = input.lock().unwrap().unwrap();
                    assert!(results.is_empty());
                    assert_eq!(params, &[Val::U64(if until { when } else { duration })]);
                    host.starts.fetch_add(1, Ordering::SeqCst);
                    host.wake();
                    let operation = Operation(host.clone());
                    let host = host.clone();
                    let time = time.clone();
                    Box::pin(async move {
                        let _operation = operation;
                        ready(&host, until).await;
                        if until {
                            time.fetch_max(when, Ordering::SeqCst);
                        } else {
                            time.fetch_add(duration, Ordering::SeqCst);
                        }
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        host.collections.fetch_add(1, Ordering::SeqCst);
                        finish(&host, until);
                        Ok(())
                    })
                })
                .unwrap();
        }
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(
            order.starts.load(Ordering::SeqCst),
            0,
            "async startup denial before provider effects"
        );
        assert_eq!(
            counts
                .iter()
                .map(|count| count.load(Ordering::SeqCst))
                .collect::<Vec<_>>(),
            [0, 0, 1, 0]
        );
        let seed = seed.lock().unwrap().unwrap();
        let run = instance
            .get_typed_func::<(u64, u64, u64, u32), ((u64, u64, Vec<u8>),)>(&mut store, "run")
            .unwrap();
        for scope in 0..6 {
            let base = 9007199254740993 + scope as u64 * 1000;
            let when = base + 31;
            let duration = (scope % 3) as u64;
            let count = [0, 1, 7][scope % 3];
            let until_first = scope % 2 == 1;
            clock.store(base, Ordering::SeqCst);
            *current.lock().unwrap() = Some((when, duration, count));
            order.starts.store(0, Ordering::SeqCst);
            order.label_first.store(until_first, Ordering::SeqCst);
            order.preferred_done.store(false, Ordering::SeqCst);
            order.finished.lock().unwrap().clear();
            sync_trace.lock().unwrap().clear();
            store.set_fuel(10_000_000).unwrap();
            let output = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (seed, when, duration, count as u32))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0;
            let mut bytes = returned_bytes.lock().unwrap().clone();
            bytes.push(1);
            assert_eq!(
                output,
                (when + if until_first { duration } else { 0 }, seed, bytes)
            );
            assert_eq!(*order.finished.lock().unwrap(), [until_first, !until_first]);
            assert_eq!(*sync_trace.lock().unwrap(), ["now", "bytes", "resolution"]);
            assert_eq!(order.drops.load(Ordering::SeqCst), 2 * (scope + 1));
            assert_eq!(
                counts
                    .iter()
                    .map(|count| count.load(Ordering::SeqCst))
                    .collect::<Vec<_>>(),
                [scope + 1, scope + 1, 1, scope + 1]
            );
            store.gc(None).unwrap();
            if kind == "observed" {
                let canonical = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    128u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(order.collections.load(Ordering::SeqCst), 12);
        assert_eq!(sync_gc.load(Ordering::SeqCst), 19);
    }
}
