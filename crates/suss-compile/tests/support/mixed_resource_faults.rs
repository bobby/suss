//! Failed Stores retire native backing without replaying source/canonical work.
//! Real VM faults execute a separate core module's unreachable instruction.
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
    component::{Component, Linker, Resource, ResourceTable, ResourceType, Val},
};
const WIT: &str = r#"package test:mixed-resource-faults;
interface storage { resource counter { constructor(value:u64); read:func()->u64; } }
world api {
 import storage:storage;
 import work:async func(ticket:u32)->u32;
 import cleanup:async func(ticket:u32)->u32;
 import probe:func(ticket:u32,phase:u32);
 export run:async func(ticket:u32,cleanup:bool)->u64;
 export run-alt:async func(ticket:u32,cleanup:bool)->u64;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn invoke [ticket cleanup]
 (future
  (let [owner (host/open (+ 9007199254740993 ticket))]
   (try
    (do (await (host/work ticket)) (host/read owner))
    (catch :default error (sync/probe ticket 1) 0)
    (finally
     (sync/probe ticket 2)
     (if cleanup (await (host/cleanup ticket)) nil)
     (suss.resource/close! owner)
     (sync/probe ticket 3))))))
(defn run [ticket cleanup] (invoke ticket cleanup))
(defn run-alt [ticket cleanup] (invoke ticket cleanup))"#;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Work,
    Cleanup,
    ReadNative,
    ReadVm,
    DropNative,
    DropVm,
}
impl Fault {
    fn vm(self) -> bool {
        matches!(self, Self::ReadVm | Self::DropVm)
    }
    fn destructor(self) -> bool {
        matches!(self, Self::DropNative | Self::DropVm)
    }
}
#[derive(Default)]
struct Trace {
    live: BTreeMap<u32, u64>,
    starts: Vec<(&'static str, u32)>,
    polled: BTreeSet<(&'static str, u32)>,
    released: BTreeSet<(&'static str, u32)>,
    returned: Vec<(&'static str, u32)>,
    io_drops: Vec<(&'static str, u32)>,
    canonical: Vec<u32>,
    backing: Vec<u32>,
    probes: Vec<(u32, u32)>,
    faults: Vec<Fault>,
    reads: Vec<u32>,
    wakers: Vec<Waker>,
}
impl Trace {
    fn wake(&mut self) {
        for w in self.wakers.drain(..) {
            w.wake();
        }
    }
}
struct Counter {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        let mut s = self.trace.lock().unwrap();
        assert_eq!(s.live.remove(&self.id), Some(self.value));
        s.backing.push(self.id);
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
    fault: Fault,
    next: u32,
    trap: Option<wasmtime::TypedFunc<(), ()>>,
}
fn fail(ctx: &mut StoreContextMut<'_, State>) -> wasmtime::Result<()> {
    let fault = ctx.data().fault;
    {
        let mut s = ctx.data().trace.lock().unwrap();
        assert!(s.faults.is_empty());
        s.faults.push(fault);
    }
    if fault.vm() {
        let func = ctx.data().trap.clone().unwrap();
        // This Store requires the async core API even for an immediate trap.
        // The bounded driver executes the actual core body; no Trap is fabricated.
        drive(func.call_async(ctx, ()))
    } else {
        Err(wasmtime::Error::msg(format!("resource fault {fault:?}")))
    }
}
fn trap_bytes() -> Vec<u8> {
    use wasm_encoder::*;
    let mut m = Module::new();
    let mut t = TypeSection::new();
    t.ty().function([], []);
    m.section(&t);
    let mut f = FunctionSection::new();
    f.function(0);
    m.section(&f);
    let mut e = ExportSection::new();
    e.export("fault", ExportKind::Func, 0);
    m.section(&e);
    let mut body = Function::new([]);
    body.instruction(&Instruction::Unreachable);
    body.instruction(&Instruction::End);
    let mut c = CodeSection::new();
    c.function(&body);
    m.section(&c);
    m.finish()
}
fn linker() -> Linker<State> {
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
                let id = counter.id;
                ctx.data().trace.lock().unwrap().canonical.push(id);
                drop(counter);
                if id == 1 && ctx.data().fault.destructor() {
                    fail(&mut ctx)?;
                }
                Ok(())
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                let id = ctx.data().next;
                ctx.data_mut().next += 1;
                let trace = ctx.data().trace.clone();
                assert!(trace.lock().unwrap().live.insert(id, value).is_none());
                let owner = ctx.data_mut().table.push(Counter { id, value, trace })?;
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
                let c = ctx.data().table.get(&owner)?;
                let (id, value) = (c.id, c.value);
                ctx.data().trace.lock().unwrap().reads.push(id);
                if id == 1 && matches!(ctx.data().fault, Fault::ReadNative | Fault::ReadVm) {
                    fail(&mut ctx)?;
                }
                ctx.gc(None)?;
                Ok((value,))
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "probe",
            |ctx: StoreContextMut<'_, State>, (ticket, phase): (u32, u32)| {
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .probes
                    .push((ticket, phase));
                Ok(())
            },
        )
        .unwrap();
    for phase in ["work", "cleanup"] {
        linker
            .root()
            .func_new_concurrent(phase, move |accessor, _, params, results| {
                let [Val::U32(ticket)] = params else {
                    panic!("ticket");
                };
                let ticket = *ticket;
                let (trace, fault) = accessor.with(|mut a| {
                    let ctx = a.as_context_mut();
                    (ctx.data().trace.clone(), ctx.data().fault)
                });
                {
                    let mut s = trace.lock().unwrap();
                    assert!(s.live.contains_key(&ticket));
                    s.starts.push((phase, ticket));
                    s.wake();
                }
                let op = Operation(phase, ticket, trace.clone());
                Box::pin(async move {
                    let _op = op;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = trace.lock().unwrap();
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
                    if ticket == 1
                        && ((phase == "work" && fault == Fault::Work)
                            || (phase == "cleanup" && fault == Fault::Cleanup))
                    {
                        trace.lock().unwrap().faults.push(fault);
                        return Err(wasmtime::Error::msg(format!("resource fault {fault:?}")));
                    }
                    results[0] = Val::U32(ticket);
                    trace.lock().unwrap().returned.push((phase, ticket));
                    Ok(())
                })
            })
            .unwrap();
    }
    linker
}
#[test]
fn operation_and_cleanup_faults_consume_store_without_destructor_replay() {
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
            exports: ["run", "run-alt"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("app", n)))
                .collect(),
            imports: [
                ("storage#[constructor]counter", "host", "open"),
                ("storage#[method]counter.read", "host", "read"),
                ("probe", "sync", "probe"),
            ]
            .into_iter()
            .map(|(p, ns, n)| (p.into(), Symbol::namespaced(ns, n)))
            .collect(),
            async_imports: ["work", "cleanup"]
                .into_iter()
                .map(|n| AsyncImportMapping {
                    wit_name: n.into(),
                    source: Symbol::namespaced("host", n),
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
    let trap = trap_bytes();
    artifact("mixed-resource-fault-core-unreachable", &trap);
    let trap_module = wasmtime::Module::new(engine(), &trap).unwrap();
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-faults-observed"
            } else {
                "mixed-resource-faults-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        for (i, fault) in [
            Fault::Work,
            Fault::Cleanup,
            Fault::ReadNative,
            Fault::ReadVm,
            Fault::DropNative,
            Fault::DropVm,
        ]
        .into_iter()
        .enumerate()
        {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    fault,
                    next: 1,
                    trap: None,
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let core = wasmtime::Instance::new(&mut store, &trap_module, &[]).unwrap();
            store.data_mut().trap =
                Some(core.get_typed_func::<(), ()>(&mut store, "fault").unwrap());
            let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
            let run = instance
                .get_typed_func::<(u32, bool), (u64,)>(&mut store, "run")
                .unwrap();
            let alt = instance
                .get_typed_func::<(u32, bool), (u64,)>(&mut store, "run-alt")
                .unwrap();
            let error = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (1, fault == Fault::Cleanup)));
                let mut b =
                    pin!(if i % 2 == 0 { run } else { alt }.call_concurrent(accessor, (2, false)));
                std::future::poll_fn(|cx| {
                    assert!(a.as_mut().poll(cx).is_pending());
                    assert!(b.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&("work", 1)) && s.polled.contains(&("work", 2)) {
                        assert_eq!(s.live.len(), 2);
                        s.released.insert(("work", 1));
                        s.wake();
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                if fault == Fault::Cleanup {
                    std::future::poll_fn(|cx| {
                        assert!(a.as_mut().poll(cx).is_pending());
                        assert!(b.as_mut().poll(cx).is_pending());
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&("cleanup", 1)) {
                            assert_eq!(s.live.len(), 2);
                            s.released.insert(("cleanup", 1));
                            s.wake();
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                }
                let _ = a.as_mut().await?;
                panic!("engine failure must not become a source result");
                #[allow(unreachable_code)]
                Ok::<(), wasmtime::Error>(())
            }))
            .unwrap_err();
            // Retire the entire failed Store before independent Rust trace inspection.
            // No canonical observer, source diagnostic, retry or second destructor call.
            drop(store);
            if fault.vm() {
                assert_eq!(
                    error.downcast_ref::<wasmtime::Trap>(),
                    Some(&wasmtime::Trap::UnreachableCodeReached),
                    "{error:#}"
                );
            } else {
                assert!(
                    format!("{error:#}").contains(&format!("resource fault {fault:?}")),
                    "{error:#}"
                );
            }
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.faults, [fault]);
            let mut backing = s.backing.clone();
            backing.sort();
            assert_eq!(backing, [1, 2]);
            assert_eq!(
                s.canonical,
                if fault.destructor() { vec![1] } else { vec![] }
            );
            assert_eq!(
                s.probes,
                if fault.destructor() || fault == Fault::Cleanup {
                    vec![(1, 2)]
                } else {
                    vec![]
                }
            );
            assert!(!s.returned.contains(&("work", 2)));
            let mut starts = s.starts.clone();
            starts.sort();
            let mut drops = s.io_drops.clone();
            drops.sort();
            assert_eq!(starts, drops);
            assert_eq!(starts.len(), if fault == Fault::Cleanup { 3 } else { 2 });
            assert_eq!(
                s.returned,
                if fault == Fault::Work {
                    vec![]
                } else {
                    vec![("work", 1)]
                }
            );
            assert_eq!(
                s.reads,
                if fault == Fault::Work {
                    vec![]
                } else {
                    vec![1]
                }
            );
            println!(
                "mixed-resource-fault observed={observe} fault={fault:?} distinct={} canonical-destructor-attempts={} backing-drops=2 io-drops={} source-recovery=0 store-consumed-before-trace=true",
                i % 2 != 0,
                s.canonical.len(),
                s.io_drops.len()
            );
        }
    }
}
