//! Nominal aliases, canonical dependencies and type-only resource providers in
//! a world with a genuinely pending ordinary async import. Native Rust types
//! independently enforce the identities selected by the compiler.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    collections::BTreeMap,
    future::Future,
    marker::PhantomData,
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
const WIT: &str = r#"package test:mixed-resource-contexts@1.0.0;
interface counters { resource counter { constructor(value:u64); read:func()->u64; relay:static func(value:own<counter>,tag:u8)->own<counter>; } }
interface view {use counters.{counter as object}; inspect:func(value:borrow<object>)->u64;}
interface types {resource marker;}
interface factory {use types.{marker as token}; make:func(value:u64)->own<token>; read:func(value:borrow<token>)->u64;}
world api {
 import counters;import left:counters;import right:counters;import view;import types;import factory;
 import wait:async func(value:u64)->u64;
 export hold:async func(value:u64)->u64;
 export check:func(value:u64)->tuple<u64,u64,u64,u64>;
}"#;
const SOURCE: &str = r#"(ns app (:require [left] [right] [canonical] [view] [factory] [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn reject [f] (when-not (try (do (f) false) (catch :default error true)) (throw "cross-provider or malformed argument accepted")))
(defn hold [value] (future (let [owner (canonical/open value)] (try (await (host/wait value)) (canonical/read owner) (finally (suss.resource/close! owner))))))
(defn check [value]
 (let [l (left/open value) r (right/open (+ value 1)) c (canonical/open (+ value 2)) m (factory/make (+ value 3))]
  (reject (fn [] (left/read r)))
  (reject (fn [] (right/read l)))
  (reject (fn [] (view/inspect l)))
  (reject (fn [] (view/inspect r)))
  (reject (fn [] (factory/read c)))
  (reject (fn [] (left/relay l 300)))
  (let [ll (left/relay l 7) rr (right/relay r 7)]
   (reject (fn [] (left/read l)))
   (reject (fn [] (right/read r)))
   (try (list (left/read ll) (right/read rr) (view/inspect c) (factory/read m))
    (finally (suss.resource/close! m) (suss.resource/close! c) (suss.resource/close! rr) (suss.resource/close! ll))))))"#;
