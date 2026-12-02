//! Local incoming views with nested owning-result cancellation and real ACK.
//! Original Suss fixture, MIT OR Apache-2.0. Prepared only; not execution evidence.
use super::*;
use std::collections::BTreeMap;
use wasmtime::component::{ComponentExportIndex, Instance, Resource, ResourceTable, ResourceType};
const MAIN: &str = "test:local-canonical-owned/storage@1.0.0";
const API: &str = r#"package test:local-canonical-owned@1.0.0;
interface storage {resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;read-owned:async func(donor:own<counter>,ticket:u32)->own<counter>;}}
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;run:async func(ticket:u32,mode:u32)->u32;run-alt:async func(ticket:u32,mode:u32)->u32;}
 retained:func(ticket:u32)->result<u64,string>;expired:func(ticket:u32)->bool;unclaimed-status:func()->u32;
}
world api {import storage;import dropped:func(value:u64);import read-probe:func(value:u64);import native-ready:func()->bool;import ready-owned-witness:func();import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def unclaimed (atom nil)) (def cleanup-mode 0) (def cleanup-entered false)
(defn destroy [state] (suss.resource/close! (:owner state)) (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value :owner (host/open value)} destroy))
(defn read [owner] (let [value (host/read (:owner (suss.resource/state owner)))] (host/read-probe value) value))
(defn retained [ticket] (try [:ok (read (get @held ticket))] (catch :default error [:err "expired"])))
(defn expired [ticket] (try (read (get @held ticket)) false (catch :default error true)))
(defn unclaimed-status []
 (if (== cleanup-mode 3)
  (if (and (host/native-ready) (not (nil? @unclaimed)) (== (suss.internal.async/status @unclaimed) 1))
   (do (read (get @held 1)) (host/ready-owned-witness) 1) 0)
  (if (and (host/native-ready) (or (not (== cleanup-mode 2)) cleanup-entered)) 1 0)))
(defn work [view ticket mode offset]
 (when (== ticket 1) (set! cleanup-mode mode) (set! cleanup-entered false) (reset! unclaimed nil))
 (future
  (swap! held assoc ticket view)
  (let [before (suss.resource/state view) backing (:owner before) value (host/read backing) identity (host/identity backing)
        donor-value (if (== ticket 1) 18446744073709551598N 9223372036854775819N)
        donor (host/open donor-value) donor-id (host/identity donor) request (host/read-owned backing donor ticket)]
   (when (and (== ticket 1) (== mode 3)) (reset! unclaimed request))
   (try
    (when (and (== ticket 1) (== mode 3)) (await (suss.async/completion)))
    (let [returned (await request)]
     (try
      (when-not (and (== (host/read returned) donor-value) (== (host/identity returned) donor-id)) (throw "canonical owning payload changed"))
      (+ offset ticket)
      (finally (suss.resource/close! returned))))
    (finally
     (suss.async/cancel! request)
     (when (and (== ticket 1) (> mode 0)) (set! cleanup-entered true) (await (host/wait 301)))
     (await (suss.resource/await-borrows backing))
     (when-not (and (identical? before (suss.resource/state view)) (== (read view) value) (== (host/identity backing) identity))
      (throw "local canonical owning-result cleanup expired backing/view")))))))
