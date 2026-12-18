//! Lexical resource scopes close synchronously, including a returned future.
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
    AsContextMut, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};
const WIT: &str = r#"package test:mixed-resource-scopes;
interface storage { resource counter { constructor(value:u32); read:func()->u32; } }
world api { import storage:storage; import wait:async func(ticket:u32)->u32;
 export run:async func(ticket:u32,exceptional:bool)->tuple<u32,u32,bool,bool>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [ticket exceptional]
 (let [kept (atom nil)]
  (try
   (suss.resource/call-with-scope
    (fn []
     (let [a (host/open ticket) b (host/open (+ 100 ticket)) value (host/read a)]
      (reset! kept a)
      (if exceptional (throw "lexical sentinel")
       (future
        (let [reply (await (host/wait ticket))
              closed (try (do (host/read a) false) (catch :default error true))]
         (list value reply closed false)))))))
   (catch :default error
    (future
     (let [reply (await (host/wait ticket))
           closed (try (do (host/read @kept) false) (catch :default error true))]
      (list ticket reply closed true)))))))"#;
#[derive(Default)]
struct Trace {
    opened: Vec<u32>,
    canonical: Vec<u32>,
    backing: Vec<u32>,
    reads: Vec<u32>,
    starts: Vec<u32>,
    polled: Vec<u32>,
    returned: Vec<u32>,
    io_drops: Vec<u32>,
    released: Vec<u32>,
    wakers: Vec<Waker>,
}
struct Counter(u32, Arc<Mutex<Trace>>);
impl Drop for Counter {
    fn drop(&mut self) {
        self.1.lock().unwrap().backing.push(self.0);
    }
}
struct Operation(u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.1.lock().unwrap().io_drops.push(self.0);
    }
}
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
}
#[test]
fn lexical_scopes_close_in_reverse_order_before_returned_future_io() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            imports: [
                ("storage#[constructor]counter", "open"),
                ("storage#[method]counter.read", "read"),
            ]
            .into_iter()
            .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
            .collect(),
            async_imports: vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            ..Default::default()
        },
    )
    .unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-scopes-observed"
            } else {
                "mixed-resource-scopes-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::<State>::new(engine());
        let mut provider = linker.instance("storage").unwrap();
        provider
            .resource(
                "counter",
                ResourceType::host::<Counter>(),
                |mut ctx: StoreContextMut<'_, State>, rep| {
                    let c = ctx
                        .data_mut()
                        .table
                        .delete(Resource::<Counter>::new_own(rep))?;
                    ctx.data().trace.lock().unwrap().canonical.push(c.0);
                    drop(c);
                    ctx.gc(None)?;
                    Ok(())
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[constructor]counter",
                |mut ctx: StoreContextMut<'_, State>, (value,): (u32,)| {
                    let trace = ctx.data().trace.clone();
                    trace.lock().unwrap().opened.push(value);
                    let c = ctx.data_mut().table.push(Counter(value, trace))?;
                    Ok((c,))
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[method]counter.read",
                |mut ctx: StoreContextMut<'_, State>, (c,): (Resource<Counter>,)| {
                    assert!(!c.owned());
                    let value = ctx.data().table.get(&c)?.0;
                    ctx.data().trace.lock().unwrap().reads.push(value);
                    ctx.gc(None)?;
                    Ok((value,))
                },
            )
            .unwrap();
        linker
            .root()
            .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
                Box::pin(async move {
                    let trace = accessor.with(|mut a| a.as_context_mut().data().trace.clone());
                    {
                        let mut s = trace.lock().unwrap();
                        assert!(
                            s.canonical.contains(&ticket) && s.canonical.contains(&(100 + ticket))
                        );
                        assert_eq!(s.canonical, s.backing);
                        s.starts.push(ticket);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let _op = Operation(ticket, trace.clone());
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = trace.lock().unwrap();
                        if first {
                            first = false;
                            s.polled.push(ticket);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else if s.released.contains(&ticket) {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    trace.lock().unwrap().returned.push(ticket);
                    Ok((ticket + 1000,))
                })
            })
            .unwrap();
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
            },
        );
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(u32, bool), ((u32, u32, bool, bool),)>(&mut store, "run")
            .unwrap();
        drive(store.run_concurrent(async |accessor| {
            let mut a = pin!(run.call_concurrent(accessor, (1, false)));
            let mut b = pin!(run.call_concurrent(accessor, (2, true)));
            std::future::poll_fn(|cx| {
                assert!(a.as_mut().poll(cx).is_pending());
                assert!(b.as_mut().poll(cx).is_pending());
                let mut s = trace.lock().unwrap();
                if s.polled.len() == 2 {
                    assert_eq!(s.canonical, [101, 1, 102, 2]);
                    assert_eq!(s.reads, [1, 2]);
                    s.released.push(2);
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
            assert_eq!(b.as_mut().await?.0, (2, 1002, true, true));
            {
                let mut s = trace.lock().unwrap();
                assert_eq!(s.returned, [2]);
                assert_eq!(s.io_drops, [2]);
                s.released.push(1);
                for w in s.wakers.drain(..) {
                    w.wake();
                }
            }
            assert_eq!(a.as_mut().await?.0, (1, 1001, true, false));
            Ok::<(), wasmtime::Error>(())
        }))
        .unwrap()
        .unwrap();
        store.gc(None).unwrap();
        {
            let s = trace.lock().unwrap();
            assert_eq!(s.opened, [1, 101, 2, 102]);
            assert_eq!(s.canonical, [101, 1, 102, 2]);
            assert_eq!(s.backing, s.canonical);
            assert_eq!(s.reads, [1, 2]);
            assert_eq!(s.returned, [2, 1]);
            assert_eq!(s.io_drops, [2, 1]);
        }
        if observe {
            for name in ["canonical-stats", "async-ownership-stats"] {
                let f = instance
                    .get_typed_func::<(), (u64,)>(&mut store, name)
                    .unwrap();
                let value = drive(f.call_async(&mut store, ())).unwrap().0;
                if name == "canonical-stats" {
                    assert_eq!(value, 0);
                } else {
                    assert_eq!(value & 0xffff_ffff, 0);
                    assert!(value >> 32 <= 128);
                }
            }
            let f = instance
                .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                .unwrap();
            assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
        }
        println!(
            "mixed-resource-scopes observed={observe} resources=4 reverse-close=true future-does-not-extend-scope=true errors-caught=true read-after-close-provider-effects=0 io-drops=2"
        );
    }
}
