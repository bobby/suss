//! One canceled canonical loan must leave a sibling's owner protection intact.
use super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def first-request (atom nil))
(def stage (atom 0))
(def owner-slot (atom nil))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn verify-protected []
 (let [owner @owner-slot]
  (and (rejected (fn [] (suss.resource/close! owner)))
       (rejected (fn [] (host/consume owner 900 false))))))
(defn cancel-first []
 (let [before @stage accepted (suss.async/cancel! @first-request)]
  (list accepted before @stage)))
(defn run [value ticket]
 (future
  (reset! stage 0)
  (let [owner (host/open value)]
   (reset! owner-slot owner)
   (try
    (let [one (host/read-async owner 10) two (host/read-async owner 11)]
     (reset! first-request one)
     (let [cancelled (try (do (await one) false) (catch :default error true))]
      (when-not cancelled (throw "first loan completed without cancellation"))
      (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "canceling first loan released sibling protection"))
      (when-not (rejected (fn [] (host/consume owner 900 false))) (throw "canceling first loan permitted owner move"))
      (when-not (== value (host/read owner)) (throw "cancellation changed borrowed owner"))
      (reset! stage 1)
      (let [answer (await two)]
       (if (== answer (host/read owner)) answer (throw "sibling loan changed value")))))
    (finally (suss.resource/close! owner))))))"#;
#[test]
fn source_cancellation_retires_one_loan_without_releasing_its_pending_sibling() {
    let original = compile_borrowed_with_cancel(SOURCE, true);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-borrowed-source-cancel-observed-{observe}"),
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
        macro_rules! healthy {($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{
            drop(store);let s=trace.lock().unwrap();eprintln!("failed-loan-cancel-store-consumed starts={:?} io={:?} backing={:?} live={:?}",s.starts,s.io_drops,s.backing_drops,s.live);panic!("loan cancellation failed after Store retirement: {error:#}");
        }}};}
        let instance = healthy!(drive(
            borrowed_linker().instantiate_async(&mut store, &component)
        ));
        let run = instance
            .get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")
            .unwrap();
        let cancel = instance
            .get_typed_func::<(), ((bool, u32, u32),)>(&mut store, "cancel-first")
            .unwrap();
        let protected = instance
            .get_typed_func::<(), (bool,)>(&mut store, "verify-protected")
            .unwrap();
        let journal = if observe {
            Some(
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap(),
            )
        } else {
            None
        };
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let value = [u64::MAX, 9007199254740993, 1u64 << 63, 0, 43][scope % 5];
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (value, 0)));
                for phase in 0..2 {
                    std::future::poll_fn(|cx| {
                        if let Poll::Ready(r) = call.as_mut().poll(cx) {
                            return Poll::Ready(Err(r.err().unwrap_or_else(|| {
                                wasmtime::Error::msg("loan sibling completed before release")
                            })));
                        }
                        let mut s = trace.lock().unwrap();
                        let ready = if phase == 0 {
                            s.polled.contains(&10) && s.polled.contains(&11)
                        } else {
                            s.reads.len() == 1 && s.io_drops.contains(&10)
                        };
                        if ready {
                            assert_eq!(s.live.len(), 1);
                            assert!(s.backing_drops.is_empty());
                            assert_eq!(s.starts[&10], s.starts[&11]);
                            if phase == 0 {
                                assert!(s.io_drops.is_empty())
                            } else {
                                assert_eq!(s.io_drops, [10]);
                                assert!(s.returned.is_empty());
                                assert!(!s.released.contains(&10));
                                assert!(!s.released.contains(&11))
                            }
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    let (accepted, before, after) = cancel.call_concurrent(accessor, ()).await?.0;
                    assert_eq!(
                        before, after,
                        "Source settlement cannot run the sibling continuation inline"
                    );
                    if phase == 0 {
                        assert!(accepted);
                        assert_eq!(before, 0)
                    } else {
                        assert!(!accepted);
                        assert_eq!(before, 1);
                        if let Some(journal) = journal {
                            let live = journal.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff;
                            wasmtime::ensure!(
                                live == 1,
                                "canceled import journal must retire before sibling release: {live}"
                            );
                        }
                        wasmtime::ensure!(
                            protected.call_concurrent(accessor, ()).await?.0,
                            "owner close/move must stay blocked after first native loan retires"
                        );
                        let mut s = trace.lock().unwrap();
                        s.released.insert(11);
                        for w in s.wakers.drain(..) {
                            w.wake()
                        }
                    }
                }
                call.await
            }))
            .and_then(|r| r);
            assert_eq!(healthy!(result).0, value);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let id = s.starts[&10].0;
                assert_eq!(s.starts.len(), 2);
                assert_eq!(s.returned, [11]);
                assert_eq!(s.io_drops, [10, 11]);
                assert_eq!(s.reads, [id, id]);
                assert_eq!(s.backing_drops, [id]);
                assert_eq!(s.canonical_drops, [id]);
                assert!(s.live.is_empty())
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 384),
                    ("owned-result-stats", 1),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
            }
            assert_eq!(store.data().peak_rep, 0);
        }
        println!(
            "async-borrowed-source-cancel observed={observe} scopes={scopes} native-first-never-released=true sibling-Pending-after-cancel=true source-close-and-move-protected=true cancel-not-inline=true duplicate-cancel-false=true physical-owner=true backing-drops={scopes} io-drops={} checked-Pending-GC={} checked-return-GC={scopes} live=0 native-slots<=1",
            2 * scopes,
            2 * scopes
        );
    }
}