#[derive(Default)]
struct Trace {
    live: BTreeMap<u32, (usize, u64)>,
    events: Vec<(usize, &'static str, u32)>,
    drops: Vec<u32>,
    canonical: Vec<u32>,
    wait_started: bool,
    wait_polled: bool,
    released: bool,
    io_drops: u32,
    wakers: Vec<Waker>,
}
struct Counter<M: Side> {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
    side: PhantomData<M>,
}
impl<M: Side> Drop for Counter<M> {
    fn drop(&mut self) {
        let mut s = self.trace.lock().unwrap();
        assert_eq!(s.live.remove(&self.id), Some((M::INDEX, self.value)));
        s.drops.push(self.id);
    }
}
struct Operation(Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.0.lock().unwrap().io_drops += 1;
    }
}
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
    next: u32,
}
trait Side: Send + Sync + 'static {
    const INDEX: usize;
}
struct Left;
struct Right;
struct Primary;
struct Marker;
impl Side for Left {
    const INDEX: usize = 0;
}
impl Side for Right {
    const INDEX: usize = 1;
}
impl Side for Primary {
    const INDEX: usize = 2;
}
impl Side for Marker {
    const INDEX: usize = 3;
}
fn make<M: Side>(
    ctx: &mut StoreContextMut<'_, State>,
    value: u64,
) -> wasmtime::Result<Resource<Counter<M>>> {
    let id = ctx.data().next;
    ctx.data_mut().next += 1;
    let trace = ctx.data().trace.clone();
    {
        let mut s = trace.lock().unwrap();
        assert!(s.live.insert(id, (M::INDEX, value)).is_none());
        s.events.push((M::INDEX, "open", id));
    }
    Ok(ctx.data_mut().table.push(Counter {
        id,
        value,
        trace,
        side: PhantomData,
    })?)
}
fn resource<M: Side>(linker: &mut Linker<State>, name: &str, res: &str) {
    linker
        .instance(name)
        .unwrap()
        .resource(
            res,
            ResourceType::host::<Counter<M>>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                let c = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<Counter<M>>::new_own(rep))?;
                ctx.data().trace.lock().unwrap().canonical.push(c.id);
                drop(c);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
}
fn provider<M: Side>(linker: &mut Linker<State>, name: &str) {
    resource::<M>(linker, name, "counter");
    let mut p = linker.instance(name).unwrap();
    p.func_wrap(
        "[constructor]counter",
        |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| Ok((make::<M>(&mut ctx, value)?,)),
    )
    .unwrap();
    p.func_wrap(
        "[method]counter.read",
        |mut ctx: StoreContextMut<'_, State>, (r,): (Resource<Counter<M>>,)| {
            assert!(!r.owned());
            let c = ctx.data().table.get(&r)?;
            let (id, value) = (c.id, c.value);
            ctx.data()
                .trace
                .lock()
                .unwrap()
                .events
                .push((M::INDEX, "read", id));
            ctx.gc(None)?;
            Ok((value,))
        },
    )
    .unwrap();
    p.func_wrap(
        "[static]counter.relay",
        |mut ctx: StoreContextMut<'_, State>, (r, tag): (Resource<Counter<M>>, u8)| {
            assert!(r.owned());
            assert_eq!(tag, 7);
            let id = ctx.data().table.get(&r)?.id;
            ctx.data()
                .trace
                .lock()
                .unwrap()
                .events
                .push((M::INDEX, "relay", id));
            ctx.gc(None)?;
            Ok((r,))
        },
    )
    .unwrap();
}
#[test]
fn contextual_and_type_only_resource_providers_preserve_identity_while_pending() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let mut imports = vec![];
    for (path, ns) in [
        ("left", "left"),
        ("right", "right"),
        ("test:mixed-resource-contexts/counters@1.0.0", "canonical"),
    ] {
        for (member, name) in [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[static]counter.relay", "relay"),
        ] {
            imports.push((format!("{path}#{member}"), Symbol::namespaced(ns, name)));
        }
    }
    imports.extend(
        [
            (
                "test:mixed-resource-contexts/view@1.0.0#inspect",
                "view",
                "inspect",
            ),
            (
                "test:mixed-resource-contexts/factory@1.0.0#make",
                "factory",
                "make",
            ),
            (
                "test:mixed-resource-contexts/factory@1.0.0#read",
                "factory",
                "read",
            ),
        ]
        .into_iter()
        .map(|(p, ns, n)| (p.into(), Symbol::namespaced(ns, n))),
    );
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            imports,
            exports: ["hold", "check"]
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
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-contexts-observed"
            } else {
                "mixed-resource-contexts-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(
            imports,
            [
                "left",
                "right",
                "test:mixed-resource-contexts/counters@1.0.0",
                "test:mixed-resource-contexts/factory@1.0.0",
                "test:mixed-resource-contexts/types@1.0.0",
                "test:mixed-resource-contexts/view@1.0.0",
                "wait"
            ]
        );
        let mut exports = component
            .component_type()
            .exports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        exports.sort();
        assert_eq!(
            exports,
            if observe {
                vec![
                    "async-ownership-stats",
                    "async-retirement-stats",
                    "canonical-stats",
                    "check",
                    "hold",
                ]
            } else {
                vec!["check", "hold"]
            }
        );
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::<State>::new(engine());
        provider::<Left>(&mut linker, "left");
        provider::<Right>(&mut linker, "right");
        provider::<Primary>(&mut linker, "test:mixed-resource-contexts/counters@1.0.0");
        linker
            .instance("test:mixed-resource-contexts/view@1.0.0")
            .unwrap()
            .func_wrap(
                "inspect",
                |mut ctx: StoreContextMut<'_, State>, (r,): (Resource<Counter<Primary>>,)| {
                    assert!(!r.owned());
                    let c = ctx.data().table.get(&r)?;
                    let (id, value) = (c.id, c.value);
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .events
                        .push((2, "view", id));
                    ctx.gc(None)?;
                    Ok((value,))
                },
            )
            .unwrap();
        resource::<Marker>(
            &mut linker,
            "test:mixed-resource-contexts/types@1.0.0",
            "marker",
        );
        let mut factory = linker
            .instance("test:mixed-resource-contexts/factory@1.0.0")
            .unwrap();
        factory
            .func_wrap(
                "make",
                |mut ctx: StoreContextMut<'_, State>, (v,): (u64,)| {
                    Ok((make::<Marker>(&mut ctx, v)?,))
                },
            )
            .unwrap();
        factory
            .func_wrap(
                "read",
                |mut ctx: StoreContextMut<'_, State>, (r,): (Resource<Counter<Marker>>,)| {
                    assert!(!r.owned());
                    let c = ctx.data().table.get(&r)?;
                    let (id, value) = (c.id, c.value);
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .events
                        .push((3, "read", id));
                    ctx.gc(None)?;
                    Ok((value,))
                },
            )
            .unwrap();
        linker
            .root()
            .func_wrap_concurrent("wait", |accessor, (value,): (u64,)| {
                Box::pin(async move {
                    let trace = accessor.with(|mut a| a.as_context_mut().data().trace.clone());
                    {
                        let mut s = trace.lock().unwrap();
                        assert_eq!(s.live.get(&1), Some(&(2, value)));
                        assert!(!s.wait_started);
                        s.wait_started = true;
                    }
                    let _op = Operation(trace.clone());
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = trace.lock().unwrap();
                        if first {
                            first = false;
                            s.wait_polled = true;
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else if s.released {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    Ok((value,))
                })
            })
            .unwrap();
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                next: 1,
            },
        );
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let hold = instance
            .get_typed_func::<(u64,), (u64,)>(&mut store, "hold")
            .unwrap();
        let check = instance
            .get_typed_func::<(u64,), ((u64, u64, u64, u64),)>(&mut store, "check")
            .unwrap();
        drive(store.run_concurrent(async |accessor| {
            let mut pending = pin!(hold.call_concurrent(accessor, (u64::MAX,)));
            std::future::poll_fn(|cx| {
                assert!(pending.as_mut().poll(cx).is_pending());
                let mut s = trace.lock().unwrap();
                if s.wait_polled {
                    Poll::Ready(())
                } else {
                    s.wakers.push(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await;
            for (i, v) in [(1u32, 9007199254740993u64), (2, (1u64 << 63) + 7)] {
                assert_eq!(
                    check.call_concurrent(accessor, (v,)).await.unwrap().0,
                    (v, v + 1, v + 2, v + 3)
                );
                let s = trace.lock().unwrap();
                let start = 2 + 4 * (i - 1);
                assert_eq!(
                    &s.canonical[(4 * (i - 1)) as usize..],
                    &[start + 3, start + 2, start + 1, start]
                );
                assert_eq!(s.canonical, s.drops);
                assert_eq!(s.live.len(), 1);
                assert_eq!(s.live.get(&1), Some(&(2, u64::MAX)));
                assert_eq!(s.io_drops, 0);
                let expected = [
                    (0, "open", start),
                    (1, "open", start + 1),
                    (2, "open", start + 2),
                    (3, "open", start + 3),
                    (0, "relay", start),
                    (1, "relay", start + 1),
                    (0, "read", start),
                    (1, "read", start + 1),
                    (2, "view", start + 2),
                    (3, "read", start + 3),
                ];
                assert_eq!(&s.events[(1 + 10 * (i - 1)) as usize..], &expected);
            }
            accessor.with(|mut a| a.as_context_mut().gc(None)).unwrap();
            {
                let mut s = trace.lock().unwrap();
                s.released = true;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
            }
            assert_eq!(pending.await.unwrap().0, u64::MAX);
        }))
        .unwrap();
        store.gc(None).unwrap();
        assert!(store.data().table.is_empty());
        {
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.io_drops, 1);
            assert_eq!(s.canonical, s.drops);
            assert_eq!(s.drops.len(), 9);
            assert_eq!(s.drops.last(), Some(&1));
        }
        if observe {
            for n in ["canonical-stats", "async-ownership-stats"] {
                let f = instance
                    .get_typed_func::<(), (u64,)>(&mut store, n)
                    .unwrap();
                let value = drive(f.call_async(&mut store, ())).unwrap().0;
                if n == "canonical-stats" {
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
            "mixed-resource-contexts observed={observe} named-contexts=2 canonical-dependency=true type-only-provider=true exact-imports=7 wrong-context-effects=0 moved-alias-effects=0 resources=9 sibling-retained-until-release=true io-drops=1"
        );
    }
}
#[test]
fn type_only_resources_install_runtime_lifetimes_without_sync_callable_imports() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:type-only-async@1.0.0;
interface types { resource item; }
world api { import types; import wait:async func(value:u64)->u64;
 export run:async func(value:u64)->tuple<u32,u64>; }"#,
    )
    .unwrap();
    std::fs::write(&source, r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def seed (suss.resource/call-with-scope (fn [] 17)))
(defn run [value] (future (list seed (await (host/wait value)))))"#).unwrap();
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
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
                "mixed-resource-type-only-observed"
            } else {
                "mixed-resource-type-only-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["test:type-only-async/types@1.0.0", "wait"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::<State>::new(engine());
        resource::<Marker>(&mut linker, "test:type-only-async/types@1.0.0", "item");
        linker
            .root()
            .func_wrap_concurrent("wait", |accessor, (value,): (u64,)| {
                Box::pin(async move {
                    let trace = accessor.with(|mut a| a.as_context_mut().data().trace.clone());
                    {
                        let mut s = trace.lock().unwrap();
                        assert!(!s.wait_started);
                        s.wait_started = true;
                    }
                    let _operation = Operation(trace.clone());
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        if first {
                            first = false;
                            trace.lock().unwrap().wait_polled = true;
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    accessor.with(|mut a| a.as_context_mut().gc(None)).unwrap();
                    Ok((value,))
                })
            })
            .unwrap();
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                next: 1,
            },
        );
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(u64,), ((u32, u64),)>(&mut store, "run")
            .unwrap();
        let result = drive(
            store.run_concurrent(async |accessor| run.call_concurrent(accessor, (u64::MAX,)).await),
        )
        .unwrap()
        .unwrap()
        .0;
        assert_eq!(result, (17, u64::MAX));
        store.gc(None).unwrap();
        {
            let s = trace.lock().unwrap();
            assert!(s.wait_started && s.wait_polled);
            assert_eq!(s.io_drops, 1);
            assert!(s.live.is_empty() && s.canonical.is_empty() && s.drops.is_empty());
        }
        assert!(store.data().table.is_empty());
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
            "mixed-resource-type-only observed={observe} selected-sync-imports=0 resource-types=1 runtime-scope-initializer=true exact-u64=true actual-pending-io=true io-drops=1"
        );
    }
}
