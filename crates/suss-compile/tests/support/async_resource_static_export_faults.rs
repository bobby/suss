//! Genuine native/VM failures retire the complete Store before Rust-only traces.
//! Uses the existing owned injector without relaxing its commit assertions.
use super::*;
#[path = "async_owned_fault_injection.rs"]
mod injection;
const FAULT_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn owners [packet] (if (nil? packet) [] (mapv :owner packet)))
(defn transfer [packet ticket mode]
 (future
  (try
   (when (= mode 2) (throw :source-control))
   (let [reply (await (host/transfer packet ticket 0))]
    (if (= mode 1)
     (do (doseq [owner (owners (suss.result/value reply))] (suss.resource/close! owner)) (suss.result/ok nil))
     reply))
   (catch :default error
    (host/probe 999)
    (when (= mode 2) (doseq [owner (owners packet)] (suss.resource/close! owner)))
    (suss.result/err "caught-source-control"))
   (finally (host/probe 777)))))"#;

fn native(fault: Option<&'static str>) -> Linker<State> {
    let mut linker = linker_fault(true, fault);
    linker.root()
        .func_wrap(
            "probe",
            |ctx: StoreContextMut<'_, State>, (value,): (u32,)| {
                ctx.data().trace.lock().unwrap().reads.push(value);
                Ok(())
            },
        )
        .unwrap();
    linker
}
fn packet(store: &mut Store<State>, scope: usize) -> wasmtime::Result<Packet> {
    let mut values = Vec::new();
    for index in 0..2 {
        let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993][(scope + index) % 3];
        let owner = fresh(&mut store.as_context_mut(), value)?;
        values.push(Parcel {
            owner,
            info: (
                value.wrapping_add(17),
                format!("fault-{scope}-{index} λ\u{0}🦀"),
            ),
        });
    }
    Ok(Some(values))
}
#[test]
fn async_resource_static_exports_native_vm_faults_retire_pending_sibling_before_inspection() {
    let production = compile_config(true, FAULT_SOURCE, false, true);
    for observe in [false, true] {
        let bytes = if observe {
            async_owned_result_stats::instrument(&async_ownership_stats::instrument(
                &canonical_stats::instrument(&production),
            ))
        } else {
            production.clone()
        };
        artifact(
            &format!("static-export-fault-healthy-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        for source_error in [false, true] {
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
            macro_rules! healthy {
                ($value:expr) => {
                    match $value {
                        Ok(value) => value,
                        Err(error) => {
                            drop(store);
                            panic!("healthy fault control Store retired: {error:#}");
                        }
                    }
                };
            }
            store.set_fuel(100_000_000).unwrap();
            let instance = healthy!(drive(
                native(None).instantiate_async(&mut store, &component)
            ));
            let (_, parent) = instance.get_export(&mut store, None, "service").unwrap();
            let (_, index) = instance
                .get_export(&mut store, Some(&parent), "[static]marker.transfer")
                .unwrap();
            let run = instance
                .get_typed_func::<(Packet, u32, u32), (Reply,)>(&mut store, index)
                .unwrap();
            let input = healthy!(packet(&mut store, 0));
            let execution = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(
                    run.call_concurrent(accessor, (input, 10, if source_error { 2 } else { 0 }))
                );
                if !source_error {
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(call.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&10) {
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
                        s.released.insert(10);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                }
                call.await
            }))
            .and_then(|result| result);
            match healthy!(execution).0 {
                Err(text) => {
                    assert!(source_error);
                    assert_eq!(text, "caught-source-control");
                }
                Ok(Some(values)) => {
                    assert!(!source_error);
                    assert_eq!(values.len(), 2);
                    for value in values {
                        drop(store.data_mut().table.delete(value.owner).unwrap());
                    }
                }
                _ => panic!("unexpected healthy control outcome"),
            }
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                assert_eq!(s.backing_drops.len(), 2);
                assert_eq!(
                    s.reads,
                    if source_error {
                        vec![999, 777]
                    } else {
                        vec![777]
                    }
                );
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
                    }
                }
                for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            println!(
                "static-export-fault-healthy observed={observe} source-error={source_error} backing-drops=2 source-catch-observable=true checked-return-GC=true live=0"
            );
        }
    }
    for mode in [
        "native-operation",
        "export-serialization",
        "lift-before-receipt",
        "returned-free",
        "native-cleanup",
    ] {
        artifact(
            &format!("static-export-fault-{mode}-production"),
            &production,
        );
        let (original, target) = match mode {
            "export-serialization" => {
                let (bytes, function) = injection::trap_codec(&production, "return-result", 2, 2);
                (bytes, Some(function))
            }
            "lift-before-receipt" => {
                let (bytes, function) = injection::trap_codec(&production, "read-result", 1, 2);
                (bytes, Some(function))
            }
            "returned-free" => {
                let (bytes, function) = injection::trap_codec(&production, "release", 2, 2);
                (bytes, Some(function))
            }
            _ => (production.clone(), None),
        };
        if let Some(function) = target {
            println!(
                "static-export-fault-injection mode={mode} codec=0 function={function} original-instructions-retained=true one-real-unreachable=true"
            );
        }
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-fault-{mode}-observed-{observe}"),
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
            let instance = match drive(native(Some(mode)).instantiate_async(&mut store, &component))
            {
                Ok(instance) => instance,
                Err(error) => {
                    drop(store);
                    panic!("fault setup Store consumed: {error:#}");
                }
            };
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
            let a_packet = match packet(&mut store, 0) {
                Ok(packet) => packet,
                Err(error) => {
                    drop(store);
                    panic!("native setup Store consumed: {error:#}");
                }
            };
            let b_packet = match packet(&mut store, 1) {
                Ok(packet) => packet,
                Err(error) => {
                    drop(store);
                    panic!("native setup Store consumed: {error:#}");
                }
            };
            let execution = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(runs[0].call_concurrent(
                    accessor,
                    (a_packet, 10, if mode == "native-cleanup" { 1 } else { 0 })
                ));
                let mut b = pin!(runs[1].call_concurrent(accessor, (b_packet, 20, 0)));
                std::future::poll_fn(|cx| {
                    async_owned_nested::require_pending(b.as_mut(), cx)?;
                    async_owned_nested::require_pending(a.as_mut(), cx)?;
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
                {
                    let mut s = trace.lock().unwrap();
                    s.released.insert(10);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let _ = a.await?;
                Err::<(), _>(wasmtime::Error::msg("injected fault did not abort target"))
            }))
            .and_then(|result| result);
            // No further guest entry, diagnostic, GC, free or recovery is safe.
            drop(store);
            let error = execution.unwrap_err();
            let message = format!("{error:#}");
            let s = trace.lock().unwrap();
            println!(
                "static-export-failed-store-consumed mode={mode} observed={observe} starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} probes={:?} live={:?} error={message}",
                s.starts,
                s.returned,
                s.canonical_drops,
                s.backing_drops,
                s.io_drops,
                s.reads,
                s.live
            );
            assert!(!message.contains("injected fault did not abort target"));
            if mode.starts_with("native-") {
                assert!(message.contains(if mode == "native-operation" {
                    "static-export-native-operation-fault"
                } else {
                    "static-export-native-cleanup-fault"
                }));
            } else {
                assert!(message.contains("unreachable"));
            }
            assert_eq!(
                s.starts.keys().copied().collect::<Vec<_>>(),
                [100, 101, 200, 201]
            );
            assert!(!s.returned.contains(&20));
            assert!(s.live.is_empty());
            let mut backing = s.backing_drops.clone();
            backing.sort();
            assert_eq!(backing, [1, 2, 3, 4]);
            let mut io = s.io_drops.clone();
            io.sort();
            assert_eq!(io, [10, 20]);
            assert!(
                !s.reads.contains(&999),
                "fatal errors must never become Source recovery"
            );
            if mode == "export-serialization" {
                assert_eq!(
                    s.reads,
                    [777],
                    "healthy finally precedes export serialization fault"
                );
            } else {
                assert!(s.reads.is_empty());
            }
            if mode == "native-cleanup" {
                assert_eq!(s.canonical_drops.len(), 1);
            } else {
                assert!(s.canonical_drops.is_empty());
            }
        }
    }
}
