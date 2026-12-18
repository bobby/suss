//! Complete argument/move validation against the unchanged generated Rust oracle.
//! Keep a real resource-owning export pending while synchronous calls validate.
use super::{IoOperation, Probe, artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, ComponentType, Lift, Linker},
};
#[path = "async_allocation_attempts.rs"]
mod attempts;
const PROVIDER: &str = "fixture:rust-resources/provider@0.1.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def a (host/open 18446744073709551615N))
(def b (host/open 9223372036854775817N))
(def other (host/open-other))
(def closed (let [c (host/open 11)] (suss.resource/close! c) c))
(def old (host/open 9007199254740993))
(def moved (host/relay old))
(def trace "")
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn check [kind]
 (set! trace "")
 (cond
  (== kind 0) true
  (== kind 1) (let [bad (rejected (fn [] (host/checked (do (set! trace (str trace "a")) a) (do (set! trace (str trace "b")) 300))))] (and bad (= trace "ab")))
  (== kind 2) (rejected (fn [] (host/pair a a)))
  (== kind 3) (rejected (fn [] (host/mixed a a)))
  (== kind 4) (rejected (fn [] (host/read other)))
  (== kind 5) (rejected (fn [] (host/consume-bundle (suss.wit/->Bundle a [b :bad]))))
  (== kind 6) (rejected (fn [] (host/consume-bundle (suss.wit/->Bundle a [b a]))))
  (== kind 7) (rejected (fn [] (host/consume-bundle {:primary a})))
  (== kind 8) (rejected (fn [] (host/read closed)))
  (== kind 9) (rejected (fn [] (host/read old)))
  (== kind 10) (let [bad (rejected (fn [] (host/pair (do (set! trace (str trace "c")) a) (do (set! trace (str trace "d")) nil))))] (and bad (= trace "cd")))
  :else false))
