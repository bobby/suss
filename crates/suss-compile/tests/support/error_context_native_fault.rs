//! Original Suss contexts with Native operation failure and healthy Source controls.
//! MIT OR Apache-2.0. Failed Stores are consumed before all Native-only traces.
use super::source_sdk::{drive, engine};
use super::*;
use std::{
    collections::BTreeSet,
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
use wasmtime::{
    AsContextMut, Store, StoreContextMut,
    component::{Component, Linker},
};
#[path = "async_owned_fault_injection.rs"]
mod injection;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(defn run [ticket label source-error]
 (future
  (let [value (suss.error-context/new label)]
   (try
    (await (host/wait ticket (suss.error-context/debug-message value)))
    (when source-error (throw "intentional ordinary Source error"))
    (suss.result/ok (suss.error-context/debug-message value))
    (catch :default error (host/caught ticket) (suss.result/err "caught"))
    (finally
     (host/cleanup-entered ticket)
     (suss.error-context/close! value) (suss.error-context/close! value)
     (host/finished ticket))))))"#;
const WIT: &str = "package test:context-native-fault;world api {type context=error-context;import wait:async func(ticket:u32,label:string)->bool;import caught:func(ticket:u32);import cleanup-entered:func(ticket:u32);import finished:func(ticket:u32);export run:async func(ticket:u32,label:string,source-error:bool)->result<string,string>;}";
#[derive(Default, Debug)]
struct Trace {
    fault: bool,
    label: String,
    started: BTreeSet<u32>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    faulted: Vec<u32>,
    disposed: Vec<u32>,
    caught: Vec<u32>,
    entered: Vec<u32>,
    finished: Vec<u32>,
    wakers: Vec<Waker>,
}
type Shared = Arc<Mutex<Trace>>;
struct Io(u32, Shared);
impl Drop for Io {
    fn drop(&mut self) {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .disposed
            .push(self.0);
    }
}
fn linker() -> Linker<Shared> {
    let mut l = Linker::<Shared>::new(engine());
    for name in ["caught", "cleanup-entered", "finished"] {
        l.root()
            .func_wrap(
                name,
                move |cx: StoreContextMut<'_, Shared>, (ticket,): (u32,)| {
                    let mut t = cx.data().lock().unwrap();
                    match name {
                        "caught" => t.caught.push(ticket),
                        "cleanup-entered" => t.entered.push(ticket),
                        _ => t.finished.push(ticket),
                    }
                    Ok(())
                },
            )
            .unwrap();
    }
    l.root()
        .func_wrap_concurrent("wait", |accessor, (ticket, label): (u32, String)| {
            let (trace, gc) = accessor.with(|mut a| {
                let mut cx = a.as_context_mut();
                (cx.data().clone(), cx.gc(None))
            });
            {
                let mut t = trace.lock().unwrap();
                assert_eq!(
                    label, t.label,
                    "Native independently decoded the actual context debug message"
                );
                assert!(t.started.insert(ticket));
            }
            let io = Io(ticket, trace.clone());
            Box::pin(async move {
                gc?;
                std::future::poll_fn(|cx| {
                    let mut t = trace.lock().unwrap();
                    t.polled.insert(ticket);
                    if t.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        t.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                if ticket == 10 && trace.lock().unwrap().fault {
                    trace.lock().unwrap().faulted.push(ticket);
                    drop(io);
                    Err(wasmtime::Error::msg(
                        "intentional Native context operation failure",
                    ))
                } else {
                    trace.lock().unwrap().returned.push(ticket);
                    drop(io);
                    Ok((true,))
                }
            })
        })
        .unwrap();
    l
}
fn pending<F, T>(f: Pin<&mut F>, cx: &mut Context<'_>) -> wasmtime::Result<()>
where
    F: Future<Output = wasmtime::Result<T>> + ?Sized,
{
    match f.poll(cx) {
        Poll::Pending => Ok(()),
        Poll::Ready(Err(e)) => Err(e),
        Poll::Ready(Ok(_)) => Err(wasmtime::Error::msg(
            "context fault operation completed before external release",
        )),
    }
}
async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await
}
fn release(t: &Shared, ticket: u32) {
    let mut t = t.lock().unwrap();
    assert!(t.released.insert(ticket));
    for w in t.wakers.drain(..) {
        w.wake();
    }
}
#[test]
fn native_operation_failures_consume_context_store_without_source_recovery_or_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-native-fault.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-native-fault.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-native-fault compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            imports: ["caught", "cleanup-entered", "finished"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("host", n)))
                .collect(),
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .unwrap();
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        let name = format!("error-context-native-fault-observed-{observe}");
        std::fs::write(output.join(format!("{name}.wasm")), &bytes).unwrap();
        println!(
            "error-context-native-fault artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        let c = Component::new(engine(), &bytes).unwrap();
        for case in 0..3u32 {
            let fault = case == 2;
            let caught = case == 1;
            let label = match case {
                0 => String::new(),
                1 => "healthy:λ🦀\0é".into(),
                _ => "fault:雪\0".into(),
            };
            let trace = Arc::new(Mutex::new(Trace {
                fault,
                label: label.clone(),
                ..Default::default()
            }));
            let mut store = Store::new(engine(), trace.clone());
            store.set_fuel(200_000_000).unwrap();
            macro_rules! healthy{($v:expr)=>{match $v{Ok(v)=>v,Err(e)=>{drop(store);let t=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);panic!("unexpected context Store consumed before Native-only trace: {e:#};trace={t:?}")}}};}
            let instance = healthy!(drive(linker().instantiate_async(&mut store, &c)));
            let run = healthy!(
                instance.get_typed_func::<(u32, String, bool), (Result<String, String>,)>(
                    &mut store, "run"
                )
            );
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (10, label.clone(), caught)));
                let mut b = pin!(run.call_concurrent(accessor, (20, label.clone(), false)));
                let mut both = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    yield_once().await;
                    if trace.lock().unwrap().polled.len() == 2 {
                        both = true;
                        break;
                    }
                }
                wasmtime::ensure!(
                    both,
                    "both context operations never became externally Pending"
                );
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                release(&trace, 10);
                let first = a.as_mut().await?.0;
                wasmtime::ensure!(
                    first
                        == if caught {
                            Err("caught".into())
                        } else {
                            Ok(label.clone())
                        },
                    "healthy context exact first outcome changed"
                );
                std::future::poll_fn(|cx| {
                    pending(b.as_mut(), cx)?;
                    Poll::Ready(Ok::<_, wasmtime::Error>(()))
                })
                .await?;
                release(&trace, 20);
                wasmtime::ensure!(
                    b.as_mut().await?.0 == Ok(label.clone()),
                    "healthy context exact sibling value changed"
                );
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|r| r);
            if fault {
                // No guest diagnostics, exported counters, cleanup, GC or replay after failure.
                drop(store);
                let error = result
                    .expect_err("Native failure must escape instead of becoming a Source outcome");
                let text = format!("{error:#}");
                let t = trace.lock().unwrap();
                assert!(
                    text.contains("intentional Native context operation failure"),
                    "{text}"
                );
                assert_eq!(t.faulted, [10]);
                assert_eq!(t.started, BTreeSet::from([10, 20]));
                assert!(
                    t.caught.is_empty()
                        && t.entered.is_empty()
                        && t.finished.is_empty()
                        && t.returned.is_empty()
                );
                assert_eq!(t.disposed.len(), 2);
                println!(
                    "error-context-native-fault observed={observe} case=Native-operation whole-Store-consumed-before-Native-only-trace=true both-IO-Pending=true source-catch=0 source-cleanup=0 guest-after-failure=0 Native-IO-RAII-drops=2 canonical-context-destruction-unassessed=true diagnostic={text}"
                );
            } else {
                healthy!(result);
                healthy!(store.gc(None));
                if observe {
                    for (name, expected) in [
                        ("error-context-stats", 2u64 << 32),
                        ("error-context-drops", 2),
                        ("canonical-stats", 0),
                    ] {
                        let f = healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, name));
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, expected);
                    }
                }
                drop(store);
                let t = trace.lock().unwrap();
                assert_eq!(t.entered, [10, 20]);
                assert_eq!(t.finished, [10, 20]);
                assert_eq!(t.caught, if caught { vec![10] } else { vec![] });
                assert_eq!(t.returned, [10, 20]);
                assert_eq!(t.disposed.len(), 2);
                println!(
                    "error-context-native-fault observed={observe} case=healthy source-caught={caught} Source-cleanups=2 actual-local-canonical-drop-calls=2 Pending-sibling-survives=true exact-Native-messages=true local-live-end=0 buffer-end=0"
                );
            }
        }
    }
}

