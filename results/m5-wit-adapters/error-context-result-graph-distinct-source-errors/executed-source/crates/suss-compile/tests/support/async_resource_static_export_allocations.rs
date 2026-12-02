//! Count real allocator entries around paired valid controls and invalid calls.
//! Derived from the existing nested static export matrix; this is an observer
//! profile and retains exact uninstrumented production artifacts separately.
use super::*;
#[path = "async_allocation_attempts.rs"]
mod attempts;
fn paired_source() -> String {
    ARGUMENT_SOURCE
        .replace("row (- encoded 100)", "row (mod (- encoded 100) 300)")
        .replace(
            "(cond\n          (= row 10)",
            "(cond\n          (>= encoded 400) true\n          (= row 10)",
        )
        .replace("(and (= row 12)", "(and (< encoded 400) (= row 12)")
        .replace("(and (= row 14)", "(and (< encoded 400) (= row 14)")
}
#[test]
fn async_resource_static_exports_invalid_arguments_allocate_no_extra_transfer() {
    let source = paired_source();
    assert!(source.contains("(>= encoded 400) true"));
    assert!(source.contains("row (mod (- encoded 100) 300)"));
    check_allocations();
}
fn check_allocations() {
    let profile = "static-export-argument-allocations";
    let cases = 15;
    let shape_label = "pair-input-closed-single-forward";
    let scopes = 4 * cases;
    for canonical in [false, true] {
        let prefix = &SOURCE[..SOURCE.find("(defn transfer ").unwrap()];
        let original = compile_source(canonical, &format!("{prefix}\n{}", paired_source()));
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        // Strict lifetime observers inspect the unchanged production allocator
        // first. Each counted variant then adds only entry counters/getters.
        for (observe, production) in [(false, original), (true, observed)] {
            artifact(
                &format!("{profile}-production-canonical-{canonical}-observed-{observe}"),
                &production,
            );
            let bytes = attempts::instrument_canonical_allocator(&attempts::instrument_import(
                &attempts::instrument_import(&production, 0, "static-frame-attempts-0"),
                1,
                "static-frame-attempts-1",
            ));
            artifact(
                &format!("{profile}-counted-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                [provider(canonical)]
            );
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
            macro_rules! healthy { ($result:expr)=>{match $result {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("nested-static-export-store-consumed starts={:?} returned={:?} backing={:?} io={:?} live={:?}",s.starts,s.returned,s.backing_drops,s.io_drops,s.live);panic!("nested static export failed: {error:#}");}}}; }
            let instance = healthy!(drive(
                linker(canonical).instantiate_async(&mut store, &component)
            ));
            let mut runs = Vec::new();
            for interface in ["service", "mirror"] {
                let (_, parent) = instance.get_export(&mut store, None, interface).unwrap();
                let (_, index) = instance
                    .get_export(&mut store, Some(&parent), "[static]marker.transfer")
                    .unwrap();
                runs.push(
                    instance
                        .get_typed_func::<(Packet, u32, u32), (Reply,)>(&mut store, index)
                        .unwrap(),
                );
            }
            let counters = [
                "canonical-allocation-attempts",
                "static-frame-attempts-0",
                "static-frame-attempts-1",
            ]
            .map(|name| {
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, name)
                    .unwrap()
            });
            let mut control_delta = None;
            let mut born = 0usize;
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let row = (scope / 2) % cases;
                let control = scope % 2 == 0;
                let shape = 3;
                let encoded_mode = if control {
                    400 + row as u32
                } else {
                    100 + row as u32
                };
                let mode = encoded_mode % 3;
                let closed_second = row == 8;
                let ticket = 10;
                let mut expected = Vec::new();
                let packet = if shape == 0 {
                    None
                } else {
                    let mut parcels = Vec::new();
                    for i in 0..shape - 1 {
                        let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29]
                            [((scope / 2) + i) % 5];
                        let owner = healthy!(fresh(&mut store.as_context_mut(), value));
                        let backing = store.data().table.get(&owner).unwrap();
                        let info = (
                            value.wrapping_add(17),
                            format!("scope-{}-{i} λ\u{0}🦀", scope / 2),
                        );
                        expected.push((
                            backing.id,
                            value,
                            (&**backing as *const Counter) as usize,
                            info.clone(),
                        ));
                        parcels.push(Parcel { owner, info });
                    }
                    Some(parcels)
                };
                born += expected.len();
                let forwarded = if closed_second {
                    &expected[..1]
                } else {
                    &expected[..]
                };
                let export_index = (scope / (2 * cases)) % 2;
                let run = runs[export_index];
                let mut before = [0u64; 3];
                for (i, counter) in counters.iter().enumerate() {
                    before[i] = healthy!(drive(counter.call_async(&mut store, ()))).0;
                }
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call =
                        pin!(run.call_concurrent(accessor, (packet, ticket, encoded_mode)));
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(call.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&ticket) {
                            assert!(!s.released.contains(&ticket));
                            assert_eq!(s.live.len(), forwarded.len());
                            Poll::Ready(Ok::<(), wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| {
                        let mut ctx = access.as_context_mut();
                        assert!(ctx.data().table.is_empty());
                        ctx.gc(None)
                    })?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(ticket);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    call.await
                }))
                .and_then(|r| r);
                let (reply,) = healthy!(result);
                let mut after = [0u64; 3];
                for (i, counter) in counters.iter().enumerate() {
                    after[i] = healthy!(drive(counter.call_async(&mut store, ()))).0;
                }
                let delta =
                    std::array::from_fn::<_, 3, _>(|i| after[i].checked_sub(before[i]).unwrap());
                assert!(delta[0] > 0, "positive actual canonical allocator control");
                assert_eq!(
                    delta[1..],
                    [1, 0],
                    "one valid import-frame allocation; malformed calls and sibling export codec allocate no frames"
                );
                if control {
                    control_delta = Some(delta);
                } else {
                    assert_eq!(
                        delta,
                        control_delta.take().unwrap(),
                        "invalid argument checks add no canonical/frame allocation attempts beyond the same valid transfer"
                    );
                }
                println!(
                    "static-export-allocation-attempts canonical={canonical} observed={observe} case={row} export={export_index} control={control} canonical-delta={} import-frame-delta={} other-codec-frame-delta={} paired-payload-and-outcome=true",
                    delta[0], delta[1], delta[2]
                );
                match (mode, reply) {
                    (1, Err(text)) => assert_eq!(text, "typed nested λ\u{0}🦀"),
                    (2, Err(text)) => assert_eq!(text, "caught nested λ\u{0}🦀"),
                    (0, Ok(packet)) => {
                        assert_eq!(packet.is_none(), shape == 0);
                        let returned = packet.unwrap_or_default();
                        assert_eq!(returned.len(), forwarded.len());
                        for (p, (id, value, address, info)) in returned.into_iter().zip(forwarded) {
                            assert!(p.owner.owned());
                            assert_eq!(p.info, (info.0, format!("{}|provider", info.1)));
                            let owner = store.data_mut().table.delete(p.owner).unwrap();
                            assert_eq!(
                                (owner.id, owner.value, (&*owner as *const Counter) as usize),
                                (*id, *value, *address)
                            );
                            drop(owner);
                        }
                    }
                    _ => panic!("incorrect nested static outcome"),
                }
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    let ids = expected.iter().map(|p| p.0).collect::<Vec<_>>();
                    assert_eq!(s.starts.len(), forwarded.len());
                    for (i, p) in forwarded.iter().enumerate() {
                        assert_eq!(s.starts[&(ticket * 10 + i as u32)], (p.0, p.1, p.2));
                    }
                    let mut drops = s.backing_drops.clone();
                    drops.sort();
                    let mut sorted = ids.clone();
                    sorted.sort();
                    assert_eq!(drops, sorted);
                    let mut canonical = if closed_second {
                        vec![expected[1].0]
                    } else {
                        vec![]
                    };
                    if mode == 2 {
                        canonical.extend(forwarded.iter().map(|p| p.0));
                    }
                    assert_eq!(s.canonical_drops, canonical);
                    assert_eq!(s.returned, [ticket]);
                    assert_eq!(s.io_drops, [ticket]);
                    assert!(s.live.is_empty());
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
                            assert!(n >> 32 <= if name == "owned-result-stats" { 2 } else { 64 });
                        }
                    }
                    for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 1);
                {
                    println!(
                        "{profile}-row canonical={canonical} observed={observe} case={row} export={} control={control} malformed-if-not-control=true preserved-earlier-owners=true exact-physical-result=true source-order-if-case12=true source-throw-order-if-case14=true",
                        export_index
                    );
                }
            }
            println!(
                "{profile} canonical={canonical} observed={observe} scopes={scopes} physical-backings={born} shapes={shape_label} exact-wide-unicode-nul=true typed-and-caught-errors=true old-aliases-rejected=true native-root-Pending=true checked-Pending-GC={scopes} checked-return-GC={scopes} operation-drops={scopes} queried-drivers=2-if-observed live=0 native-slots<=2"
            );
        }
    }
}
