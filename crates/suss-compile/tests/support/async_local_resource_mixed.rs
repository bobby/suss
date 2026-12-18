//! Repeated local interface aliases with genuine imported backing owners.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
use std::collections::BTreeMap;
use wasmtime::component::{Resource, ResourceTable, ResourceType};
const API: &str = r#"package test:local-mixed@1.0.0;
interface storage {resource entry {constructor(value:u64);read:func()->u64;relay:static func(value:own<entry>)->own<entry>;}}
interface counters {resource counter {constructor(value:u64);read:func()->u64;inspect:async func(ticket:u32)->u64;} retained:func(ticket:u32)->result<u64,string>;}
world api {import storage;import dropped:func(value:u64);import wait:async func(ticket:u32)->bool;export left:counters;export right:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {}))
(defn rejected [f] (try (f) false (catch :default error true)))
(defn destroy [state] (suss.resource/close! (:owner state)) (host/dropped (:value state)))
(defn make [value] (suss.resource/create "left#counter" {:value value :owner (host/open value)} destroy))
(defn ticket [value] (suss.resource/create "right#counter" {:value value :owner (host/open value)} destroy))
(defn read [owner] (host/read (:owner (suss.resource/state owner))))
(defn retained [ticket] (try (suss.result/ok (read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn inspect [owner ticket]
 (future
  (let [before (suss.resource/state owner) value (read owner)]
   (when-let [previous (get @held ticket)] (when-not (rejected (fn [] (read previous))) (throw "mixed previous view revived")))
   (when-not (and (rejected (fn [] (host/read owner))) (rejected (fn [] (host/relay owner)))
                  (rejected (fn [] (suss.resource/close! owner))) (rejected (fn [] (suss.resource/await-borrows owner))))
    (throw "mixed nominal or borrow authority leaked"))
   (swap! held assoc ticket owner)
   (try (await (host/wait ticket)) value
    (finally (when-not (and (identical? before (suss.resource/state owner)) (== (read owner) value))
               (throw "mixed Source state or imported backing changed")))))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [
            ("test:local-mixed/storage@1.0.0#[constructor]entry", "open"),
            ("test:local-mixed/storage@1.0.0#[method]entry.read", "read"),
            (
                "test:local-mixed/storage@1.0.0#[static]entry.relay",
                "relay",
            ),
            ("dropped", "dropped"),
        ]
        .into_iter()
        .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        exports: [
            ("left#[constructor]counter", "make"),
            ("left#[method]counter.read", "read"),
            ("left#[method]counter.inspect", "inspect"),
            ("left#retained", "retained"),
            ("right#[constructor]counter", "ticket"),
            ("right#[method]counter.read", "read"),
            ("right#[method]counter.inspect", "inspect"),
            ("right#retained", "retained"),
        ]
        .into_iter()
        .map(|(p, n)| (p.into(), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imported = vec![];
    let mut exported = vec![];
    let mut local_ids = vec![];
    let mut imported_ids = vec![];
    for (is_import, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        for (key, item) in items {
            let path = resolve.name_world_key(key);
            match item {
                wit_parser::WorldItem::Function(_) => {
                    if is_import {
                        imported.push(path)
                    } else {
                        exported.push(path)
                    }
                }
                wit_parser::WorldItem::Interface { id, .. } => {
                    let interface = &resolve.interfaces[*id];
                    for (name, t) in &interface.types {
                        if matches!(resolve.types[*t].kind, wit_parser::TypeDefKind::Resource) {
                            assert_eq!(
                                resolve.types[*t].owner,
                                wit_parser::TypeOwner::Interface(*id)
                            );
                            if is_import {
                                imported_ids.push(*t)
                            } else {
                                local_ids.push(*t)
                            };
                            println!(
                                "local-mixed selected-resource={path}#{name} local={}",
                                !is_import
                            );
                        }
                    }
                    for (name, f) in &interface.functions {
                        if name.ends_with(".inspect") {
                            assert!(matches!(f.kind, wit_parser::FunctionKind::AsyncMethod(_)));
                            assert_eq!(f.params[0].name, "self");
                        }
                        if is_import {
                            imported.push(format!("{path}#{name}"))
                        } else {
                            exported.push(format!("{path}#{name}"))
                        }
                    }
                }
                _ => panic!("unexpected type-only world member"),
            }
        }
    }
    assert_eq!(local_ids.len(), 2);
    assert_eq!(imported_ids.len(), 1);
    assert_eq!(
        local_ids[0], local_ids[1],
        "un-normalized aliases must share the upstream schema; actual component types must become distinct"
    );
    assert!(!local_ids.contains(&imported_ids[0]));
    let mut mapped_imports = options
        .imports
        .iter()
        .map(|v| v.0.clone())
        .chain(options.async_imports.iter().map(|v| v.wit_name.clone()))
        .collect::<Vec<_>>();
    let mut mapped_exports = options
        .exports
        .iter()
        .map(|v| v.0.clone())
        .collect::<Vec<_>>();
    imported.sort();
    exported.sort();
    mapped_imports.sort();
    mapped_exports.sort();
    assert_eq!(imported, mapped_imports);
    assert_eq!(exported, mapped_exports);
    println!(
        "public-file-aot local-mixed imported-resources=1 distinct-local-resources=2 complete-mappings=true repeated-schema-aliases=true compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(PROGRAM),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
#[derive(Default, Debug)]
struct Physical {
    next: u32,
    live: BTreeMap<u32, (u64, usize)>,
    opened: Vec<u32>,
    dropped: Vec<u32>,
    reads: Vec<(u32, u64, usize)>,
    relays: u32,
}
struct Entry {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Physical>>,
}
impl Drop for Entry {
    fn drop(&mut self) {
        let mut s = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(s.live.remove(&self.id).is_some());
        s.dropped.push(self.id);
    }
}
struct MixedState {
    table: ResourceTable,
    io: Shared,
    physical: Arc<Mutex<Physical>>,
}
fn mixed_linker() -> Linker<MixedState> {
    let mut linker = Linker::<MixedState>::new(engine());
    let mut storage = linker.instance("test:local-mixed/storage@1.0.0").unwrap();
    storage
        .resource(
            "entry",
            ResourceType::host::<Box<Entry>>(),
            |mut cx: StoreContextMut<'_, MixedState>, rep| {
                drop(
                    cx.data_mut()
                        .table
                        .delete(Resource::<Box<Entry>>::new_own(rep))?,
                );
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[constructor]entry",
            |mut cx: StoreContextMut<'_, MixedState>, (value,): (u64,)| {
                let trace = cx.data().physical.clone();
                let id = {
                    let mut s = trace.lock().unwrap();
                    s.next += 1;
                    s.next
                };
                let owner = Box::new(Entry {
                    id,
                    value,
                    trace: trace.clone(),
                });
                let address = (&*owner as *const Entry) as usize;
                {
                    let mut s = trace.lock().unwrap();
                    assert!(s.live.insert(id, (value, address)).is_none());
                    s.opened.push(id);
                }
                Ok((cx.data_mut().table.push(owner)?,))
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[method]entry.read",
            |cx: StoreContextMut<'_, MixedState>, (handle,): (Resource<Box<Entry>>,)| {
                wasmtime::ensure!(!handle.owned(), "read acquired ownership");
                let owner = cx.data().table.get(&handle)?;
                let identity = (owner.id, owner.value, (&**owner as *const Entry) as usize);
                let mut s = cx.data().physical.lock().unwrap();
                wasmtime::ensure!(
                    s.live.get(&owner.id) == Some(&(identity.1, identity.2)),
                    "physical backing identity changed"
                );
                s.reads.push(identity);
                Ok((owner.value,))
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[static]entry.relay",
            |cx: StoreContextMut<'_, MixedState>, (handle,): (Resource<Box<Entry>>,)| {
                cx.data().physical.lock().unwrap().relays += 1;
                Ok((handle,))
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "dropped",
            |mut cx: StoreContextMut<'_, MixedState>, (value,): (u64,)| {
                cx.data().io.lock().unwrap().destructors.push(value);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut a| {
                let mut cx = a.as_context_mut();
                (cx.data().io.clone(), cx.gc(None))
            });
            assert!(trace.lock().unwrap().started.insert(ticket));
            let io = Io {
                ticket,
                trace: trace.clone(),
            };
            Box::pin(async move {
                gc?;
                std::future::poll_fn(|cx| {
                    let mut s = trace.lock().unwrap();
                    s.polled.insert(ticket);
                    if s.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                trace.lock().unwrap().returned.push(ticket);
                drop(io);
                Ok((true,))
            })
        })
        .unwrap();
    linker
}
fn mixed_driver_exports(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(exports) if depth == 0 => {
                for e in exports {
                    let e = e.unwrap();
                    if e.name.name.starts_with("async-retirement-stats") {
                        names.push(e.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert_eq!(names.len(), 2);
    names
}
#[test]
fn distinct_local_async_types_keep_actual_imported_backing_owners_and_nominality() {
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_LOCAL_MIXED_SCOPES").map_or(10000usize, |v| v.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("local-mixed-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let io = Arc::new(Mutex::new(Trace::default()));
        let physical = Arc::new(Mutex::new(Physical::default()));
        let mut store = Store::new(
            engine(),
            MixedState {
                table: ResourceTable::new(),
                io: io.clone(),
                physical: physical.clone(),
            },
        );
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {
            ($r:expr) => {
                match $r {
                    Ok(v) => v,
                    Err(e) => {
                        drop(store);
                        let trace = physical
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        panic!("mixed local entire Store consumed: {e:#};Native-only={trace:?}")
                    }
                }
            };
        }
        let instance = healthy!(drive(
            mixed_linker().instantiate_async(&mut store, &component)
        ));
        let mut makes = vec![];
        let mut reads = vec![];
        let mut calls = vec![];
        for (parent, name) in [("left", "counter"), ("right", "counter")] {
            let interface = instance.get_export_index(&mut store, None, parent).unwrap();
            let i = instance
                .get_export_index(
                    &mut store,
                    Some(&interface),
                    &format!("[constructor]{name}"),
                )
                .unwrap();
            makes.push(healthy!(
                instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, i)
            ));
            let i = instance
                .get_export_index(
                    &mut store,
                    Some(&interface),
                    &format!("[method]{name}.read"),
                )
                .unwrap();
            reads.push(healthy!(
                instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, i)
            ));
            let i = instance
                .get_export_index(
                    &mut store,
                    Some(&interface),
                    &format!("[method]{name}.inspect"),
                )
                .unwrap();
            calls.push(healthy!(
                instance.get_typed_func::<(ResourceAny, u32), (u64,)>(&mut store, i)
            ));
        }
        let api = instance.get_export_index(&mut store, None, "left").unwrap();
        let i = instance
            .get_export_index(&mut store, Some(&api), "retained")
            .unwrap();
        let retained =
            healthy!(instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, i));
        let local_stats = if observe {
            Some(healthy!(
                instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
            ))
        } else {
            None
        };
        for scope in 0..scopes {
            *io.lock().unwrap() = Trace::default();
            {
                let mut s = physical.lock().unwrap();
                assert!(s.live.is_empty());
                s.opened.clear();
                s.dropped.clear();
                s.reads.clear();
            }
            store.set_fuel(100_000_000).unwrap();
            let values = [
                u64::MAX - (scope % 5) as u64,
                (1u64 << 63) + 7 + (scope % 7) as u64,
            ];
            let owners = [
                healthy!(drive(makes[0].call_async(&mut store, (values[0],)))).0,
                healthy!(drive(makes[1].call_async(&mut store, (values[1],)))).0,
            ];
            assert_ne!(owners[0].ty(), owners[1].ty());
            let first = scope % 2;
            let second = 1 - first;
            let ids = physical.lock().unwrap().opened.clone();
            assert_eq!(ids.len(), 2);
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(calls[0].call_concurrent(accessor, (owners[0], 10)));
                let mut b = pin!(calls[1].call_concurrent(accessor, (owners[1], 20)));
                let mut started = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    reads[0].call_concurrent(accessor, (owners[0],)).await?;
                    yield_to_store().await;
                    if io.lock().unwrap().polled.len() == 2 {
                        started = true;
                        break;
                    }
                }
                wasmtime::ensure!(started, "mixed local pair never actually Pending");
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                for i in 0..2 {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, ([10, 20][i],)).await?.0
                            == Ok(values[i]),
                        "active mixed view expired"
                    );
                }
                release(&io, [10, 20][first]);
                let result = if first == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(result == values[first], "mixed result changed");
                let before = physical.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, ([10, 20][first],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "mixed scope did not expire"
                );
                wasmtime::ensure!(
                    physical.lock().unwrap().reads.len() == before,
                    "expired view entered imported Native read"
                );
                owners[first].resource_drop_concurrent(accessor).await?;
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                {
                    let s = physical.lock().unwrap();
                    wasmtime::ensure!(
                        s.dropped == [ids[first]]
                            && s.live.len() == 1
                            && s.live.contains_key(&ids[second]),
                        "wrong imported backing destroyed"
                    );
                }
                std::future::poll_fn(|cx| {
                    if second == 0 {
                        pending(a.as_mut(), cx)?
                    } else {
                        pending(b.as_mut(), cx)?
                    }
                    Poll::Ready(Ok::<_, wasmtime::Error>(()))
                })
                .await?;
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, ([10, 20][second],))
                        .await?
                        .0
                        == Ok(values[second]),
                    "first local retirement expired distinct sibling"
                );
                if observe {
                    let n = local_stats
                        .as_ref()
                        .unwrap()
                        .call_concurrent(accessor, ())
                        .await?
                        .0;
                    wasmtime::ensure!(
                        n >> 32 == 1 && n & 0xffff_ffff <= 2,
                        "local mixed mid backing pool changed"
                    );
                }
                release(&io, [10, 20][second]);
                let result = if second == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(result == values[second], "mixed sibling value changed");
                let before = physical.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, ([10, 20][second],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "mixed sibling scope did not expire"
                );
                wasmtime::ensure!(
                    physical.lock().unwrap().reads.len() == before,
                    "expired mixed sibling entered Native"
                );
                owners[second].resource_drop_concurrent(accessor).await?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|v| v);
            healthy!(result);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = physical.lock().unwrap();
                assert_eq!(s.dropped, [ids[first], ids[second]]);
                assert!(s.live.is_empty());
                assert_eq!(s.relays, 0);
                assert!(
                    s.reads
                        .iter()
                        .all(|(id, value, _)| (*id == ids[0] && *value == values[0])
                            || (*id == ids[1] && *value == values[1]))
                );
            }
            {
                let s = io.lock().unwrap();
                assert_eq!(s.destructors, [values[first], values[second]]);
                assert_eq!(s.returned, [[10, 20][first], [10, 20][second]]);
                assert_eq!(s.io_drops.len(), 2);
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                ] {
                    let f = healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, name));
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                let f =
                    healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats"));
                let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                assert_eq!(n >> 32, 0);
                assert!(n & 0xffff_ffff <= 2);
                for name in mixed_driver_exports(&bytes) {
                    let f = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, &name));
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "local-mixed observed={observe} scope={scope} imported-types=1 distinct-local-types=2 actual-imported-backing-destructors=2 Source-destructors=2 physical-id-address-unchanged=true nominal-guards-before-entry=true expired-before-Native-read=true Pending-sibling-after-real-drop=true live=0 slots<=2"
                );
            }
        }
        println!(
            "local-mixed observed={observe} scopes={scopes} pairs={scopes} imported-backing-destructors={} caller-Source-destructors={} native-IO={} live=0",
            2 * scopes,
            2 * scopes,
            2 * scopes
        );
    }
}
