//! Reuse the original mixed argument corpus while another export owns pending I/O.
//! Source/expected packet corpus from support/mixed_argument_guards.rs (repository MIT OR Apache-2.0).
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker, Val},
};
#[derive(Default)]
struct KeepState {
    started: AtomicUsize,
    polled: AtomicBool,
    released: AtomicBool,
    returned: AtomicUsize,
    drops: AtomicUsize,
    wakers: Mutex<Vec<Waker>>,
}
struct KeepOperation(Arc<KeepState>);
impl Drop for KeepOperation {
    fn drop(&mut self) {
        self.0.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[path = "async_allocation_attempts.rs"]
mod attempts;
#[test]
fn invalid_arguments_allocate_no_transfer_and_leave_another_export_pending() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:export-argument-guards;
world api {
 record packet { wide:u64,label:string,maybe:option<tuple<u64,string>>, }
 import prepare:func(value:packet,flag:bool)->packet;
 import work:async func(value:packet,flag:bool)->packet;
 import hold:async func(value:u32)->u32;
 export run:async func(mode:u32)->u32;
 export keep:async func()->u32;
}"#,
    )
    .unwrap();
    std::fs::write(&source, r#"(ns app (:require [sync] [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def packet {:wide 18446744073709551615N :label "guards-λ𝄞" :maybe [:some [18446744073709551615N "guards-λ𝄞"]]})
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
    let mut text = std::fs::read_to_string(&source).unwrap();
    text.push_str("\n(defn keep [] (future (await (host/hold 77))))");
    std::fs::write(&source, text).unwrap();
    let options = AotOptions {
        exports: vec![
            ("run".into(), Symbol::namespaced("app", "run")),
            ("keep".into(), Symbol::namespaced("app", "keep")),
        ],
        imports: vec![("prepare".into(), Symbol::namespaced("sync", "prepare"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "work".into(),
                source: Symbol::namespaced("host", "work"),
            },
            AsyncImportMapping {
                wit_name: "hold".into(),
                source: Symbol::namespaced("host", "hold"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let counted = attempts::instrument_canonical_allocator(&attempts::instrument_import(
        &observed,
        0,
        "import-allocation-attempts",
    ));
    for (kind, bytes) in [
        ("original", original),
        ("observed", observed),
        ("counted", counted),
    ] {
        artifact(&format!("export-argument-guards-{kind}"), &bytes);
        let component = Component::new(engine(), bytes).unwrap();
        let sync_calls = Arc::new(AtomicUsize::new(0));
        let async_calls = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let packet = Val::Record(vec![
            ("wide".into(), Val::U64(u64::MAX)),
            ("label".into(), Val::String("guards-λ𝄞".into())),
            (
                "maybe".into(),
                Val::Option(Some(Box::new(Val::Tuple(vec![
                    Val::U64(u64::MAX),
                    Val::String("guards-λ𝄞".into()),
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
        let keeper = Arc::new(KeepState::default());
        let state = keeper.clone();
        linker
            .root()
            .func_new_concurrent("hold", move |accessor, _, params, results| {
                assert_eq!(params, &[Val::U32(77)]);
                assert_eq!(state.started.fetch_add(1, Ordering::SeqCst), 0);
                let state = state.clone();
                let operation = KeepOperation(state.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        if first {
                            first = false;
                            state.polled.store(true, Ordering::SeqCst);
                            for w in state.wakers.lock().unwrap().drain(..) {
                                w.wake();
                            }
                            state.wakers.lock().unwrap().push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if state.released.load(Ordering::SeqCst) {
                            Poll::Ready(())
                        } else {
                            state.wakers.lock().unwrap().push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::U32(77);
                    state.returned.fetch_add(1, Ordering::SeqCst);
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
        let keep = instance
            .get_typed_func::<(), (u32,)>(&mut store, "keep")
            .unwrap();
        let canonical = (kind != "original").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let roots = (kind != "original").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                .unwrap()
        });
        let drivers = if kind != "original" {
            ["async-retirement-stats", "async-retirement-stats-1"]
                .into_iter()
                .map(|n| {
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, n)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let result=drive(store.run_concurrent(async |accessor|{
            let mut pending=pin!(keep.call_concurrent(accessor,()));
            std::future::poll_fn(|cx|{assert!(pending.as_mut().poll(cx).is_pending());if keeper.polled.load(Ordering::SeqCst){Poll::Ready(())}else{keeper.wakers.lock().unwrap().push(cx.waker().clone());Poll::Pending}}).await;
            let mut successful=0;let mut export_allocations=None;
            for mode in [0u32,1,2,1,2,0] {
                accessor.with(|mut access|access.as_context_mut().set_fuel(100_000_000)).unwrap();
                let valid=mode==2;
                let before=if let Some(f)=allocations {Some(f.call_concurrent(accessor,()).await.unwrap().0)}else{None};
                let frames_before=if let Some(f)=frames {Some(f.call_concurrent(accessor,()).await.unwrap().0)}else{None};
                assert_eq!(run.call_concurrent(accessor,(mode,)).await.unwrap().0,u32::from(valid));
                successful+=usize::from(valid);
                assert_eq!(sync_calls.load(Ordering::SeqCst),1+2*successful);assert_eq!(async_calls.load(Ordering::SeqCst),successful);assert_eq!(drops.load(Ordering::SeqCst),successful);
                assert_eq!(keeper.started.load(Ordering::SeqCst),1);assert!(keeper.polled.load(Ordering::SeqCst));assert_eq!(keeper.returned.load(Ordering::SeqCst),0);assert_eq!(keeper.drops.load(Ordering::SeqCst),0);
                if let Some(before)=before {
                    let after=allocations.unwrap().call_concurrent(accessor,()).await.unwrap().0;let delta=after-before;
                    if mode==0 {if let Some(baseline)=export_allocations{assert_eq!(delta,baseline);}else{export_allocations=Some(delta);}assert!(delta>0,"positive exported boundary control");}
                    else if valid{assert!(delta>export_allocations.unwrap(),"valid imports must add actual transfer allocations");}
                    else{assert_eq!(delta,export_allocations.unwrap(),"all invalid argument cases must add no actual canonical transfer allocations");}
                    let frames_after=frames.unwrap().call_concurrent(accessor,()).await.unwrap().0;assert_eq!(frames_after,frames_before.unwrap()+u64::from(valid));
                    println!("export-argument-counters kind={kind} mode={mode} valid={valid} allocation-delta={delta} export-control={export_allocations:?} frame-delta={} sibling-native-pending=1",frames_after-frames_before.unwrap());
                }
                accessor.with(|mut access|access.as_context_mut().gc(None)).unwrap();
                if let Some(f)=canonical{assert_ne!(f.call_concurrent(accessor,()).await.unwrap().0,0);assert_eq!(roots.unwrap().call_concurrent(accessor,()).await.unwrap().0,(128u64<<32)|1);assert_eq!(drivers[0].call_concurrent(accessor,()).await.unwrap().0,0);assert_eq!(drivers[1].call_concurrent(accessor,()).await.unwrap().0,1);}
            }
            keeper.released.store(true,Ordering::SeqCst);for w in keeper.wakers.lock().unwrap().drain(..){w.wake();}
            pending.await.unwrap().0
        })).unwrap();
        assert_eq!(result, 77);
        store.gc(None).unwrap();
        assert_eq!(keeper.returned.load(Ordering::SeqCst), 1);
        assert_eq!(keeper.drops.load(Ordering::SeqCst), 1);
        if let Some(f) = canonical {
            assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
            assert_eq!(
                drive(roots.unwrap().call_async(&mut store, ())).unwrap().0,
                128u64 << 32
            );
            for d in drivers {
                assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        println!(
            "export-argument-guards kind={kind} source-evaluation=abcdefghijkl earlier-later-nested-arity=8 invalid-scopes=4 controls=2 valid-scopes=2 sibling-native-result=77 native-async-drops=3 all-roots-retired=true"
        );
    }
}
