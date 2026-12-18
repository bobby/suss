//! Native mixed-record/error/cancellation retirement corpus.
use super::*;
#[derive(
    Debug,
    Clone,
    PartialEq,
    wasmtime::component::ComponentType,
    wasmtime::component::Lift,
    wasmtime::component::Lower,
)]
#[component(record)]
struct Packet {
    wide: u64,
    signed: i64,
    label: String,
    points: Vec<u64>,
    maybe: Option<(u64, String)>,
}
fn packet_value(packet: &Packet) -> Val {
    Val::Record(vec![
        ("wide".into(), Val::U64(packet.wide)),
        ("signed".into(), Val::S64(packet.signed)),
        ("label".into(), Val::String(packet.label.clone())),
        (
            "points".into(),
            Val::List(packet.points.iter().copied().map(Val::U64).collect()),
        ),
        (
            "maybe".into(),
            Val::Option(
                packet
                    .maybe
                    .as_ref()
                    .map(|(n, s)| Box::new(Val::Tuple(vec![Val::U64(*n), Val::String(s.clone())]))),
            ),
        ),
    ])
}
const MIXED_SCOPE_WIT: &str = r#"package test:mixed-retirement@1.0.0;
interface data { record packet { wide:u64, signed:s64, label:string, points:list<u64>, maybe:option<tuple<u64,string>>, } }
interface operations { use data.{packet}; work:async func(value:packet,mode:u32)->result<packet,string>; }
interface sync-ops { use data.{packet}; prepare:func(value:packet,stage:u32,mode:u32)->result<packet,string>; mark:func(text:string)->string; }
world api {
 import data; import wire:operations; import sync:sync-ops; use data.{packet};
 import stamp:async func(text:string)->string;
 export run:async func(value:packet,mode:u32,scope:u32)->result<packet,string>;
}"#;
const MIXED_SCOPE_SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(def trace 0)
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) (host/mark "startup")))
(defn run [packet mode scope]
 (future
  (if (and (== initialized 1) (= marker "sync|startup")) nil (throw "initializer replay"))
  (if (== mode 6)
   (suss.result/ok (assoc packet :wide trace))
   (do
    (if (== trace scope) nil (throw "finally count changed"))
    (let [initial (host/prepare packet 0 mode)
          cleanup (host/stamp (str "cleanup|" (:label packet)))]
     (try
      (if (suss.result/err? initial)
       initial
       (let [dependency (host/work (suss.result/value initial) mode)]
        (if (or (== mode 2) (== mode 3) (== mode 5)) (suss.async/cancel! dependency) nil)
        (if (== mode 5) (throw 12345) nil)
        (let [result (await dependency)]
         (if (suss.result/ok? result)
          (let [reply (host/prepare (suss.result/value result) 1 mode)]
           (suss.result/ok (assoc (suss.result/value reply) :points (conj (:points (suss.result/value reply)) scope))))
          result))))
      (catch :default error
       (if (== mode 5)
        (if (= error 12345) (suss.result/err "source-error") (throw error))
        (suss.result/err "cancelled")))
      (finally
       (if (= (await cleanup) (str "returned|" (:label packet))) nil (throw "cleanup provider routing"))
       (let [done (host/prepare (assoc packet :label (str (:label packet) "|cleanup")) 2 mode)]
        (if (and (suss.result/ok? done) (= (:label (suss.result/value done)) (str (:label packet) "|cleanup|sync2"))) nil (throw "sync cleanup routing")))
       (if (= (host/mark (str "retired|" scope)) (str "sync|retired|" scope)) nil (throw "sync retirement routing"))
       (set! trace (+ trace 1)))))))))"#;
