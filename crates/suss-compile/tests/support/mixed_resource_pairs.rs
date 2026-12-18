//! Overlapping opaque owners through ordinary I/O and awaited source cleanup.
//! Native backing/destructor traces are independent of source equality/printing.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    collections::{BTreeMap, BTreeSet},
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

const WIT: &str = r#"package test:mixed-resource-pairs;
interface storage {
 resource counter {
  constructor(value:u64);
  read:func()->u64;
  identity:func()->u32;
  echo:static func(value:u64)->u64;
 }
}
world api {
 import storage:storage;
 import work:async func(ticket:u32,identity:u32,value:u64,mode:u32)->result<u64,string>;
 import cleanup:async func(ticket:u32,identity:u32,value:u64)->u64;
 import done:func(ticket:u32,identity:u32);
 export run:async func(ticket:u32,value:u64,mode:u32)->result<tuple<u32,u64,u64>,string>;
 export run-alt:async func(ticket:u32,value:u64,mode:u32)->result<tuple<u32,u64,u64>,string>;
 export snapshot:func()->tuple<u64,u32,list<u32>>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def seed (let [owner (host/open (host/echo 17))]
            (try (host/read owner) (finally (suss.resource/close! owner)))))
(def calls 0) (def completed [])
(defn invoke [ticket value mode]
 (future
  (set! calls (+ calls 1))
  (let [owner (host/open value) identity (host/identity owner)]
   (try
    (let [reply (await (host/work ticket identity (host/read owner) mode))]
     (if (== mode 2) (throw "source pair sentinel")
      (if (suss.result/err? reply) reply
       (suss.result/ok (list (host/identity owner) (host/read owner) (suss.result/value reply))))))
    (catch :default error (suss.result/err (str "source-𝄞-" ticket)))
    (finally
     (if (== mode 3)
      (if (== (await (host/cleanup ticket identity value)) (host/read owner)) nil
       (throw "cleanup payload crossed")) nil)
     (suss.resource/close! owner)
     (sync/done ticket identity)
     (set! completed (conj completed ticket)))))))
(defn run [ticket value mode] (invoke ticket value mode))
(defn run-alt [ticket value mode] (invoke ticket value mode))
(defn snapshot [] (let [closed completed] (set! completed []) (list seed calls closed)))"#;

