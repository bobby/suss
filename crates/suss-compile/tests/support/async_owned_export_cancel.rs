//! Actual event6 while an own-result source root is already Ready. The source
//! retains A's claimed owner until an explicit close after ACK; B's own result
//! travels through the caller's canonical task.return into a typed host owner.
use super::async_owned_event6::{caller_with_template, member};
use super::*;

const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def kept nil) (def target-root nil)
(defn root-status [] (if (nil? target-root) 0 (suss.internal.async/status target-root)))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn close-kept []
 (let [owner kept]
  (try (list (host/identity owner) (host/read owner))
   (finally (suss.resource/close! owner) (set! kept nil)))))
(defn invoke [owner ticket]
 (let [value (host/read owner) identity (host/identity owner)
       request (host/relay owner ticket)
       child (if (== ticket 1)
               (future
                (try (await (host/consume (host/open 31) 101 false))
                 (finally (await (host/consume (host/open 41) 401 false))))) nil)
       task (future
             (let [returned (await request)]
              (if (and (== value (host/read returned)) (== identity (host/identity returned))
                       (rejected (fn [] (host/read owner))))
               nil (throw "owned export changed identity/value or revived input alias"))
              (if (== ticket 1) (set! kept returned) nil)
              returned))]
  (if (== ticket 1) (set! target-root task) nil)
  task))
(defn run [owner ticket] (invoke owner ticket))
(defn run-alt [owner ticket] (invoke owner ticket))"#;

fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = WIT[..WIT.find("world api").unwrap()].to_owned()
        + r#"world api {
 import storage; use storage.{counter};
 export root-status:func()->u32;
 export close-kept:func()->tuple<u32,u64>;
 export run:async func(value:own<counter>,ticket:u32)->own<counter>;
 export run-alt:async func(value:own<counter>,ticket:u32)->own<counter>;
}"#;
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "root-status", "close-kept"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: ["relay", "consume"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{n}"),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    println!(
        "public-file-aot owned-export-ready-cancel compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}

#[test]
fn canonical_cancel_of_ready_owned_export_preserves_source_owner_before_handoff() {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, suss) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-owned-export-ready-source-observed-{observe}"),
            &suss,
        );
        let bytes = caller_with_template(
            include_bytes!("../fixtures/canonical_owned_export_ready_cancel.wasm"),
            &suss,
        );
        artifact(
            &format!("async-owned-export-ready-caller-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = linker();
        let ack_trace = trace.clone();
        linker
            .root()
            .func_wrap("ack", move |_: StoreContextMut<'_, State>, (): ()| {
                let mut s = ack_trace.lock().unwrap();
                s.ack = true;
                let target = s.starts[&1].0;
                let sibling = s.starts[&2].0;
                if s.live.keys().copied().collect::<Vec<_>>() != [target, sibling] {
                    return Err(wasmtime::Error::msg(
                        "cancelled Ready result lost source ownership or cleanup did not retire",
                    ));
                }
                assert!(
                    s.canonical_drops.is_empty(),
                    "neither owned result has been disposed or exported before A ACK"
                );
                assert!(s.cancel_requested && s.returned.contains(&1) && s.returned.contains(&401));
                assert!(!s.returned.contains(&2) && !s.returned.contains(&101));
                assert!(!s.io_drops.contains(&2));
                assert_eq!(
                    s.reads.iter().filter(|id| **id == target).count(),
                    2,
                    "source read before move and after returned lift"
                );
                Ok(())
            })
            .unwrap();
        let request_trace = trace.clone();
        linker
            .root()
            .func_wrap(
                "cancel-requested",
                move |_: StoreContextMut<'_, State>, (): ()| {
                    let mut s = request_trace.lock().unwrap();
                    s.cancel_requested = true;
                    assert!(!s.returned.contains(&401));
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                },
            )
            .unwrap();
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
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let i = member(instance, &mut store, "close-kept");
        let close = instance
            .get_typed_func::<(), ((u32, u64),)>(&mut store, i)
            .unwrap();
        let i = member(instance, &mut store, "root-status");
        let status = instance
            .get_typed_func::<(), (u32,)>(&mut store, i)
            .unwrap();
        let mut stats = Vec::new();
        let mut drivers = Vec::new();
        if observe {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
            ] {
                let i = member(instance, &mut store, name);
                stats.push(
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, i)
                        .unwrap(),
                );
            }
            for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                let i = member(instance, &mut store, name);
                drivers.push(
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap(),
                );
            }
        }
        let scopes = std::env::var("SUSS_ASYNC_OWNED_READY_CANCEL_SCOPES")
            .map_or(16, |value| value.parse::<u32>().unwrap());
        assert!(scopes >= 16);
        for distinct in [false, true] {
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let run = instance
                    .get_typed_func::<(u32,), (Resource<HostCounter>,)>(
                        &mut store,
                        if distinct {
                            "cancel-different"
                        } else {
                            "cancel-same"
                        },
                    )
                    .unwrap();
                let execution = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (scope,)));
                    std::future::poll_fn(|cx| {
                        match call.as_mut().poll(cx) {
                            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                            Poll::Ready(Ok(_)) => {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "owned caller returned before sibling release",
                                )));
                            }
                            Poll::Pending => (),
                        }
                        let mut s = trace.lock().unwrap();
                        if [1, 2, 101].iter().all(|t| s.polled.contains(t)) {
                            s.released.insert(1);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        if s.cancel_requested && s.polled.contains(&401) {
                            s.released.insert(401);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        if s.ack {
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    assert_eq!(
                        status.call_concurrent(accessor, ()).await?.0,
                        1,
                        "canonical cancellation preserves Ready first outcome"
                    );
                    if observe {
                        assert_ne!(stats[0].call_concurrent(accessor, ()).await?.0, 0);
                        assert_eq!(
                            stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                            1
                        );
                        assert_eq!(
                            stats[2].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                            1
                        );
                        for (i, f) in drivers.iter().enumerate() {
                            assert_eq!(
                                f.call_concurrent(accessor, ()).await?.0,
                                u32::from(i == usize::from(distinct))
                            );
                        }
                    }
                    let (target, target_value) = {
                        let s = trace.lock().unwrap();
                        (s.starts[&1].0, s.starts[&1].1)
                    };
                    assert_eq!(
                        close.call_concurrent(accessor, ()).await?.0,
                        (target, target_value)
                    );
                    {
                        let mut s = trace.lock().unwrap();
                        let sibling = s.starts[&2].0;
                        assert_eq!(s.live.keys().copied().collect::<Vec<_>>(), [sibling]);
                        assert_eq!(s.canonical_drops, [target]);
                        assert!(!s.returned.contains(&2));
                        s.released.insert(2);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let owner = call.await?.0;
                    assert!(owner.owned());
                    Ok::<_, wasmtime::Error>(owner)
                }));
                let returned = match execution.and_then(|result| result) {
                    Ok(owner) => owner,
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!(
                            "failed-owned-export-store-consumed ack={} starts={:?} returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}",
                            s.ack,
                            s.starts,
                            s.returned,
                            s.canonical_drops,
                            s.backing_drops,
                            s.io_drops,
                            s.live
                        );
                        panic!("owned Ready cancellation failed: {error:#}");
                    }
                };
                let owner = store.data_mut().table.delete(returned).unwrap();
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(
                        (owner.id, owner.value, (&*owner as *const Counter) as usize),
                        s.starts[&2]
                    );
                    assert_eq!(s.canonical_drops, [s.starts[&1].0]);
                }
                drop(owner);
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    assert!(s.live.is_empty());
                    assert_eq!(s.backing_drops.len(), 4);
                    assert_eq!(s.io_drops.len(), 4);
                }
                if observe {
                    assert_eq!(drive(stats[0].call_async(&mut store, ())).unwrap().0, 0);
                    for (i, f) in stats[1..].iter().enumerate() {
                        let n = drive(f.call_async(&mut store, ())).unwrap().0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= if i == 1 { 2 } else { 256 });
                    }
                    for f in &drivers {
                        assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 3);
                println!(
                    "async-owned-export-ready observed={observe} distinct={distinct} scope={scope} real-ready-root=true source-owner-retained-before-handoff=true explicit-source-close=1 typed-caller-owner-dispose=1 backing-drops=4 io-drops=4 source-canonical-drops=1"
                );
            }
        }
    }
}
