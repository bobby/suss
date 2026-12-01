//! Source-child cancellation across actual resource static exports.
//! Derived from the repository's existing protected owned cleanup controls.
use super::*;
const CANCEL_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def tasks (atom {}))
(def cleaning (atom #{}))
(defn status [ticket]
 [(if-let [task (get @tasks ticket)] (suss.internal.async/status task) 99)
  (contains? @cleaning ticket)])
(defn cancel [ticket]
 (let [task (get @tasks ticket)
       first (if task (suss.async/cancel! task) false)
       again (if task (suss.async/cancel! task) false)]
  [first again (not (contains? @cleaning ticket))]))
(defn transfer [packet ticket mode]
 (future
  (let [parts (nth packet 1) body (nth parts 0) cleanup (nth parts 1)
        child (future
               (try (await (host/transfer [:some [body]] ticket 0))
                (finally
                 (swap! cleaning conj ticket)
                 (let [reply (await (host/transfer [:some [cleanup]] (+ ticket 100) 0))]
                  (doseq [parcel (nth (nth reply 1) 1)] (suss.resource/close! (:owner parcel)))))))]
   (swap! tasks assoc ticket child)
   (try (await child)
    (catch :default error [:err "source-cancelled"])
    (finally (swap! tasks dissoc ticket) (swap! cleaning disj ticket))))))"#;

fn packet(
    store: &mut Store<State>,
    ticket: u32,
    scope: usize,
) -> wasmtime::Result<(Packet, Vec<(u32, u64, usize, (u64, String))>)> {
    let mut parcels = Vec::new();
    let mut expected = Vec::new();
    for index in 0..2 {
        let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29]
            [(scope + index + ticket as usize) % 5];
        let owner = fresh(&mut store.as_context_mut(), value)?;
        let backing = store.data().table.get(&owner)?;
        let info = (
            value.wrapping_add(17),
            format!("cancel-{scope}-{ticket}-{index} λ\u{0}🦀"),
        );
        expected.push((
            backing.id,
            value,
            (&**backing as *const Counter) as usize,
            info.clone(),
        ));
        parcels.push(Parcel { owner, info });
    }
    Ok((Some(parcels), expected))
}

#[test]
fn async_resource_static_exports_cancel_child_awaits_cleanup_and_isolates_pending_sibling() {
    let scopes = std::env::var("SUSS_ASYNC_STATIC_EXPORT_CANCEL_SCOPES")
        .map_or(16usize, |value| value.parse().unwrap());
    assert!(scopes >= 16);
    for canonical in [false, true] {
        let original = compile_profile(canonical, CANCEL_SOURCE, true);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-source-cancel-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
                [provider(canonical)]
            );
            if !observe {
                let mut names = component
                    .component_type()
                    .exports(engine())
                    .map(|(name, _)| name.to_owned())
                    .collect::<Vec<_>>();
                names.sort();
                assert_eq!(names, ["cancel", "mirror", "service", "status"]);
            }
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
            macro_rules! healthy { ($result:expr)=>{match $result {Ok(value)=>value,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("cancelled-static-export-store-consumed starts={:?} polled={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",s.starts,s.polled,s.returned,s.canonical_drops,s.backing_drops,s.io_drops,s.live);panic!("static export cancellation failed: {error:#}");}}}; }
            let instance = healthy!(drive(
                linker(canonical).instantiate_async(&mut store, &component)
            ));
            let mut runs = Vec::new();
            for name in ["service", "mirror"] {
                let (_, parent) = instance.get_export(&mut store, None, name).unwrap();
                let (_, index) = instance
                    .get_export(&mut store, Some(&parent), "[static]marker.transfer")
                    .unwrap();
                runs.push(
                    instance
                        .get_typed_func::<(Packet, u32, u32), (Reply,)>(&mut store, index)
                        .unwrap(),
                );
            }
            let cancel = instance
                .get_typed_func::<(u32,), ((bool, bool, bool),)>(&mut store, "cancel")
                .unwrap();
            let status = instance
                .get_typed_func::<(u32,), ((u32, bool),)>(&mut store, "status")
                .unwrap();
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let (target, expected_a) = healthy!(packet(&mut store, 10, scope));
                let (sibling, expected_b) = healthy!(packet(&mut store, 20, scope + 7));
                let target_export = scope % 2;
                let sibling_export = if scope % 4 < 2 {
                    target_export
                } else {
                    1 - target_export
                };
                let same_export = target_export == sibling_export;
                let run_a = runs[target_export];
                let run_b = runs[sibling_export];
                let execution = drive(store.run_concurrent(async |accessor| {
                    let mut a = pin!(run_a.call_concurrent(accessor, (target, 10, 0)));
                    let mut b = pin!(run_b.call_concurrent(accessor, (sibling, 20, 0)));
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(a.as_mut(), cx)?;
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&10) && s.polled.contains(&20) {
                            assert_eq!(s.live.len(), 4);
                            Poll::Ready(Ok::<(), wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    assert_eq!(status.call_concurrent(accessor, (10,)).await?.0, (0, false));
                    assert_eq!(status.call_concurrent(accessor, (20,)).await?.0, (0, false));
                    assert_eq!(
                        cancel.call_concurrent(accessor, (10,)).await?.0,
                        (true, false, true)
                    );
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(a.as_mut(), cx)?;
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&110) {
                            assert!(!s.polled.contains(&120));
                            assert!(!s.released.contains(&20));
                            Poll::Ready(Ok::<(), wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    assert!(status.call_concurrent(accessor, (10,)).await?.0.1);
                    assert_eq!(
                        cancel.call_concurrent(accessor, (10,)).await?.0,
                        (false, false, false)
                    );
                    assert_eq!(status.call_concurrent(accessor, (20,)).await?.0, (0, false));
                    accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(110);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    match a.await?.0 {
                        Err(text) => assert_eq!(text, "source-cancelled"),
                        Ok(_) => panic!("cancelled child unexpectedly returned a resource"),
                    }
                    assert_eq!(
                        status.call_concurrent(accessor, (10,)).await?.0,
                        (99, false)
                    );
                    assert_eq!(
                        cancel.call_concurrent(accessor, (10,)).await?.0,
                        (false, false, true)
                    );
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<(), wasmtime::Error>(()))
                    })
                    .await?;
                    {
                        let s = trace.lock().unwrap();
                        assert!(!s.live.contains_key(&expected_a[0].0));
                        assert!(!s.live.contains_key(&expected_a[1].0));
                        assert!(
                            s.live.contains_key(&expected_b[0].0)
                                && s.live.contains_key(&expected_b[1].0)
                        );
                        assert_eq!(s.canonical_drops, [expected_a[1].0]);
                        assert!(!s.returned.contains(&10) && !s.returned.contains(&20));
                        assert!(s.io_drops.contains(&10) && s.io_drops.contains(&110));
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(20);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&120) {
                            Poll::Ready(Ok::<(), wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(120);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    match b.await?.0 {
                        Ok(Some(mut values)) => {
                            assert_eq!(values.len(), 1);
                            let value = values.pop().unwrap();
                            let owner = accessor.with(|mut access| {
                                access.as_context_mut().data_mut().table.delete(value.owner)
                            })?;
                            assert_eq!(
                                (owner.id, owner.value, (&*owner as *const Counter) as usize),
                                (expected_b[0].0, expected_b[0].1, expected_b[0].2)
                            );
                            assert_eq!(
                                value.info,
                                (expected_b[0].3.0, format!("{}|provider", expected_b[0].3.1))
                            );
                            drop(owner);
                        }
                        _ => panic!("unrelated sibling changed outcome"),
                    }
                    assert_eq!(
                        status.call_concurrent(accessor, (20,)).await?.0,
                        (99, false)
                    );
                    Ok::<(), wasmtime::Error>(())
                }))
                .and_then(|result| result);
                healthy!(execution);
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    assert!(s.live.is_empty());
                    let mut actual = s.backing_drops.clone();
                    actual.sort();
                    let mut expected = expected_a
                        .iter()
                        .chain(&expected_b)
                        .map(|p| p.0)
                        .collect::<Vec<_>>();
                    expected.sort();
                    assert_eq!(actual, expected);
                    let mut io = s.io_drops.clone();
                    io.sort();
                    assert_eq!(io, [10, 20, 110, 120]);
                    assert_eq!(s.canonical_drops, [expected_a[1].0, expected_b[1].0]);
                    for (ticket, expected) in [
                        (10, &expected_a[0]),
                        (110, &expected_a[1]),
                        (20, &expected_b[0]),
                        (120, &expected_b[1]),
                    ] {
                        assert_eq!(
                            s.starts[&(ticket * 10)],
                            (expected.0, expected.1, expected.2)
                        );
                    }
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
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        if name == "canonical-stats" {
                            assert_eq!(n, 0);
                        } else {
                            assert!(n >> 32 <= if name == "owned-result-stats" { 4 } else { 64 });
                        }
                    }
                    for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 3);
                println!(
                    "static-export-source-cancel-pair canonical={canonical} observed={observe} scope={scope} target-export={target_export} sibling-export={sibling_export} same-export={same_export} cleanup-Pending-repeat-cancel-false=true sibling-Pending-before-target-result=true"
                );
            }
            println!(
                "static-export-source-cancel canonical={canonical} observed={observe} scopes={scopes} physical-backings={} native-operations={} checked-Pending-GC={} checked-return-GC={scopes} source-child-cancel=true awaited-finally=true cleanup-close-before-target-return=true sibling-isolated=true duplicate-cleanup-and-settled-cancel-false=true same-and-distinct-exports=true no-inline-cancel=true queried-drivers=2-if-observed live=0 native-slots<=4",
                scopes * 4,
                scopes * 4,
                scopes * 3
            );
        }
    }
}
