//! Immediately Ready host work must yield to a sibling's completed native I/O.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker, TypedFunc, Val},
};

const WIT: &str = r#"package test:export-fairness;
world api {
 import io:async func(ticket:u32)->string;
 import fast:async func(value:u32)->u32;
 import mark:func()->u32;
 export slow:async func(ticket:u32)->u32;
 export burst:async func(limit:u32)->u32;
 export peek:func()->tuple<u32,u32>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized))
(def calls 0) (def peeks 0)
(defn slow [ticket]
 (future
  (if (== marker 1) nil (throw "initialization replay"))
  (if (= (await (host/io ticket)) (str "ready-λ\u0000𝄞-" ticket)) nil (throw "I/O payload changed"))
  (sync/mark)))
(defn burst [limit]
 (future
  (if (== marker 1) nil (throw "initialization replay"))
  (set! calls 0)
  (loop [index 0]
   (if (< index limit)
    (let [reply (await (host/fast index))]
     (if (== reply (+ index 1)) nil (throw "immediate work reordered"))
     (set! calls (+ calls 1)) (recur (+ index 1))) calls))))
(defn peek [] (set! peeks (+ peeks 1)) (list calls peeks))"#;

#[derive(Default)]
struct Trace {
    ticket: u32,
    limit: u32,
    fast: u32,
    fast_drops: u32,
    io_started: bool,
    io_polled: bool,
    io_returned: bool,
    io_dropped: bool,
    release_io: bool,
    fast_at_ready: Option<u32>,
    fast_at_mark: Option<u32>,
    rejected_reentries: u32,
    wakers: Vec<Waker>,
}
struct Operation(bool, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        let mut s = self.1.lock().unwrap();
        if self.0 {
            assert!(!s.io_dropped);
            s.io_dropped = true;
        } else {
            s.fast_drops += 1;
        }
    }
}

#[test]
fn ready_native_io_is_not_starved_by_immediate_work_and_rejected_sync_reentry() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["slow", "burst", "peek"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        imports: vec![("mark".into(), Symbol::namespaced("sync", "mark"))],
        async_imports: ["io", "fast"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: n.into(),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    for (kind, bytes, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("export-fairness-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let saved_peek = Arc::new(Mutex::new(None::<TypedFunc<(), ((u32, u32),)>>));
        let mut linker = Linker::new(engine());
        let native = trace.clone();
        linker
            .root()
            .func_new_concurrent("io", move |accessor, _, params, results| {
                let [Val::U32(ticket)] = params else {
                    panic!("complete I/O request")
                };
                let ticket = *ticket;
                {
                    let mut s = native.lock().unwrap();
                    assert_eq!(s.ticket, ticket);
                    assert!(!s.io_started);
                    s.io_started = true;
                }
                let native = native.clone();
                let operation = Operation(true, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.io_polled = true;
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if s.release_io {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::String(format!("ready-λ\0𝄞-{ticket}"));
                    let mut s = native.lock().unwrap();
                    assert!(!s.io_returned);
                    s.io_returned = true;
                    s.fast_at_ready = Some(s.fast);
                    Ok(())
                })
            })
            .unwrap();
        let native = trace.clone();
        let reentry = saved_peek.clone();
        linker.root().func_new_concurrent("fast",move |accessor,_,params,results|{
            let [Val::U32(value)]=params else{panic!("complete immediate request")};let value=*value;
            let native=native.clone();let reentry=reentry.clone();let operation=Operation(false,native.clone());
            // No await or forced Pending: this native future is Ready on its
            // first poll, even when it witnesses the prohibited sync API call.
            Box::pin(async move {
                let _operation=operation;
                if value==0 {
                    let peek=reentry.lock().unwrap().unwrap();
                    let error=accessor.with(|mut access|peek.call(access.as_context_mut(),())).unwrap_err();
                    assert!(error.to_string().contains("store configuration requires that `*_async` functions are used instead"),"pinned synchronous reentry diagnostic: {error:#}");
                    native.lock().unwrap().rejected_reentries+=1;
                }
                accessor.with(|mut access|access.as_context_mut().gc(None)).unwrap();
                let mut s=native.lock().unwrap();assert_eq!(value,s.fast);assert!(s.fast<s.limit);assert!(s.io_polled);
                s.fast+=1;if value==0{s.release_io=true;for w in s.wakers.drain(..){w.wake();}}
                results[0]=Val::U32(value+1);Ok(())
            })
        }).unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new("mark", move |mut store, _, params, results| {
                assert!(params.is_empty());
                let mut s = native.lock().unwrap();
                assert!(s.io_returned && s.io_dropped);
                assert!(s.fast_at_mark.is_none());
                let ready = s.fast_at_ready.unwrap();
                assert!(ready >= 1 && ready <= s.fast);
                assert!(
                    s.fast < s.limit,
                    "completed I/O was starved until all immediate work finished"
                );
                s.fast_at_mark = Some(s.fast);
                results[0] = Val::U32(s.fast);
                drop(s);
                store.gc(None)?;
                Ok(())
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let slow = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "slow")
            .unwrap();
        let burst = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "burst")
            .unwrap();
        let peek = instance
            .get_typed_func::<(), ((u32, u32),)>(&mut store, "peek")
            .unwrap();
        *saved_peek.lock().unwrap() = Some(peek);
        let memory = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let operations = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                .unwrap()
        });
        let drivers = if observe {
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
        for (round, limit) in [64, 257, 4096].into_iter().enumerate() {
            let ticket = 17 + round as u32;
            *trace.lock().unwrap() = Trace {
                ticket,
                limit,
                ..Default::default()
            };
            // Each requested native call executes a compiled source await and
            // loop body. Bound work by both this explicit count and drive's
            // deadline; a fixed one-call budget truncates the long burst.
            let fuel_budget = 100_000_000 + u64::from(limit) * 1_000_000;
            store.set_fuel(fuel_budget).unwrap();
            let at_io = drive(store.run_concurrent(async |accessor| {
                let mut io = pin!(slow.call_concurrent(accessor, (ticket,)));
                std::future::poll_fn(|cx| {
                    assert!(io.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.io_polled {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                let mut busy = pin!(burst.call_concurrent(accessor, (limit,)));
                let mark = std::future::poll_fn(|cx| {
                    assert!(
                        busy.as_mut().poll(cx).is_pending(),
                        "immediate stream finished before ready I/O"
                    );
                    io.as_mut().poll(cx)
                })
                .await
                .unwrap()
                .0;
                assert!((1..limit).contains(&mark));
                assert_eq!(busy.await.unwrap().0, limit);
                mark
            }))
            .unwrap();
            assert_eq!(
                drive(peek.call_async(&mut store, ())).unwrap().0,
                (limit, round as u32 + 1),
                "rejected synchronous reentry must not execute source peek"
            );
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.fast, limit);
                assert_eq!(s.fast_drops, limit);
                assert!(s.io_returned && s.io_dropped);
                assert_eq!(s.fast_at_mark, Some(at_io));
                assert_eq!(s.rejected_reentries, 1);
            }
            if observe {
                assert_eq!(
                    drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                    0
                );
                assert_eq!(
                    drive(operations.unwrap().call_async(&mut store, ()))
                        .unwrap()
                        .0,
                    128u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            let fuel_used = fuel_budget - store.get_fuel().unwrap();
            println!(
                "export-fairness kind={kind} limit={limit} immediate-calls-at-io={at_io} source-peeks={} rejected-sync-reentry=1 native-drops={} canonical-and-roots-retired=true fuel-used={fuel_used} fuel-budget={fuel_budget}",
                round + 1,
                limit + 1
            );
        }
    }
}