(defn peek [] (list (host/read a) (host/read b) (host/read moved)))
(defn hold [value] (future (let [owner (host/open value)] (try (await (host/wait value)) (host/read owner) (finally (suss.resource/close! owner))))))
(defn typed-error [] (let [owner (host/open 17) reply (host/consume-error owner)] (list (= reply (suss.result/err "typed 17")) (rejected (fn [] (host/read owner))))))
(defn complete [] (host/consume-bundle (suss.wit/->Bundle a [b moved])))
(defn moved-aliases [] (and (rejected (fn [] (host/read a))) (rejected (fn [] (host/read b))) (rejected (fn [] (host/read moved))) (rejected (fn [] (host/read old)))))
(defn finish [] (suss.resource/close! other) nil)"#;
#[derive(Debug, PartialEq, Eq, ComponentType, Lift)]
#[component(record)]
struct Stats {
    calls: u32,
    opened: u32,
    dropped: u32,
    live: u32,
    #[component(name = "drop-order")]
    order: Vec<u32>,
}
#[derive(Default)]
struct Gate {
    polled: AtomicBool,
    released: AtomicBool,
    wakers: Mutex<Vec<Waker>>,
}
#[test]
fn invalid_complete_resource_arguments_preserve_owners_and_allocate_nothing() {
    let (fixture, rust) = super::mixed_resource_rust::provider();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    let mut schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    schema.push_str(
        r#"
world guarded-async {
 import provider;
 import wait:async func(value:u64)->u64;
 export hold:async func(value:u64)->u64;
 export check:func(kind:u32)->bool;
 export peek:func()->tuple<u64,u64,u64>;
 export typed-error:func()->tuple<bool,bool>;
 export complete:func()->list<u64>;
 export moved-aliases:func()->bool;
 export finish:func();
}"#,
    );
    std::fs::write(&wit, schema).unwrap();
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("guarded-async"),
        &[],
        &AotOptions {
            imports: [
                ("[constructor]counter", "open"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
                ("[static]counter.echo", "echo"),
                ("[constructor]other", "open-other"),
                ("relay", "relay"),
                ("consume", "consume"),
                ("consume-error", "consume-error"),
                ("checked", "checked"),
                ("pair", "pair"),
                ("mixed", "mixed"),
                ("borrow-pair", "borrow-pair"),
                ("consume-bundle", "consume-bundle"),
                ("statistics", "statistics"),
                ("trap", "trap"),
            ]
            .into_iter()
            .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
            .collect(),
            exports: [
                "hold",
                "check",
                "peek",
                "typed-error",
                "complete",
                "moved-aliases",
                "finish",
            ]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
            async_imports: vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            ..Default::default()
        },
    )
    .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let counted = attempts::instrument_canonical_allocator(&observed);
    for (kind, suss) in [
        ("original", original),
        ("observed", observed),
        ("counted", counted),
    ] {
        artifact(&format!("mixed-resource-arguments-{kind}"), &suss);
        let bytes = super::mixed_resource_rust::compose(&rust, &suss);
        artifact(&format!("mixed-resource-arguments-composed-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let probe = Arc::new(Probe::default());
        let gate = Arc::new(Gate::default());
        let mut linker = Linker::<(Arc<Probe>, Arc<Gate>)>::new(engine());
        linker
            .root()
            .func_wrap_concurrent("wait", |accessor, (value,): (u64,)| {
                Box::pin(async move {
                    let (p, g) = accessor.with(|mut a| a.as_context_mut().data().clone());
                    p.io_starts.fetch_add(1, Ordering::SeqCst);
                    let _op = IoOperation(p.clone());
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        p.io_pending_polls.fetch_add(1, Ordering::SeqCst);
                        if first {
                            first = false;
                            g.polled.store(true, Ordering::SeqCst);
                            for w in g.wakers.lock().unwrap().drain(..) {
                                w.wake();
                            }
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else if g.released.load(Ordering::SeqCst) {
                            Poll::Ready(())
                        } else {
                            g.wakers.lock().unwrap().push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    Ok((value,))
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), (probe.clone(), gate.clone()));
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let si = instance.get_export_index(&mut store, None, "suss").unwrap();
        let ri = instance.get_export_index(&mut store, None, "rust").unwrap();
        let pi = instance
            .get_export_index(&mut store, Some(&ri), PROVIDER)
            .unwrap();
        macro_rules! sfunc {
            ($name:literal,$params:ty,$ret:ty) => {{
                let index = instance
                    .get_export_index(&mut store, Some(&si), $name)
                    .unwrap();
                instance
                    .get_typed_func::<$params, $ret>(&mut store, index)
                    .unwrap()
            }};
        }
        let hold = sfunc!("hold", (u64,), (u64,));
        let check = sfunc!("check", (u32,), (bool,));
        let peek = sfunc!("peek", (), ((u64, u64, u64),));
        let typed = sfunc!("typed-error", (), ((bool, bool),));
        let complete = sfunc!("complete", (), (Vec<u64>,));
        let aliases = sfunc!("moved-aliases", (), (bool,));
        let finish = sfunc!("finish", (), ());
        let stats_index = instance
            .get_export_index(&mut store, Some(&pi), "statistics")
            .unwrap();
        let stats = instance
            .get_typed_func::<(), (Stats,)>(&mut store, stats_index)
            .unwrap();
        let allocations =
            (kind == "counted").then(|| sfunc!("canonical-allocation-attempts", (), (u64,)));
        let canonical = (kind != "original").then(|| sfunc!("canonical-stats", (), (u64,)));
        let operations = (kind != "original").then(|| sfunc!("async-ownership-stats", (), (u64,)));
        let driver = (kind != "original").then(|| sfunc!("async-retirement-stats", (), (u32,)));
        drive(store.run_concurrent(async |accessor| {
            let mut pending = pin!(hold.call_concurrent(accessor, (u64::MAX - 7,)));
            std::future::poll_fn(|cx| {
                assert!(pending.as_mut().poll(cx).is_pending());
                if gate.polled.load(Ordering::SeqCst) {
                    Poll::Ready(())
                } else {
                    gate.wakers.lock().unwrap().push(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await;
            let initial = stats.call_concurrent(accessor, ()).await.unwrap().0;
            assert_eq!(
                (initial.calls, initial.opened, initial.dropped, initial.live),
                (7, 6, 1, 5)
            );
            let mut baseline = None;
            for mode in [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1,
            ] {
                let before = if let Some(f) = allocations {
                    Some(f.call_concurrent(accessor, ()).await.unwrap().0)
                } else {
                    None
                };
                assert!(
                    check.call_concurrent(accessor, (mode,)).await.unwrap().0,
                    "mode={mode}"
                );
                if let Some(before) = before {
                    let delta = allocations
                        .unwrap()
                        .call_concurrent(accessor, ())
                        .await
                        .unwrap()
                        .0
                        - before;
                    if let Some(expected) = baseline {
                        assert_eq!(
                            delta, expected,
                            "invalid mode={mode} adds no canonical allocation"
                        );
                    } else {
                        baseline = Some(delta);
                    }
                }
                assert_eq!(
                    stats.call_concurrent(accessor, ()).await.unwrap().0,
                    initial,
                    "provider/move state unchanged for mode={mode}"
                );
                accessor.with(|mut a| a.as_context_mut().gc(None)).unwrap();
                assert_eq!(probe.io_drops.load(Ordering::SeqCst), 0);
            }
            assert_eq!(
                peek.call_concurrent(accessor, ()).await.unwrap().0,
                (u64::MAX, (1u64 << 63) + 9, 9007199254740993)
            );
            let before = stats.call_concurrent(accessor, ()).await.unwrap().0;
            assert_eq!(before.calls, 10);
            assert_eq!(
                typed.call_concurrent(accessor, ()).await.unwrap().0,
                (true, true)
            );
            let after = stats.call_concurrent(accessor, ()).await.unwrap().0;
            assert_eq!(
                (after.calls, after.opened, after.dropped, after.live),
                (
                    before.calls + 2,
                    before.opened + 1,
                    before.dropped + 1,
                    before.live
                )
            );
            let before_alloc = if let Some(f) = allocations {
                Some(f.call_concurrent(accessor, ()).await.unwrap().0)
            } else {
                None
            };
            assert_eq!(
                complete.call_concurrent(accessor, ()).await.unwrap().0,
                [u64::MAX, (1u64 << 63) + 9, 9007199254740993]
            );
            if let Some(before) = before_alloc {
                assert!(
                    allocations
                        .unwrap()
                        .call_concurrent(accessor, ())
                        .await
                        .unwrap()
                        .0
                        - before
                        > baseline.unwrap(),
                    "valid nested own transfer allocates"
                );
            }
            let after_move = stats.call_concurrent(accessor, ()).await.unwrap().0;
            assert_eq!(
                (after_move.calls, after_move.live, after_move.dropped),
                (13, 2, 5)
            );
            assert!(aliases.call_concurrent(accessor, ()).await.unwrap().0);
            assert_eq!(
                stats.call_concurrent(accessor, ()).await.unwrap().0,
                after_move
            );
            finish.call_concurrent(accessor, ()).await.unwrap();
            let last = stats.call_concurrent(accessor, ()).await.unwrap().0;
            assert_eq!((last.live, last.dropped), (1, 6));
            assert_eq!(probe.io_starts.load(Ordering::SeqCst), 1);
            assert_eq!(probe.io_drops.load(Ordering::SeqCst), 0);
            gate.released.store(true, Ordering::SeqCst);
            for w in gate.wakers.lock().unwrap().drain(..) {
                w.wake();
            }
            assert_eq!(pending.await.unwrap().0, u64::MAX - 7);
        }))
        .unwrap();
        store.gc(None).unwrap();
        let final_stats = drive(stats.call_async(&mut store, ())).unwrap().0;
        assert_eq!(
            (
                final_stats.calls,
                final_stats.opened,
                final_stats.dropped,
                final_stats.live
            ),
            (14, 7, 7, 0)
        );
        let mut order = final_stats.order;
        order.sort();
        assert_eq!(order, [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(probe.io_drops.load(Ordering::SeqCst), 1);
        if let Some(f) = canonical {
            assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
            let roots = drive(operations.unwrap().call_async(&mut store, ()))
                .unwrap()
                .0;
            assert_eq!(roots & 0xffff_ffff, 0);
            assert!(roots >> 32 <= 128);
            assert_eq!(
                drive(driver.unwrap().call_async(&mut store, ())).unwrap().0,
                0
            );
        }
        let counter_observed = kind == "counted";
        println!(
            "mixed-resource-arguments kind={kind} invalid-cases=20 allocation-counter-observed={counter_observed} provider-effects=0 owners-preserved=true typed-error-commits-move=true valid-nested-moves=3 rust-drops=7 sibling-pending-until-release=true native-drops=1"
        );
    }
}