// Locate the existing canonical return, then its recursive FREE call. The shared
// injector independently validates the same call ordering before inserting a trap.
fn free_calls(bytes: &[u8]) -> usize {
    use wasmparser::{Operator, Parser, Payload, TypeRef};
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ModuleSection {
            unchecked_range, ..
        } = payload.unwrap()
        {
            let module = &bytes[unchecked_range.start as usize..unchecked_range.end as usize];
            let mut imports = Vec::new();
            let mut target = None;
            let mut codec = false;
            let mut bodies = Vec::new();
            for p in Parser::new(0).parse_all(module) {
                match p.unwrap() {
                    Payload::ImportSection(section) => {
                        for i in section.into_imports() {
                            let i = i.unwrap();
                            if matches!(i.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                                imports.push((i.module.to_owned(), i.name.to_owned()));
                            }
                        }
                    }
                    Payload::ExportSection(section) => {
                        for e in section {
                            let e = e.unwrap();
                            codec |= e.name == "allocate-arguments";
                            if e.name == "return-result" {
                                target = Some(e.index);
                            }
                        }
                    }
                    Payload::CodeSectionEntry(body) => {
                        let mut ops = body.get_operators_reader().unwrap();
                        let mut calls = Vec::new();
                        while !ops.eof() {
                            if let Operator::Call { function_index } = ops.read().unwrap() {
                                calls.push(function_index);
                            }
                        }
                        bodies.push(calls);
                    }
                    _ => (),
                }
            }
            if codec {
                let calls = &bodies[(target.unwrap() - imports.len() as u32) as usize];
                let returned = calls
                    .iter()
                    .position(|i| {
                        imports
                            .get(*i as usize)
                            .is_some_and(|(m, n)| m == "suss.canonical" && n == "return")
                    })
                    .unwrap();
                return returned + 2;
            }
        }
    }
    panic!("selected codec absent")
}
#[test]
fn vm_codec_failures_consume_context_store_without_guest_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-native-fault.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-native-fault.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-native-fault compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            imports: ["caught", "cleanup-entered", "finished"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("host", n)))
                .collect(),
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .unwrap();

    std::fs::write(output.join("error-context-vm-production.wasm"), &original).unwrap();
    println!(
        "error-context-vm artifact=error-context-vm-production bytes={} sha256={:x}",
        original.len(),
        Sha256::digest(&original)
    );
    for (mode, entry, after) in [
        ("write", "return-result", 2),
        ("read", "read-result", 1),
        ("free", "return-result", free_calls(&original)),
    ] {
        let (patched, target) = injection::trap_ordinary_codec(&original, entry, after, 1);
        println!(
            "error-context-vm-injection mode={mode} entry={entry} after-calls={after} target-function={target} inserted-unreachable=1 original-instructions-retained=true"
        );
        let observed = super::source_runtime::observe(
            &super::source_runtime::canonical_stats::instrument(&patched),
        );
        assert!(observed.starts_with(&patched));
        for (observe, bytes) in [(false, patched), (true, observed)] {
            let name = format!("error-context-vm-{mode}-observed-{observe}");
            std::fs::write(output.join(format!("{name}.wasm")), &bytes).unwrap();
            println!(
                "error-context-vm artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(&bytes)
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let label = "VM:λ🦀\0雪".to_owned();
            let trace = Arc::new(Mutex::new(Trace {
                label: label.clone(),
                ..Default::default()
            }));
            let mut store = Store::new(engine(), trace.clone());
            store.set_fuel(200_000_000).unwrap();
            macro_rules! healthy {
                ($v:expr) => {
                    match $v {
                        Ok(v) => v,
                        Err(e) => {
                            drop(store);
                            panic!("VM setup entire Store consumed before Native-only error: {e:#}")
                        }
                    }
                };
            }
            let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
            let run = healthy!(
                instance.get_typed_func::<(u32, String, bool), (Result<String, String>,)>(
                    &mut store, "run"
                )
            );
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (10, label.clone(), false)));
                let mut b = pin!(run.call_concurrent(accessor, (20, label.clone(), false)));
                let mut both = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    yield_once().await;
                    if trace.lock().unwrap().polled.len() == 2 {
                        both = true;
                        break;
                    }
                }
                wasmtime::ensure!(both, "VM fault controls never became externally Pending");
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                release(&trace, 10);
                a.as_mut().await?;
                // A post-return FREE fault can follow delivery of the typed value.
                // Finish the host future without another guest call or sibling release.
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|r| r);
            drop(store);
            let error = result.expect_err("actual codec trap must escape");
            let message = format!("{error:#}");
            assert!(message.contains("unreachable"), "{message}");
            let frames = error
                .downcast_ref::<wasmtime::WasmBacktrace>()
                .unwrap()
                .frames();
            assert_eq!(
                frames.first().unwrap().func_index(),
                target,
                "actual first trap frame must be the injected codec"
            );
            let t = trace.lock().unwrap();
            assert_eq!(t.started, BTreeSet::from([10, 20]));
            assert_eq!(t.released, BTreeSet::from([10]));
            assert_eq!(t.returned, [10]);
            assert_eq!(t.disposed.len(), 2);
            assert!(t.caught.is_empty() && t.faulted.is_empty());
            let expected = if mode == "read" { vec![] } else { vec![10] };
            assert_eq!(t.entered, expected);
            assert_eq!(t.finished, expected);
            println!(
                "error-context-vm-fault mode={mode} observed={observe} whole-Store-consumed-before-Native-only-trace=true actual-first-frame={target} both-IO-Pending=true Source-catch=0 Source-cleanups-before-fault={} guest-after-failure=0 sibling-never-released=true Native-IO-RAII-drops=2 canonical-context-destruction-unassessed=true error={message}",
                t.finished.len()
            );
        }
    }
}
