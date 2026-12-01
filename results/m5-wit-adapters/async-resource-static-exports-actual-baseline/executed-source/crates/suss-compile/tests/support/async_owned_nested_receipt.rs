//! Cancel real nested owners before the production Returned callback reads them.
//! Cancel a real nested-owned completion before production Returned callback.
use super::async_owned_nested::{
    Packet, Reply, WORLD, compile_source, dispose, native_linker_with_failure, packet,
};
use super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom nil))
(def cancellations (atom 0))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn owners [packet] (if (= (nth packet 0) :none) [] (mapv :owner (nth packet 1))))
(defn moved [values] (every? (fn [owner] (rejected (fn [] (host/read owner)))) values))
(defn cancel-saved []
 (if (nil? @saved) nil
  (if (suss.async/cancel! @saved) (swap! cancellations inc)
   (throw "nested Returned hook did not cancel Pending completion"))))
(defn run [packet ticket fail]
 (future
  (let [old (owners packet) request (host/nested packet ticket fail)]
   (when-not (moved old) (throw "nested input aliases did not move before pending I/O"))
   (if (== ticket 10) (do (reset! cancellations 0) (reset! saved request)) nil)
   (try
    (let [returned (await request)]
     (when-not (moved old) (throw "nested returned owner resurrected an old alias"))
     returned)
    (catch :default error
     (if (and (== ticket 10) (== @cancellations 1)) [:err "cancelled-before-copy"] (throw error)))
    (finally (if (== ticket 10) (reset! saved nil) nil))))))"#;
#[test]
fn nested_returned_owners_cancel_before_copy_dispose_each_once_with_pending_sibling() {
    let production = compile_source(SOURCE, WORLD, &["run"]);
    artifact("async-owned-nested-receipt-production", &production);
    for hooked in [false, true] {
        let base = if hooked {
            async_receipt_race::cancel_before_returned_callback(&production)
        } else {
            production.clone()
        };
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&base),
        ));
        assert!(observed.starts_with(&base));
        for (observe, bytes) in [(false, base), (true, observed)] {
            artifact(
                &format!("async-owned-nested-receipt-hook-{hooked}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    next: 1,
                    peak_rep: 0,
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let instance =
                drive(native_linker_with_failure(None).instantiate_async(&mut store, &component))
                    .unwrap();
            let run = instance
                .get_typed_func::<(Packet, u32, bool), (Reply,)>(&mut store, "run")
                .unwrap();
            for scope in 0..16u32 {
                *trace.lock().unwrap() = Trace {
                    mode: scope,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let a_packet = packet(&mut store, 10, scope, 0);
                let b_packet = packet(&mut store, 20, scope, 0);
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut a = pin!(run.call_concurrent(accessor, (a_packet, 10, false)));
                    let mut b = pin!(run.call_concurrent(accessor, (b_packet, 20, false)));
                    std::future::poll_fn(|cx| {
                        assert!(a.as_mut().poll(cx).is_pending());
                        assert!(b.as_mut().poll(cx).is_pending());
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&10) && s.polled.contains(&20) {
                            assert_eq!(s.live.len(), 4);
                            s.released.insert(10);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    let reply = a.await?.0;
                    if hooked {
                        assert!(matches!(reply,Err(ref value)if value=="cancelled-before-copy"));
                    } else {
                        dispose(accessor, reply, 10, scope, 0, false);
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        let a_ids = vec![s.starts[&100].0, s.starts[&101].0];
                        let b_ids = vec![s.starts[&200].0, s.starts[&201].0];
                        assert_eq!(s.returned, vec![10]);
                        assert_eq!(
                            s.canonical_drops,
                            if hooked { a_ids.clone() } else { vec![] }
                        );
                        let mut backing = s.backing_drops.clone();
                        backing.sort();
                        let mut a_ids = a_ids;
                        a_ids.sort();
                        assert_eq!(backing, a_ids);
                        assert_eq!(s.live.keys().copied().collect::<Vec<_>>(), b_ids);
                        assert_eq!(s.io_drops, vec![10]);
                        s.released.insert(20);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    dispose(accessor, b.await?.0, 20, scope, 0, false);
                    Ok::<(), wasmtime::Error>(())
                }))
                .and_then(|result| result);
                if let Err(error) = result {
                    drop(store);
                    let s = trace.lock().unwrap();
                    eprintln!(
                        "failed-nested-receipt-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                        s.starts,
                        s.returned,
                        s.canonical_drops,
                        s.backing_drops,
                        s.io_drops,
                        s.live
                    );
                    panic!("nested Returned cancellation failed: {error:#}");
                }
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    assert!(s.live.is_empty());
                    assert_eq!(s.backing_drops.len(), 4);
                    assert_eq!(s.io_drops.len(), 2);
                    assert_eq!(s.canonical_drops.len(), if hooked { 2 } else { 0 });
                }
                if observe {
                    for name in [
                        "canonical-stats",
                        "async-ownership-stats",
                        "owned-result-stats",
                    ] {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        let n = drive(f.call_async(&mut store, ())).unwrap().0;
                        if name == "canonical-stats" {
                            assert_eq!(n, 0);
                        } else {
                            assert_eq!(n & 0xffff_ffff, 0);
                            if name == "owned-result-stats" {
                                assert!(n >> 32 <= 2);
                            } else {
                                assert_eq!(n >> 32, 3 * 64);
                            }
                        }
                    }
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
                assert!(store.data().peak_rep <= 3);
            }
            println!(
                "async-owned-nested-receipt hooked={hooked} observed={observe} scopes=16 owners-per-return=2 target-canonical-drops={} native-backing-drops=64 native-io-drops=32 pending-sibling-isolated=true source-aliases-stay-moved=true healthy-roots=0-if-observed",
                if hooked { 32 } else { 0 }
            );
        }
    }
}
