//! Count real allocator entries as well as provider effects for invalid arguments.
use super::*;
#[path = "async_allocation_attempts.rs"]
mod attempts;
pub fn run() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:mixed-argument-guards;
world api {
 record packet { wide:u64,label:string,maybe:option<tuple<u64,string>>, }
 import prepare:func(value:packet,flag:bool)->packet;
 import work:async func(value:packet,flag:bool)->packet;
 export run:async func(mode:u32)->u32;
}"#,
    )
    .unwrap();
    std::fs::write(&source, r#"(ns app (:require [sync] [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def packet {:wide 18446744073709551615N :label "λ\u0000𝄞" :maybe [:some [18446744073709551615N "λ\u0000𝄞"]]})
(def initialized (sync/prepare packet false))
(def startup-rejected (try (do (host/work packet false) false) (catch :default error true)))
(def trace "")
(defn rejected? [f] (try (do (f) false) (catch :default error true)))
(defn run [mode]
 (future
  (if (== mode 0) 0
   (do
  (set! trace "")
  (let [sync-later (rejected? (fn [] (sync/prepare (do (set! trace (str trace "a")) packet) (do (set! trace (str trace "b")) :bad))))
        async-earlier (rejected? (fn [] (host/work (do (set! trace (str trace "c")) (assoc packet :wide -1)) (do (set! trace (str trace "d")) false))))
        sync-nested (rejected? (fn [] (sync/prepare (do (set! trace (str trace "e")) (assoc packet :maybe [:some [0]])) (do (set! trace (str trace "f")) false))))
        async-later (rejected? (fn [] (host/work (do (set! trace (str trace "g")) packet) (do (set! trace (str trace "h")) nil))))
        sync-earlier (rejected? (fn [] (sync/prepare (do (set! trace (str trace "i")) (assoc packet :wide -1)) (do (set! trace (str trace "j")) false))))
        async-nested (rejected? (fn [] (host/work (do (set! trace (str trace "k")) (assoc packet :maybe [:some [0]])) (do (set! trace (str trace "l")) false))))
        sync-arity (rejected? (fn [] (sync/prepare packet)))
        async-arity (rejected? (fn [] (host/work))) ]
   (if (and (= initialized packet) startup-rejected sync-later async-earlier sync-nested async-later sync-earlier async-nested sync-arity async-arity (= trace "abcdefghijkl"))
    (if (== mode 2)
     (let [prepared (sync/prepare packet false) reply (await (host/work prepared false)) finished (sync/prepare reply false)]
      (if (= finished packet) 1 (throw "wrong native packet")))
     0)
    (throw "mixed argument validation or source evaluation order changed")))))))"#).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![("prepare".into(), Symbol::namespaced("sync", "prepare"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "work".into(),
            source: Symbol::namespaced("host", "work"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let counted = attempts::instrument_canonical_allocator(&attempts::instrument(&observed));
    for (kind, bytes) in [
        ("original", original),
        ("observed", observed),
        ("counted", counted),
    ] {
        use sha2::{Digest, Sha256};
        let name = format!("mixed-argument-guards-{kind}");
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
        let sync_calls = Arc::new(AtomicUsize::new(0));
        let async_calls = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let packet = Val::Record(vec![
            ("wide".into(), Val::U64(u64::MAX)),
            ("label".into(), Val::String("λ\0𝄞".into())),
            (
                "maybe".into(),
                Val::Option(Some(Box::new(Val::Tuple(vec![
                    Val::U64(u64::MAX),
                    Val::String("λ\0𝄞".into()),
                ])))),
            ),
        ]);
        let mut linker = Linker::new(engine());
        let (expected, calls) = (packet.clone(), sync_calls.clone());
        linker
            .root()
            .func_new("prepare", move |mut store, _, params, results| {
                assert_eq!(params, &[expected.clone(), Val::Bool(false)]);
                calls.fetch_add(1, Ordering::SeqCst);
                store.gc(None)?;
                results[0] = expected.clone();
                Ok(())
            })
            .unwrap();
        let (expected, calls, dropped) = (packet.clone(), async_calls.clone(), drops.clone());
        linker
            .root()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                assert_eq!(params, &[expected.clone(), Val::Bool(false)]);
                calls.fetch_add(1, Ordering::SeqCst);
                let result = expected.clone();
                let dropped = dropped.clone();
                Box::pin(async move {
                    struct Operation(Arc<AtomicUsize>);
                    impl Drop for Operation {
                        fn drop(&mut self) {
                            self.0.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    let _operation = Operation(dropped);
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        if first {
                            first = false;
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = result;
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(
            sync_calls.load(Ordering::SeqCst),
            1,
            "allowed synchronous Runtime initializer"
        );
        assert_eq!(
            async_calls.load(Ordering::SeqCst),
            0,
            "async initialization rejected before provider"
        );
        let run = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "run")
            .unwrap();
        let allocations = (kind == "counted").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-allocation-attempts")
                .unwrap()
        });
        let frames = (kind == "counted").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "import-allocation-attempts")
                .unwrap()
        });
        if let Some(frames) = &frames {
            assert_eq!(
                drive(frames.call_async(&mut store, ())).unwrap().0,
                0,
                "startup before async frame allocation"
            );
        }
        let mut successful = 0;
        let mut export_allocations = None;
        for mode in [0u32, 1, 2, 1, 2, 0] {
            let valid = mode == 2;
            let before = allocations
                .as_ref()
                .map(|f| drive(f.call_async(&mut store, ())).unwrap().0);
            let frames_before = frames
                .as_ref()
                .map(|f| drive(f.call_async(&mut store, ())).unwrap().0);
            store.set_fuel(100_000_000).unwrap();
            assert_eq!(
                drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (mode,)).await
                }))
                .unwrap()
                .unwrap()
                .0,
                u32::from(valid)
            );
            successful += usize::from(valid);
            assert_eq!(sync_calls.load(Ordering::SeqCst), 1 + 2 * successful);
            assert_eq!(async_calls.load(Ordering::SeqCst), successful);
            assert_eq!(drops.load(Ordering::SeqCst), successful);
            if let Some(before) = before {
                let after = drive(allocations.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0;
                let delta = after - before;
                if mode == 0 {
                    if let Some(baseline) = export_allocations {
                        assert_eq!(delta, baseline);
                    } else {
                        export_allocations = Some(delta);
                    }
                    assert!(
                        delta > 0,
                        "control witnesses actual exported argument/result allocations"
                    );
                } else if valid {
                    assert!(
                        delta > export_allocations.unwrap(),
                        "valid imports add actual transfer allocations"
                    );
                } else {
                    assert_eq!(
                        delta,
                        export_allocations.unwrap(),
                        "invalid sync/async calls add no actual canonical allocations beyond identical exported control"
                    );
                }
                let frames_after = drive(frames.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0;
                assert_eq!(frames_after, frames_before.unwrap() + u64::from(valid));
                println!(
                    "mixed-argument-guards mode={mode} valid={valid} allocations-before={before} allocations-after={after} export-control={export_allocations:?} frames={frames_after}"
                );
            }
            store.gc(None).unwrap();
            if kind != "original" {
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
                    64u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
    }
}