#[derive(Default)]
struct Retirement {
    starts: [AtomicUsize; 2],
    drops: [AtomicUsize; 2],
    returns: [AtomicUsize; 2],
    collections: AtomicUsize,
    pending_polls: [AtomicUsize; 2],
    sync_calls: [AtomicUsize; 3],
    marks: AtomicUsize,
    sync_collections: AtomicUsize,
}
struct RetirementOperation(Arc<Retirement>, usize);
impl Drop for RetirementOperation {
    fn drop(&mut self) {
        self.0.drops[self.1].fetch_add(1, Ordering::SeqCst);
    }
}
async fn suspend_once(state: &Retirement, provider: usize) {
    let mut first = true;
    std::future::poll_fn(|cx| {
        state.pending_polls[provider].fetch_add(1, Ordering::SeqCst);
        if first {
            first = false;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
}
#[test]
fn mixed_composite_calls_retire_ten_thousand_varied_scopes_and_cross_provider_cleanup() {
    const SCOPES: usize = 10_000;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, MIXED_SCOPE_SOURCE).unwrap();
    std::fs::write(&wit, MIXED_SCOPE_WIT).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![
            ("sync#mark".into(), Symbol::namespaced("host", "mark")),
            ("sync#prepare".into(), Symbol::namespaced("host", "prepare")),
        ],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "stamp".into(),
                source: Symbol::namespaced("host", "stamp"),
            },
            AsyncImportMapping {
                wit_name: "wire#work".into(),
                source: Symbol::namespaced("host", "work"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("mixed-retirement-{kind}");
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
        assert_eq!(
            names,
            ["stamp", "sync", "test:mixed-retirement/data@1.0.0", "wire"]
        );
        let state = Arc::new(Retirement::default());
        let expected = Arc::new(Mutex::new(None::<(Packet, u32, usize)>));
        let mut linker = Linker::new(engine());
        linker.instance("test:mixed-retirement/data@1.0.0").unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .instance("sync")
            .unwrap()
            .func_new("prepare", move |mut context, _, params, results| {
                let (packet, mode, _) = input.lock().unwrap().clone().unwrap();
                let stage = match params.get(1) {
                    Some(Val::U32(stage)) => *stage as usize,
                    _ => panic!("stage type"),
                };
                assert!(stage < 3);
                let mut argument = packet;
                if stage == 1 {
                    assert!(matches!(mode, 0 | 3));
                    argument.wide += 2;
                    argument.signed -= 2;
                    argument.label.push_str("|sync0|host");
                } else if stage == 2 {
                    argument.label.push_str("|cleanup");
                }
                assert_eq!(
                    params,
                    &[
                        packet_value(&argument),
                        Val::U32(stage as u32),
                        Val::U32(mode)
                    ]
                );
                host.sync_calls[stage].fetch_add(1, Ordering::SeqCst);
                context.as_context_mut().gc(None)?;
                host.sync_collections.fetch_add(1, Ordering::SeqCst);
                argument.wide += 1;
                argument.signed -= 1;
                argument.label.push_str(&format!("|sync{stage}"));
                results[0] = if stage == 0 && mode == 4 {
                    Val::Result(Err(Some(Box::new(Val::String("sync-error".into())))))
                } else {
                    Val::Result(Ok(Some(Box::new(packet_value(&argument)))))
                };
                Ok(())
            })
            .unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .instance("sync")
            .unwrap()
            .func_new("mark", move |mut context, _, params, results| {
                let call = host.marks.fetch_add(1, Ordering::SeqCst);
                let text = if let Some((_, _, scope)) = input.lock().unwrap().clone() {
                    assert_eq!(call, scope + 1);
                    assert_eq!(
                        host.returns[1].load(Ordering::SeqCst),
                        scope + 1,
                        "async cleanup precedes sync retirement"
                    );
                    format!("retired|{scope}")
                } else {
                    assert_eq!(call, 0);
                    "startup".into()
                };
                assert_eq!(params, &[Val::String(text.clone())]);
                context.as_context_mut().gc(None)?;
                host.sync_collections.fetch_add(1, Ordering::SeqCst);
                results[0] = Val::String(format!("sync|{text}"));
                Ok(())
            })
            .unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .instance("wire")
            .unwrap()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                let (mut packet, mode, _) = input.lock().unwrap().clone().unwrap();
                assert_ne!(mode, 4, "sync typed error bypasses async work");
                packet.wide += 1;
                packet.signed -= 1;
                packet.label.push_str("|sync0");
                assert_eq!(params, &[packet_value(&packet), Val::U32(mode)]);
                host.starts[0].fetch_add(1, Ordering::SeqCst);
                let operation = RetirementOperation(host.clone(), 0);
                let host = host.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if mode == 2 || mode == 5 {
                        std::future::pending::<()>().await;
                        unreachable!();
                    }
                    if mode != 3 {
                        suspend_once(&host, 0).await;
                    }
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    host.collections.fetch_add(1, Ordering::SeqCst);
                    packet.wide += 1;
                    packet.signed -= 1;
                    packet.label.push_str("|host");
                    results[0] = if mode == 1 {
                        Val::Result(Err(Some(Box::new(Val::String("host-error".into())))))
                    } else {
                        Val::Result(Ok(Some(Box::new(packet_value(&packet)))))
                    };
                    host.returns[0].fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .root()
            .func_new_concurrent("stamp", move |accessor, _, params, results| {
                let (packet, _, scope) = input.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[Val::String(format!("cleanup|{}", packet.label))]);
                host.starts[1].fetch_add(1, Ordering::SeqCst);
                let operation = RetirementOperation(host.clone(), 1);
                let host = host.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if scope % 3 != 0 {
                        suspend_once(&host, 1).await;
                    }
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    host.collections.fetch_add(1, Ordering::SeqCst);
                    results[0] = Val::String(format!("returned|{}", packet.label));
                    host.returns[1].fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(
            state.marks.load(Ordering::SeqCst),
            1,
            "sync Runtime initialization once"
        );
        let run = instance
            .get_typed_func::<(Packet, u32, u32), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let stats = (kind == "observed").then(|| {
            (
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap(),
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap(),
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap(),
            )
        });
        let (mut expected_starts, mut expected_returns, mut expected_posts) = (0, 0, 0);
        for scope in 0..SCOPES {
            // Payload(5), signed(7), nested length(11), presence(13), outcome(6)
            // vary independently; no numeric value comes from a JS oracle.
            let input = Packet {
                wide: [9007199254740993, u64::MAX - 3, 0, scope as u64, 123][scope % 5],
                signed: [
                    i64::MIN + 3,
                    i64::MAX,
                    0,
                    -17,
                    123456789,
                    -9007199254740993,
                    42,
                ][scope % 7],
                label: format!("scope{scope}λ\0𝄞"),
                points: (0..scope % 11).map(|n| u64::MAX - n as u64).collect(),
                maybe: (scope % 13 != 0)
                    .then(|| (u64::MAX - scope as u64, format!("nested{scope}𝄞"))),
            };
            let mode = (scope % 6) as u32;
            expected_starts += usize::from(mode != 4);
            expected_returns += usize::from(matches!(mode, 0 | 1 | 3));
            expected_posts += usize::from(matches!(mode, 0 | 3));
            *expected.lock().unwrap() = Some((input.clone(), mode, scope));
            let want = match mode {
                0 | 3 => {
                    let mut reply = input.clone();
                    reply.wide += 3;
                    reply.signed -= 3;
                    reply.label.push_str("|sync0|host|sync1");
                    reply.points.push(scope as u64);
                    Ok(reply)
                }
                1 => Err("host-error".into()),
                2 => Err("cancelled".into()),
                4 => Err("sync-error".into()),
                _ => Err("source-error".into()),
            };
            store.set_fuel(10_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input, mode, scope as u32))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, want, "{kind} scope{scope}");
            for provider in 0..2 {
                let count = if provider == 0 {
                    expected_starts
                } else {
                    scope + 1
                };
                assert_eq!(state.starts[provider].load(Ordering::SeqCst), count);
                assert_eq!(
                    state.drops[provider].load(Ordering::SeqCst),
                    count,
                    "native operation disposal before acknowledgement"
                );
            }
            assert_eq!(state.sync_calls[0].load(Ordering::SeqCst), scope + 1);
            assert_eq!(state.sync_calls[1].load(Ordering::SeqCst), expected_posts);
            assert_eq!(state.sync_calls[2].load(Ordering::SeqCst), scope + 1);
            assert_eq!(state.marks.load(Ordering::SeqCst), scope + 2);
            assert_eq!(
                state.sync_collections.load(Ordering::SeqCst),
                3 * (scope + 1) + expected_posts + 1
            );
            store.gc(None).unwrap();
            if let Some((canonical, roots, driver)) = stats {
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    128u64 << 32,
                    "both bounded journals empty"
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
            if (scope + 1) % 1000 == 0 {
                println!("mixed-retired={kind} scopes={}", scope + 1);
            }
        }
        assert_eq!(state.returns[0].load(Ordering::SeqCst), expected_returns);
        assert_eq!(state.returns[1].load(Ordering::SeqCst), SCOPES);
        assert_eq!(
            state.collections.load(Ordering::SeqCst),
            SCOPES + expected_returns
        );
        assert!(
            state
                .pending_polls
                .iter()
                .all(|count| count.load(Ordering::SeqCst) > 0)
        );
        let probe = Packet {
            wide: SCOPES as u64,
            signed: 0,
            label: "finally-count".into(),
            points: vec![],
            maybe: None,
        };
        store.set_fuel(10_000_000).unwrap();
        assert_eq!(
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (probe.clone(), 6, SCOPES as u32))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0,
            Ok(probe)
        );
        if let Some((canonical, roots, driver)) = stats {
            assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
            assert_eq!(
                drive(roots.call_async(&mut store, ())).unwrap().0,
                128u64 << 32
            );
            assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
        }
    }
}