#[derive(Default)]
struct Trace {
    live: BTreeMap<u32, u64>,
    starts: Vec<(&'static str, u32)>,
    polled: BTreeSet<(&'static str, u32)>,
    released: BTreeSet<(&'static str, u32)>,
    returned: Vec<(&'static str, u32)>,
    io_drops: Vec<(&'static str, u32)>,
    owners: BTreeMap<u32, u32>,
    canonical_drops: Vec<u32>,
    backing_drops: Vec<u32>,
    done: Vec<u32>,
    wakers: Vec<Waker>,
}
impl Trace {
    fn wake(&mut self) {
        for w in self.wakers.drain(..) {
            w.wake();
        }
    }
    fn release(&mut self, phase: &'static str, ticket: u32) {
        assert!(self.released.insert((phase, ticket)));
        self.wake();
    }
}
struct Counter {
    identity: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        let mut s = self.trace.lock().unwrap();
        assert_eq!(s.live.remove(&self.identity), Some(self.value));
        s.backing_drops.push(self.identity);
    }
}
struct Operation(&'static str, u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        let mut s = self.2.lock().unwrap();
        s.io_drops.push((self.0, self.1));
        s.wake();
    }
}
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
    next_identity: u32,
    peak_rep: u32,
    peak_live: usize,
    static_calls: u32,
}

#[test]
fn independent_resource_owners_retire_through_errors_and_awaited_cleanup() {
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
            exports: ["run", "run-alt", "snapshot"]
                .into_iter()
                .map(|name| (name.into(), Symbol::namespaced("app", name)))
                .collect(),
            imports: [
                ("storage#[constructor]counter", "host", "open"),
                ("storage#[method]counter.read", "host", "read"),
                ("storage#[method]counter.identity", "host", "identity"),
                ("storage#[static]counter.echo", "host", "echo"),
                ("done", "sync", "done"),
            ]
            .into_iter()
            .map(|(path, ns, name)| (path.into(), Symbol::namespaced(ns, name)))
            .collect(),
            async_imports: ["work", "cleanup"]
                .into_iter()
                .map(|name| AsyncImportMapping {
                    wit_name: name.into(),
                    source: Symbol::namespaced("host", name),
                })
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_MIXED_RESOURCE_PAIR_SCOPES")
        .map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(
        scopes >= 16,
        "cover both completion orders and cleanup phases"
    );
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-pairs-observed"
            } else {
                "mixed-resource-pairs-original"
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
        assert_eq!(names, ["cleanup", "done", "storage", "work"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::<State>::new(engine());
        let mut provider = linker.instance("storage").unwrap();
        provider
            .resource(
                "counter",
                ResourceType::host::<Counter>(),
                |mut ctx: StoreContextMut<'_, State>, rep| {
                    let counter = ctx
                        .data_mut()
                        .table
                        .delete(Resource::<Counter>::new_own(rep))?;
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .canonical_drops
                        .push(counter.identity);
                    drop(counter);
                    ctx.gc(None)?;
                    Ok(())
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[constructor]counter",
                |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                    let identity = ctx.data().next_identity;
                    ctx.data_mut().next_identity += 1;
                    let trace = ctx.data().trace.clone();
                    let live = {
                        let mut s = trace.lock().unwrap();
                        assert!(s.live.insert(identity, value).is_none());
                        s.live.len()
                    };
                    let owner = ctx.data_mut().table.push(Counter {
                        identity,
                        value,
                        trace,
                    })?;
                    ctx.data_mut().peak_rep = ctx.data().peak_rep.max(owner.rep());
                    ctx.data_mut().peak_live = ctx.data().peak_live.max(live);
                    ctx.gc(None)?;
                    Ok((owner,))
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[method]counter.read",
                |mut ctx: StoreContextMut<'_, State>, (owner,): (Resource<Counter>,)| {
                    assert!(!owner.owned());
                    let value = ctx.data().table.get(&owner)?.value;
                    ctx.gc(None)?;
                    Ok((value,))
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[method]counter.identity",
                |mut ctx: StoreContextMut<'_, State>, (owner,): (Resource<Counter>,)| {
                    assert!(!owner.owned());
                    let identity = ctx.data().table.get(&owner)?.identity;
                    ctx.gc(None)?;
                    Ok((identity,))
                },
            )
            .unwrap();
        provider
            .func_wrap(
                "[static]counter.echo",
                |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                    ctx.data_mut().static_calls += 1;
                    ctx.gc(None)?;
                    Ok((value,))
                },
            )
            .unwrap();
        linker
            .root()
            .func_wrap(
                "done",
                |mut ctx: StoreContextMut<'_, State>, (ticket, identity): (u32, u32)| {
                    {
                        let mut s = ctx.data().trace.lock().unwrap();
                        assert!(!s.live.contains_key(&identity));
                        assert!(
                            s.canonical_drops.contains(&identity)
                                && s.backing_drops.contains(&identity)
                        );
                        s.done.push(ticket);
                    }
                    ctx.gc(None)?;
                    Ok(())
                },
            )
            .unwrap();
        for phase in ["work", "cleanup"] {
            linker
                .root()
                .func_new_concurrent(phase, move |accessor, _, params, results| {
                    use wasmtime::component::Val;
                    let (ticket, identity, value, mode) = match params {
                        [Val::U32(t), Val::U32(i), Val::U64(v), Val::U32(m)] if phase == "work" => {
                            (*t, *i, *v, *m)
                        }
                        [Val::U32(t), Val::U32(i), Val::U64(v)] if phase == "cleanup" => {
                            (*t, *i, *v, 3)
                        }
                        _ => panic!("complete resource pair request"),
                    };
                    let trace =
                        accessor.with(|mut access| access.as_context_mut().data().trace.clone());
                    {
                        let mut s = trace.lock().unwrap();
                        assert_eq!(s.live.get(&identity), Some(&value));
                        assert!(!s.starts.contains(&(phase, ticket)));
                        s.starts.push((phase, ticket));
                        if phase == "work" {
                            assert!(s.owners.insert(ticket, identity).is_none());
                        } else {
                            assert_eq!(s.owners.get(&ticket), Some(&identity));
                        }
                        s.wake();
                    }
                    let operation = Operation(phase, ticket, trace.clone());
                    Box::pin(async move {
                        let _operation = operation;
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            let mut s = trace.lock().unwrap();
                            assert_eq!(s.live.get(&identity), Some(&value));
                            if first {
                                first = false;
                                assert!(s.polled.insert((phase, ticket)));
                                s.wake();
                                s.wakers.push(cx.waker().clone());
                                cx.waker().wake_by_ref();
                                return Poll::Pending;
                            }
                            if s.released.contains(&(phase, ticket)) {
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
                        results[0] = if phase == "cleanup" {
                            Val::U64(value)
                        } else if mode == 1 {
                            Val::Result(Err(Some(Box::new(Val::String(format!(
                                "typed-𝄞-{ticket}-{identity}"
                            ))))))
                        } else {
                            Val::Result(Ok(Some(Box::new(Val::U64(value ^ 0xabc)))))
                        };
                        let mut s = trace.lock().unwrap();
                        s.returned.push((phase, ticket));
                        s.wake();
                        Ok(())
                    })
                })
                .unwrap();
        }
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                next_identity: 1,
                peak_rep: 0,
                peak_live: 0,
                static_calls: 0,
            },
        );
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        // Resource API and synchronous operations must work in user initialization.
        assert_eq!(store.data().next_identity, 2);
        assert_eq!(store.data().static_calls, 1);
        {
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.canonical_drops, [1]);
            assert_eq!(s.backing_drops, [1]);
        }
        type Reply = Result<(u32, u64, u64), String>;
        let run = instance
            .get_typed_func::<(u32, u64, u32), (Reply,)>(&mut store, "run")
            .unwrap();
        let alt = instance
            .get_typed_func::<(u32, u64, u32), (Reply,)>(&mut store, "run-alt")
            .unwrap();
        let snapshot = instance
            .get_typed_func::<(), ((u64, u32, Vec<u32>),)>(&mut store, "snapshot")
            .unwrap();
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
            vec![
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap(),
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats-1")
                    .unwrap(),
            ]
        } else {
            vec![]
        };
        for scope in 0..scopes {
            {
                let mut s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                *s = Trace::default();
            }
            store.set_fuel(100_000_000).unwrap();
            let distinct = scope % 5 != 0;
            let second = if distinct { alt } else { run };
            let values = [
                [u64::MAX - 7, (1u64 << 63) + 17, 9007199254740993, 0, 44][scope as usize % 5],
                [
                    u64::MAX - 99,
                    (1u64 << 63) + 21,
                    9007199254740994,
                    1,
                    99,
                    512,
                    201,
                ][scope as usize % 7],
            ];
            let modes = [scope % 4, (scope / 4) % 4];
            let first = if scope % 3 == 0 { 1u32 } else { 2 };
            let last = 3 - first;
            let expected_count = 2 * (scope + 1);
            drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (1, values[0], modes[0])));
                let mut b = pin!(second.call_concurrent(accessor, (2, values[1], modes[1])));
                std::future::poll_fn(|cx| {
                    assert!(a.as_mut().poll(cx).is_pending());
                    assert!(b.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&("work", 1)) && s.polled.contains(&("work", 2)) {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                assert_eq!(
                    snapshot.call_concurrent(accessor, ()).await.unwrap().0,
                    (17, expected_count, vec![])
                );
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(s.live.len(), 2);
                    assert!(s.done.is_empty() && s.canonical_drops.is_empty());
                }
                if observe {
                    assert_eq!(
                        operations
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (128u64 << 32) | 2
                    );
                    assert_eq!(
                        drivers[0].call_concurrent(accessor, ()).await.unwrap().0,
                        if distinct { 1 } else { 2 }
                    );
                    assert_eq!(
                        drivers[1].call_concurrent(accessor, ()).await.unwrap().0,
                        u32::from(distinct)
                    );
                }
                trace.lock().unwrap().release("work", first);
                if modes[(first - 1) as usize] == 3 {
                    std::future::poll_fn(|cx| {
                        assert!(a.as_mut().poll(cx).is_pending());
                        assert!(b.as_mut().poll(cx).is_pending());
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&("cleanup", first)) {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    {
                        let s = trace.lock().unwrap();
                        assert_eq!(s.live.len(), 2);
                        assert!(s.canonical_drops.is_empty() && s.backing_drops.is_empty());
                    }
                    trace.lock().unwrap().release("cleanup", first);
                }
                let result = if first == 1 {
                    a.as_mut().await
                } else {
                    b.as_mut().await
                }
                .unwrap()
                .0;
                let identity = trace.lock().unwrap().owners[&first];
                assert_eq!(
                    result,
                    expected(
                        modes[(first - 1) as usize],
                        first,
                        identity,
                        values[(first - 1) as usize]
                    )
                );
                assert_eq!(
                    snapshot.call_concurrent(accessor, ()).await.unwrap().0,
                    (17, expected_count, vec![first])
                );
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(s.live.len(), 1);
                    assert_eq!(s.canonical_drops, [identity]);
                    assert_eq!(s.backing_drops, [identity]);
                    assert_eq!(s.done, [first]);
                    assert!(
                        !s.returned.contains(&("work", last))
                            && !s.io_drops.contains(&("work", last))
                    );
                }
                if observe {
                    assert_eq!(
                        operations
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (128u64 << 32) | 1
                    );
                    for (i, driver) in drivers.iter().enumerate() {
                        assert_eq!(
                            driver.call_concurrent(accessor, ()).await.unwrap().0,
                            u32::from(i == if distinct && last == 2 { 1 } else { 0 })
                        );
                    }
                }
                {
                    let mut s = trace.lock().unwrap();
                    s.release("work", last);
                    if modes[(last - 1) as usize] == 3 {
                        s.release("cleanup", last);
                    }
                }
                let result = if last == 1 {
                    a.as_mut().await
                } else {
                    b.as_mut().await
                }
                .unwrap()
                .0;
                let identity = trace.lock().unwrap().owners[&last];
                assert_eq!(
                    result,
                    expected(
                        modes[(last - 1) as usize],
                        last,
                        identity,
                        values[(last - 1) as usize]
                    )
                );
                assert_eq!(
                    snapshot.call_concurrent(accessor, ()).await.unwrap().0,
                    (17, expected_count, vec![last])
                );
            }))
            .unwrap();
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                assert_eq!(s.done, [first, last]);
                let ids = [s.owners[&first], s.owners[&last]];
                assert_eq!(s.canonical_drops, ids);
                assert_eq!(s.backing_drops, ids);
                let mut starts = s.starts.clone();
                let mut returns = s.returned.clone();
                let mut drops = s.io_drops.clone();
                starts.sort();
                returns.sort();
                drops.sort();
                assert_eq!(starts, returns);
                assert_eq!(starts, drops);
                assert_eq!(
                    starts.len(),
                    2 + modes.into_iter().filter(|m| *m == 3).count()
                );
            }
            assert_eq!(store.data().next_identity, 2 + expected_count);
            assert_eq!(store.data().static_calls, 1);
            assert!(
                store.data().peak_rep <= 1,
                "native backing table reuses its two slots"
            );
            assert_eq!(store.data().peak_live, 2);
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
                for driver in &drivers {
                    assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            if scope < 4 || scope % 1000 == 999 {
                println!(
                    "mixed-resource-pair observed={observe} scope={scope} distinct={distinct} first={first} modes={modes:?} native-backing-live=0 canonical-drops=2 source-init=1 native-table-slots<=2"
                );
            }
        }
        println!(
            "mixed-resource-pairs observed={observe} completed-scopes={scopes} resource-drops={} source-init-resources=1 canonical-live={} peak-native-slots<=2",
            2 * scopes,
            if observe { "0" } else { "not-observed" }
        );
    }
}
fn expected(mode: u32, ticket: u32, identity: u32, value: u64) -> Result<(u32, u64, u64), String> {
    match mode {
        1 => Err(format!("typed-𝄞-{ticket}-{identity}")),
        2 => Err(format!("source-𝄞-{ticket}")),
        _ => Ok((identity, value, value ^ 0xabc)),
    }
}
