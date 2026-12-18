//! Actual native/VM faults consume the failed Store before Rust-only inspection.
use super::async_owned_nested::{Packet, Reply, WORLD, packet};
use super::*;

#[path = "async_owned_fault_injection.rs"]
mod injection;
use injection::trap_codec;

fn source(cleanup: bool) -> String {
    let source = super::async_owned_nested::SOURCE.replace(
        "returned (await request)",
        "returned (try (await request) (catch :default error (host/open 123)))",
    );
    if !cleanup {
        return source;
    }
    source
        + r#"
(defn run [packet ticket fail]
 (future
  (let [returned (try (await (host/nested packet ticket fail)) (catch :default error (host/open 123)))]
   (try (mapv (fn [owner] (suss.resource/close! owner)) (owners (result/unwrap! returned)))
        (catch :default error (host/open 123)))
   returned)))"#
}
fn native_linker(mode: &str, static_imports: bool) -> Linker<State> {
    let mut linker =
        super::async_owned_nested::native_linker_with_failure_and_static(if mode == "native-operation" {
            Some(10)
        } else {
            None
        }, static_imports);
    if mode == "native-cleanup" {
        linker.allow_shadowing(true);
        linker
            .instance(PROVIDER)
            .unwrap()
            .resource(
                "counter",
                ResourceType::host::<HostCounter>(),
                |ctx: StoreContextMut<'_, State>, rep| {
                    let owner = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(rep))?;
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .canonical_drops
                        .push(owner.id);
                    // Keep the actual backing in the native table until Store teardown.
                    Err(wasmtime::Error::msg("nested-owned-native-cleanup-fault"))
                },
            )
            .unwrap();
    }
    linker
}
#[test]
fn owned_nested_faults_abort_operation_serialization_lift_and_cleanup_with_pending_sibling() {
    check_owned_nested_faults_with_static(false);
}
pub(super) fn check_owned_nested_faults_with_static(static_imports: bool) {
    let label = if static_imports { "async-static-fault" } else { "async-owned-fault" };
    let production = super::async_owned_nested::compile_source_with_static(&source(false), WORLD, &["run"], static_imports);
    let cleanup = super::async_owned_nested::compile_source_with_static(&source(true), WORLD, &["run"], static_imports);
    for mode in [
        "native-operation",
        "export-serialization",
        "lift-before-receipt",
        "returned-free",
        "native-cleanup",
    ] {
        let production = if mode == "native-cleanup" {
            &cleanup
        } else {
            &production
        };
        artifact(&format!("{label}-{mode}-production"), production);
        let (original, target) = match mode {
            "export-serialization" => {
                let (b, f) = trap_codec(production, "return-result", 2, 3);
                (b, Some(f))
            }
            "lift-before-receipt" => {
                let (b, f) = trap_codec(production, "read-result", 1, 3);
                (b, Some(f))
            }
            "returned-free" => {
                let (b, f) = trap_codec(production, "release", 2, 3);
                (b, Some(f))
            }
            _ => (production.clone(), None),
        };
        if let Some(function) = target {
            println!(
                "{label}-injection mode={mode} codec=0 function={function} original-instructions-retained=true one-real-unreachable=true"
            );
        }
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("{label}-{mode}-observed-{observe}"),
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
            let instance = match drive(native_linker(mode, static_imports).instantiate_async(&mut store, &component)) {
                Ok(instance) => instance,
                Err(error) => { drop(store); panic!("fault fixture instantiation Store consumed: {error:#}"); }
            };
            let run = instance
                .get_typed_func::<(Packet, u32, bool), (Reply,)>(&mut store, "run")
                .unwrap();
            let a_packet = packet(&mut store, 10, 0, 0);
            let b_packet = packet(&mut store, 20, 0, 0);
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (a_packet, 10, false)));
                let mut b = pin!(run.call_concurrent(accessor, (b_packet, 20, false)));
                std::future::poll_fn(|cx| {
                    if let Err(error) = super::async_owned_nested::require_pending(b.as_mut(), cx) { return Poll::Ready(Err(error)); }
                    if let Err(error) = super::async_owned_nested::require_pending(a.as_mut(), cx) { return Poll::Ready(Err(error)); }
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        assert_eq!(s.live.len(), 4);
                        s.released.insert(10);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Poll::Ready(Ok::<(), wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                let _ = a.await?;
                Err::<(), _>(wasmtime::Error::msg("fault injection did not abort A"))
            }))
            .and_then(|result| result);
            // Consume all source state and the pending sibling before trace.
            drop(store);
            let error = result.unwrap_err();
            let message = format!("{error:#}");
            let s = trace.lock().unwrap();
            println!(
                "async-owned-failed-store-consumed mode={mode} observed={observe} starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?} error={message}",
                s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live
            );
            assert!(!message.contains("fault injection did not abort A"));
            if mode.starts_with("native-") {
                assert!(message.contains(if mode == "native-operation" {
                    "nested-owned-native-operation-fault"
                } else {
                    "nested-owned-native-cleanup-fault"
                }));
            } else {
                assert!(
                    message.contains("unreachable"),
                    "actual VM trap required: {message}"
                );
            }
            assert_eq!(
                s.starts.keys().copied().collect::<Vec<_>>(),
                vec![100, 101, 200, 201]
            );
            assert!(!s.returned.contains(&20));
            assert!(s.live.is_empty());
            let mut backing = s.backing_drops.clone();
            backing.sort();
            assert_eq!(
                backing,
                vec![1, 2, 3, 4],
                "no source recovery constructor may run"
            );
            let mut io = s.io_drops.clone();
            io.sort();
            assert_eq!(io, vec![10, 20]);
            if mode == "native-cleanup" {
                assert_eq!(s.canonical_drops.len(), 1);
            } else {
                assert!(s.canonical_drops.is_empty());
            }
        }
    }
}