(defn run [owner ticket mode] (work owner ticket mode 100))
(defn run-alt [owner ticket mode] (work owner ticket mode 200))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        exports: [
            ("api#[constructor]counter", "make"),
            ("api#[method]counter.read", "read"),
            ("api#[method]counter.run", "run"),
            ("api#[method]counter.run-alt", "run-alt"),
            ("api#retained", "retained"),
            ("api#expired", "expired"),
            ("api#unclaimed-status", "unclaimed-status"),
        ]
        .into_iter()
        .map(|(p, n)| (p.into(), Symbol::namespaced("app", n)))
        .collect(),
        imports: [
            (format!("{MAIN}#[constructor]counter"), "open"),
            (format!("{MAIN}#[method]counter.read"), "read"),
            (format!("{MAIN}#[method]counter.identity"), "identity"),
            ("dropped".into(), "dropped"),
            ("read-probe".into(), "read-probe"),
            ("native-ready".into(), "native-ready"),
            ("ready-owned-witness".into(), "ready-owned-witness"),
        ]
        .into_iter()
        .map(|(p, n)| (p, Symbol::namespaced("host", n)))
        .collect(),
        async_imports: vec![
            AsyncImportMapping {
                wit_name: format!("{MAIN}#[method]counter.read-owned"),
                source: Symbol::namespaced("host", "read-owned"),
            },
            AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            },
        ],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imported = vec![];
    let mut exported = vec![];
    let mut imported_resources = vec![];
    let mut local_resources = vec![];
    let mut methods = 0;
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
                    for t in interface.types.values() {
                        if matches!(resolve.types[*t].kind, wit_parser::TypeDefKind::Resource) {
                            assert_eq!(
                                resolve.types[*t].owner,
                                wit_parser::TypeOwner::Interface(*id)
                            );
                            if is_import {
                                imported_resources.push(*t)
                            } else {
                                local_resources.push(*t)
                            }
                        }
                    }
                    for (name, f) in &interface.functions {
                        if let wit_parser::FunctionKind::AsyncMethod(owner) = f.kind {
                            assert_eq!(f.params[0].name, "self");
                            assert!(
                                matches!(f.params[0].ty,wit_parser::Type::Id(id) if matches!(resolve.types[id].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(r))if r==owner))
                            );
                            if is_import {
                                assert_eq!(f.params.len(), 3);
                                let wit_parser::Type::Id(donor) = f.params[1].ty else {
                                    panic!("own donor missing")
                                };
                                let wit_parser::Type::Id(result) = f.result.unwrap() else {
                                    panic!("own result missing")
                                };
                                for handle in [donor, result] {
                                    assert!(
                                        matches!(resolve.types[handle].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Own(r))if r==owner)
                                    );
                                }
                            }
                            methods += 1;
                        }
                        if is_import {
                            imported.push(format!("{path}#{name}"))
                        } else {
                            exported.push(format!("{path}#{name}"))
                        }
                    }
                }
                _ => panic!("unexpected world type"),
            }
        }
    }
    assert_eq!(imported_resources.len(), 1);
    assert_eq!(local_resources.len(), 1);
    assert_ne!(imported_resources[0], local_resources[0]);
    assert_eq!(methods, 3);
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    imported.sort();
    mapped.sort();
    assert_eq!(imported, mapped);
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    exported.sort();
    mapped.sort();
    assert_eq!(exported, mapped);
    println!(
        "public-file-aot local-canonical-owned imported-types=1 local-types=1 complete-mappings=true async-methods=3 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
#[derive(Default)]
struct Trace {
    mode: u32,
    requested: bool,
    ready_own_witness: bool,
    ack: bool,
    before_dispose: bool,
    source_reads: Vec<u64>,
    reads: Vec<u32>,
    source_drops: Vec<u64>,
    live: BTreeMap<u32, (u64, usize)>,
    starts: BTreeMap<u32, (u32, u64, usize)>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    io_drops: Vec<u32>,
    canonical_drops: Vec<u32>,
    backing_drops: Vec<u32>,
    wakers: Vec<Waker>,
}
struct Counter {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        let mut s = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let actual = s.live.remove(&self.id).unwrap();
        assert_eq!(actual.0, self.value);
        s.backing_drops.push(self.id);
    }
}
type HostCounter = Box<Counter>;
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
    next: u32,
    peak_rep: u32,
}
fn fresh(
    ctx: &mut StoreContextMut<'_, State>,
    value: u64,
) -> wasmtime::Result<Resource<HostCounter>> {
    let id = ctx.data().next;
    ctx.data_mut().next += 1;
    let trace = ctx.data().trace.clone();
    let owner = Box::new(Counter {
        id,
        value,
        trace: trace.clone(),
    });
    let address = (&*owner as *const Counter) as usize;
    assert!(
        trace
            .lock()
            .unwrap()
            .live
            .insert(id, (value, address))
            .is_none()
    );
    let r = ctx.data_mut().table.push(owner)?;
    ctx.data_mut().peak_rep = ctx.data().peak_rep.max(r.rep());
    Ok(r)
}
struct ReturningIo {
    ticket: u32,
    owner: Option<HostCounter>,
    borrower: u32,
    trace: Arc<Mutex<Trace>>,
    returned: bool,
}
impl Drop for ReturningIo {
    fn drop(&mut self) {
        let mut s = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.returned {
            assert!(
                s.live.contains_key(&self.borrower),
                "receiver died before the owning operation returned"
            );
        }
        s.io_drops.push(self.ticket);
    }
}
fn linker() -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    linker
        .root()
        .func_wrap(
            "dropped",
            |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
                cx.data().trace.lock().unwrap().source_drops.push(value);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    let mut instance = linker.instance(MAIN).unwrap();
    instance
        .resource(
            "counter",
            ResourceType::host::<HostCounter>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                let owner = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<HostCounter>::new_own(rep))?;
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(owner.id);
                drop(owner);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    instance
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| Ok((fresh(&mut ctx, value)?,)),
        )
        .unwrap();
    instance
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "read receiver must be borrowed");
                let owner = ctx.data().table.get(&owner)?;
                ctx.data().trace.lock().unwrap().reads.push(owner.id);
                Ok((owner.value,))
            },
        )
        .unwrap();
    instance
        .func_wrap(
            "[method]counter.identity",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "identity receiver must be borrowed");
                Ok((ctx.data().table.get(&owner)?.id,))
            },
        )
        .unwrap();
    instance.func_wrap_concurrent("[method]counter.read-owned",|accessor,(receiver,donor,ticket):(Resource<HostCounter>,Resource<HostCounter>,u32)|{
        let prepared=accessor.with(|mut a|{
            wasmtime::ensure!(!receiver.owned()&&donor.owned(),"actual method must borrow receiver and own donor");
            let mut ctx=a.as_context_mut();let owner=ctx.data().table.get(&receiver)?;let physical=(owner.id,owner.value,(&**owner as *const Counter)as usize);let donor=ctx.data_mut().table.delete(donor)?;let donated=(donor.id,donor.value,(&*donor as *const Counter)as usize);wasmtime::ensure!(physical.0!=donated.0,"donor aliases borrowed receiver");let trace=ctx.data().trace.clone();{let mut s=trace.lock().unwrap();s.starts.insert(ticket*10,physical);s.starts.insert(ticket*10+1,donated);}ctx.gc(None)?;Ok::<_,wasmtime::Error>((physical,donor,trace))
        });
        Box::pin(async move {
            let(physical,donor,trace)=prepared?;let mut io=ReturningIo{ticket,owner:Some(donor),borrower:physical.0,trace:trace.clone(),returned:false};
            std::future::poll_fn(|cx|{
                let alive=accessor.with(|mut a|{let owner=a.get().table.get(&receiver)?;wasmtime::ensure!((owner.id,owner.value,(&**owner as *const Counter)as usize)==physical,"borrowed receiver changed while donor pending");Ok::<_,wasmtime::Error>(())});if let Err(error)=alive{return Poll::Ready(Err(error));}
                let mut s=trace.lock().unwrap();s.polled.insert(ticket);if s.released.contains(&ticket){Poll::Ready(Ok(()))}else{s.wakers.push(cx.waker().clone());Poll::Pending}
            }).await?;
            let donor=io.owner.take().unwrap();let expected={let s=trace.lock().unwrap();s.starts[&(ticket*10+1)]};wasmtime::ensure!((donor.id,donor.value,(&*donor as *const Counter)as usize)==expected,"owned donor changed across real Pending I/O");
            let returned=accessor.with(|mut a|{let mut ctx=a.as_context_mut();let r=ctx.data_mut().table.push(donor)?;ctx.data_mut().peak_rep=ctx.data().peak_rep.max(r.rep());ctx.gc(None)?;Ok::<_,wasmtime::Error>(r)})?;
            io.returned=true;trace.lock().unwrap().returned.push(ticket);drop(io);Ok((returned,))
        })
    }).unwrap();
    linker
}
fn core_modules(bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut depth, mut modules) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    modules.push(
                        bytes[unchecked_range.start as usize..unchecked_range.end as usize]
                            .to_vec(),
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    modules
}
fn with_source(template: &[u8], source: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    assert_eq!(core_modules(template).len(), 2);
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut replaced) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    result.section(&RawSection { id, data: source });
                    replaced += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(replaced, 1);
    let result = result.finish();
    assert_eq!(core_modules(&result), core_modules(template));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&result) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested.push(
                        &result[unchecked_range.start as usize..unchecked_range.end as usize],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, [source]);
    println!(
        "local-canonical-owned-composition exact-Source=true exact-caller-core-modules=2 original-noncomponent-sections-preserved=true"
    );
    result
}
struct WaitIo {
    trace: Arc<Mutex<Trace>>,
    ticket: u32,
}
impl Drop for WaitIo {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .io_drops
            .push(self.ticket);
    }
}
fn event_linker() -> Linker<State> {
    let mut l = linker();
    l.root()
        .func_wrap(
            "ready-owned-witness",
            |cx: StoreContextMut<'_, State>, (): ()| {
                let mut t = cx.data().trace.lock().unwrap();
                wasmtime::ensure!(
                    t.mode == 3
                        && !t.requested
                        && !t.ack
                        && t.returned == [1]
                        && t.io_drops == [1]
                        && t.live.len() == 4
                        && t.backing_drops.is_empty()
                        && t.canonical_drops.is_empty(),
                    "pre-cancel Source-Ready owning result is not unclaimed with all backings live"
                );
                t.ready_own_witness = true;
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "read-probe",
            |cx: StoreContextMut<'_, State>, (value,): (u64,)| {
                cx.data().trace.lock().unwrap().source_reads.push(value);
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap("native-ready", |cx: StoreContextMut<'_, State>, (): ()| {
            let s = cx.data().trace.lock().unwrap();
            Ok((s.polled.contains(&1)
                && s.polled.contains(&2)
                && (s.mode != 2 || s.polled.contains(&301)),))
        })
        .unwrap();
    l.root()
        .func_wrap_concurrent("wait", |a, (ticket,): (u32,)| {
            let trace = a.with(|mut a| a.get().trace.clone());
            Box::pin(async move {
                let guard = WaitIo {
                    trace: trace.clone(),
                    ticket,
                };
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
                drop(guard);
                Ok((true,))
            })
        })
        .unwrap();
    l.root()
        .func_wrap(
            "cancel-requested",
            |cx: StoreContextMut<'_, State>, (): ()| {
                let mut s = cx.data().trace.lock().unwrap();
                wasmtime::ensure!(
                    !s.requested && !s.ack && s.polled.contains(&1) && s.polled.contains(&2),
                    "actual canonical cancel requires two entered bodies"
                );
                if s.mode == 2 {
                    wasmtime::ensure!(
                        s.polled.contains(&301) && !s.returned.contains(&301),
                        "entered cleanup was not Pending"
                    );
                }
                if s.mode == 3 {
                    wasmtime::ensure!(
                        s.ready_own_witness
                            && s.returned.contains(&1)
                            && s.io_drops.contains(&1)
                            && s.source_drops.is_empty(),
                        "missing actual pre-cancel Source-Ready owning witness"
                    );
                    let (target, sibling) = (s.starts[&10], s.starts[&20]);
                    wasmtime::ensure!(
                        s.live.get(&target.0) == Some(&(target.1, target.2))
                            && s.live.get(&sibling.0) == Some(&(sibling.1, sibling.2)),
                        "canonical cancel destroyed caller-owned backing"
                    );
                }
                s.requested = true;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "before-dispose",
            |cx: StoreContextMut<'_, State>, (target, sibling): (u64, u64)| {
                let mut s = cx.data().trace.lock().unwrap();
                wasmtime::ensure!(
                    s.requested && !s.ack && !s.before_dispose && s.source_drops.is_empty(),
                    "Source caller ownership destroyed before caller drop"
                );
                wasmtime::ensure!(
                    (target, sibling) == (u64::MAX, 9223372036854775819),
                    "caller backing data changed after view expiration"
                );
                let (a, b, donor) = (s.starts[&10], s.starts[&20], s.starts[&11].0);
                wasmtime::ensure!(
                    s.live.get(&a.0) == Some(&(a.1, a.2))
                        && s.live.get(&b.0) == Some(&(b.1, b.2))
                        && !s.live.contains_key(&donor)
                        && s.live.len() == 3,
                    "owning payload failed to drain before scope expiration/caller disposal"
                );
                wasmtime::ensure!(
                    s.backing_drops == [donor]
                        && s.io_drops.contains(&1)
                        && !s.io_drops.contains(&2)
                        && !s.returned.contains(&2),
                    "target payload/loan did not retire independently of Pending sibling"
                );
                wasmtime::ensure!(
                    s.canonical_drops == if s.mode >= 2 { vec![donor] } else { vec![] },
                    "physical cancellation was confused with canonical owning-result disposal"
                );
                if s.mode > 0 {
                    wasmtime::ensure!(
                        s.returned.contains(&301) && s.io_drops.contains(&301),
                        "awaited cleanup was not drained before caller disposal"
                    );
                }
                s.before_dispose = true;
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap("ack", |cx: StoreContextMut<'_, State>, (): ()| {
            let mut s = cx.data().trace.lock().unwrap();
            let (a, b, donor) = (s.starts[&10].0, s.starts[&20].0, s.starts[&11].0);
            wasmtime::ensure!(
                s.requested && s.before_dispose && !s.ack && s.source_drops == [u64::MAX],
                "real ACK preceded target Source destruction"
            );
            wasmtime::ensure!(
                !s.live.contains_key(&a)
                    && s.live.contains_key(&b)
                    && s.live.len() == 2
                    && s.backing_drops == [donor, a],
                "ACK retained target or destroyed sibling backing"
            );
            wasmtime::ensure!(
                !s.io_drops.contains(&2) && !s.returned.contains(&2),
                "ACK retired sibling I/O"
            );
            s.ack = true;
            Ok(())
        })
        .unwrap();
    l
}
fn member(instance: Instance, store: &mut Store<State>, name: &str) -> ComponentExportIndex {
    let source = instance
        .get_export_index(&mut *store, None, "source-view")
        .unwrap();
    instance
        .get_export_index(&mut *store, Some(&source), name)
        .unwrap()
}
fn driver_names(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for p in wasmparser::Parser::new(0).parse_all(bytes) {
        match p.unwrap() {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(e) if depth == 0 => {
                for e in e {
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
fn canonical_cancel_drains_ready_owned_payload_before_local_scope_expiration_and_ack() {
    let template =
        include_bytes!("../fixtures/canonical_local_owned_event6_export_pair.wasm").as_slice();
    artifact("local-canonical-owned-template", template);
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("local-canonical-owned-source-observed-{observe}"),
            &source,
        );
        let bytes = with_source(template, &source);
        artifact(
            &format!("local-canonical-owned-caller-observed-{observe}"),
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
        macro_rules! healthy{($v:expr)=>{match $v{Ok(v)=>v,Err(error)=>{drop(store);let t=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);eprintln!("failed-local-canonical-owned-Store-consumed mode={} requested={} ack={} starts={:?} returned={:?} Source={:?} backing={:?} canonical={:?} IO={:?} live={:?}",t.mode,t.requested,t.ack,t.starts,t.returned,t.source_drops,t.backing_drops,t.canonical_drops,t.io_drops,t.live);panic!("local canonical owning-result failure after Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(
            event_linker().instantiate_async(&mut store, &component)
        ));
        let source_index = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let api = instance
            .get_export_index(&mut store, Some(&source_index), "api")
            .unwrap();
        let ctor = instance
            .get_export_index(&mut store, Some(&api), "[constructor]counter")
            .unwrap();
        let make = healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, ctor));
        let retained_index = instance
            .get_export_index(&mut store, Some(&api), "retained")
            .unwrap();
        let retained = healthy!(
            instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, retained_index)
        );
        let mut stats = vec![];
        let mut drivers = vec![];
        if observe {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
                "resource-stats",
            ] {
                let i = member(instance, &mut store, name);
                stats.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, i)
                ));
            }
            for name in driver_names(&source) {
                let i = member(instance, &mut store, &name);
                drivers.push(healthy!(
                    instance.get_typed_func::<(), (u32,)>(&mut store, i)
                ));
            }
        }
        let mut completed = 0;
        for distinct in [false, true] {
            for mode in 0..4 {
                {
                    let mut t = trace.lock().unwrap();
                    assert!(t.live.is_empty());
                    *t = Trace {
                        mode,
                        ..Default::default()
                    };
                }
                store.set_fuel(100_000_000).unwrap();
                let a = healthy!(drive(make.call_async(&mut store, (u64::MAX,)))).0;
                let b = healthy!(drive(make.call_async(&mut store, (9223372036854775819,)))).0;
                let run = healthy!(
                    instance.get_typed_func::<(ResourceAny, ResourceAny, u32), (u32,)>(
                        &mut store,
                        if distinct {
                            "cancel-different"
                        } else {
                            "cancel-same"
                        }
                    )
                );
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (a, b, mode)));
                    for phase in 0..2 {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(20);
                        std::future::poll_fn(|cx| {
                            if std::time::Instant::now() >= deadline {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "canonical owned-result progress deadline",
                                )));
                            }
                            match call.as_mut().poll(cx) {
                                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                                Poll::Ready(Ok(_)) => {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "caller returned before sibling release",
                                    )));
                                }
                                Poll::Pending => (),
                            }
                            let mut t = trace.lock().unwrap();
                            if t.polled.contains(&1)
                                && t.polled.contains(&2)
                                && (mode == 2 || mode == 3)
                            {
                                t.released.insert(1);
                            }
                            let ready = if phase == 0 {
                                t.requested && (mode == 0 || t.polled.contains(&301))
                            } else {
                                t.ack
                            };
                            if ready {
                                if phase == 0 && mode > 0 {
                                    if t.ack || t.returned.contains(&301) {
                                        return Poll::Ready(Err(wasmtime::Error::msg(
                                            "awaited cleanup did not remain Pending",
                                        )));
                                    }
                                }
                                Poll::Ready(Ok(()))
                            } else {
                                for w in t.wakers.drain(..) {
                                    w.wake();
                                }
                                t.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await?;
                        accessor.with(|mut a| a.as_context_mut().gc(None))?;
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (2,)).await?.0
                                == Ok(9223372036854775819),
                            "canonical owning-result cancellation expired sibling view"
                        );
                        if phase == 0 && mode > 0 {
                            wasmtime::ensure!(
                                retained.call_concurrent(accessor, (1,)).await?.0 == Ok(u64::MAX),
                                "local target expired during owning-result cleanup"
                            );
                            let mut t = trace.lock().unwrap();
                            t.released.insert(301);
                            for w in t.wakers.drain(..) {
                                w.wake();
                            }
                        }
                    }
                    let before = trace.lock().unwrap().source_reads.len();
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (1,)).await?.0 == Err("expired".into()),
                        "target local view survived ACK"
                    );
                    wasmtime::ensure!(
                        trace.lock().unwrap().source_reads.len() == before,
                        "expired target entered Native read-probe"
                    );
                    if observe {
                        wasmtime::ensure!(
                            stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1,
                            "only sibling canonical loan may survive ACK"
                        );
                        wasmtime::ensure!(
                            stats[2].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1,
                            "only sibling Pending owning-result row may survive ACK"
                        );
                        let pool = stats[3].call_concurrent(accessor, ()).await?.0;
                        wasmtime::ensure!(
                            pool >> 32 == 1 && pool & 0xffff_ffff <= 2,
                            "local backing pool did not preserve only sibling"
                        );
                        for (i, f) in drivers.iter().enumerate() {
                            wasmtime::ensure!(
                                f.call_concurrent(accessor, ()).await?.0
                                    == u32::from(i == usize::from(distinct)),
                                "wrong driver stayed live after ACK"
                            );
                        }
                    }
                    {
                        let mut t = trace.lock().unwrap();
                        t.released.insert(2);
                        for w in t.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let answer = call.await?.0;
                    wasmtime::ensure!(
                        answer == if distinct { 202 } else { 102 },
                        "exact sibling result changed after owning-result cancellation"
                    );
                    Ok::<_, wasmtime::Error>(())
                }))
                .and_then(|r| r);
                healthy!(result);
                healthy!(store.gc(None));
                {
                    let t = trace.lock().unwrap();
                    assert!(t.ack && t.before_dispose && t.requested);
                    assert_eq!(t.source_drops, [u64::MAX, 9223372036854775819]);
                    let (a, b, da, db) =
                        (t.starts[&10], t.starts[&20], t.starts[&11], t.starts[&21]);
                    assert_eq!(
                        (a.1, b.1, da.1, db.1),
                        (
                            u64::MAX,
                            9223372036854775819,
                            18446744073709551598,
                            9223372036854775819
                        )
                    );
                    assert_eq!(
                        [a.0, b.0, da.0, db.0]
                            .into_iter()
                            .collect::<BTreeSet<_>>()
                            .len(),
                        4
                    );
                    assert_eq!(
                        [a.2, b.2, da.2, db.2]
                            .into_iter()
                            .collect::<BTreeSet<_>>()
                            .len(),
                        4
                    );
                    assert_eq!(t.backing_drops, [da.0, a.0, db.0, b.0]);
                    assert_eq!(
                        t.canonical_drops,
                        if mode >= 2 {
                            vec![da.0, a.0, db.0, b.0]
                        } else {
                            vec![a.0, db.0, b.0]
                        }
                    );
                    assert_eq!(
                        t.io_drops,
                        if mode == 0 {
                            vec![1, 2]
                        } else {
                            vec![1, 301, 2]
                        }
                    );
                    assert!(t.live.is_empty());
                }
                assert!(store.data().table.is_empty());
                assert!(store.data().peak_rep <= 3);
                if observe {
                    for (i, f) in stats.iter().enumerate() {
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        if i == 3 {
                            assert_eq!(n >> 32, 0);
                            assert!(n & 0xffff_ffff <= 2);
                        } else {
                            assert_eq!(n & 0xffff_ffff, 0);
                            if i == 0 {
                                assert_eq!(n, 0);
                            } else {
                                assert!(n >> 32 <= if i == 1 { 128 } else { 2 });
                            }
                        }
                    }
                    for f in &drivers {
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                completed += 1;
                println!(
                    "local-canonical-owned-case observed={observe} distinct={distinct} mode={mode} real-event6=true Source-state-identity=true borrowed-backing-physical-identity=true owning-payload-drained-before-caller-dispose=true Source-destructors=2 imported-physical-drops=4 imported-canonical-drops={} Ready-unclaimed-owning={} pending-GC=2 return-GC=1 live=0",
                    if mode >= 2 { 4 } else { 3 },
                    mode == 3
                );
            }
        }
        println!(
            "local-canonical-owned observed={observe} cases={completed} modes=4 Ready-unclaimed-owning-cases=2 real-canonical-event6=true awaited-cleanup-before-ACK=true caller-Source-destruction-before-ACK=true sibling-Pending-at-ACK=true Source-destructors=16 imported-physical-drops=32 imported-canonical-drops=28 native-IO=22 live=0"
        );
    }
}
