//! Real caller ownership and retained Source state across local async methods.
//! Original Suss fixture, MIT OR Apache-2.0. Registered after AOT validation.
use super::*;
use std::{
    collections::BTreeSet,
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex, OnceLock},
    task::{Context, Poll, Wake, Waker},
};
use wasmtime::{
    AsContextMut, Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, ResourceAny},
};
#[path = "async_owned_result_stats.rs"]
mod async_owned_result_stats;
#[path = "async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "canonical_stats.rs"]
mod canonical_stats;
#[path = "local_resource_stats.rs"]
mod local_resource_stats;
const API: &str = r#"package test:async-local-runtime@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;inspect:async func(ticket:u32)->u64;}
 retained:func(ticket:u32)->result<u64,string>;
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn retained [ticket]
 (try (let [value (:value (suss.resource/state (get @saved ticket)))]
        (host/read-probe value) (suss.result/ok value))
  (catch :default error (suss.result/err "expired"))))
(defn inspect [owner ticket]
 (future
  (let [before (suss.resource/state owner)]
   (when-let [previous (get @saved ticket)]
    (when-not (rejected (fn [] (suss.resource/state previous))) (throw "previous local scope revived")))
   (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "local view gained close authority"))
   (when-not (rejected (fn [] (suss.resource/await-borrows owner))) (throw "local view gained owned waiter authority"))
   (swap! saved assoc ticket owner)
   (try
    (await (host/wait ticket))
    (:value before)
    (finally
     (when-not (identical? before (suss.resource/state owner)) (throw "local state identity changed")))))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [("dropped", "dropped"), ("read-probe", "read-probe")]
            .into_iter()
            .map(|(path, name)| (path.into(), Symbol::namespaced("host", name)))
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("[method]counter.inspect", "inspect"),
            ("retained", "retained"),
        ]
        .into_iter()
        .map(|(path, name)| (format!("api#{path}"), Symbol::namespaced("app", name)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        assert!(
            matches!(item, wit_parser::WorldItem::Function(_)),
            "local runtime acquired an imported resource provider"
        );
        imports.push(resolve.name_world_key(key));
    }
    imports.sort();
    assert_eq!(imports, ["dropped", "read-probe", "wait"]);
    println!(
        "public-file-aot local-runtime complete-imports={imports:?} local-defining-interface=true compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&c).unwrap()
    })
}
struct WakeThread(std::thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F, T>(future: F) -> wasmtime::Result<T>
where
    F: Future<Output = wasmtime::Result<T>>,
{
    let mut future = pin!(future);
    let w = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&w);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => {
                if std::time::Instant::now() >= deadline {
                    return Err(wasmtime::Error::msg("local operation stalled"));
                }
                std::thread::park_timeout(std::time::Duration::from_millis(1));
            }
        }
    }
}

#[derive(Default, Debug)]
struct Trace {
    started: BTreeSet<u32>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    io_drops: Vec<u32>,
    destructors: Vec<u64>,
    reads: Vec<u64>,
    wakers: Vec<Waker>,
}
type Shared = Arc<Mutex<Trace>>;
struct Io {
    ticket: u32,
    trace: Shared,
}
impl Drop for Io {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .io_drops
            .push(self.ticket);
    }
}
fn linker() -> Linker<Shared> {
    linker_with_fault(false)
}
fn linker_with_fault(fail_destructor: bool) -> Linker<Shared> {
    let mut linker = Linker::<Shared>::new(engine());
    linker
        .root()
        .func_wrap(
            "dropped",
            move |mut cx: StoreContextMut<'_, Shared>, (value,): (u64,)| {
                cx.data().lock().unwrap().destructors.push(value);
                wasmtime::ensure!(!fail_destructor, "local destructor failure");
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "read-probe",
            |cx: StoreContextMut<'_, Shared>, (value,): (u64,)| {
                cx.data().lock().unwrap().reads.push(value);
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut a| {
                let mut cx = a.as_context_mut();
                (cx.data().clone(), cx.gc(None))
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
fn pending<F, T>(f: Pin<&mut F>, cx: &mut Context<'_>) -> wasmtime::Result<()>
where
    F: Future<Output = wasmtime::Result<T>> + ?Sized,
{
    match f.poll(cx) {
        Poll::Pending => Ok(()),
        Poll::Ready(Err(e)) => Err(e),
        Poll::Ready(Ok(_)) => Err(wasmtime::Error::msg(
            "local call returned before external release",
        )),
    }
}
fn release(trace: &Shared, ticket: u32) {
    let mut s = trace.lock().unwrap();
    s.released.insert(ticket);
    for w in s.wakers.drain(..) {
        w.wake();
    }
}
fn artifact(name: &str, bytes: &[u8]) {
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(dir) = std::env::var_os("SUSS_ASYNC_LOCAL_ARTIFACT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}.wasm")),
            bytes,
        )
        .unwrap();
    }
}
fn driver_exports(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(s) if depth == 0 => {
                for e in s {
                    let e = e.unwrap();
                    if e.name.name.starts_with("async-retirement-stats") {
                        names.push(e.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert_eq!(names.len(), 1);
    names
}
#[test]
fn caller_owns_local_state_while_borrowed_methods_suspend_and_expire() {
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_LOCAL_SCOPES").map_or(10000usize, |v| v.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("local-runtime-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {
            ($value:expr) => {
                match $value {
                    Ok(v) => v,
                    Err(e) => {
                        drop(store);
                        let native = trace
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        panic!("local lifetime Store consumed: {e:#}; native={native:?}")
                    }
                }
            };
        }
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let api = instance.get_export_index(&mut store, None, "api").unwrap();
        let ctor = instance
            .get_export_index(&mut store, Some(&api), "[constructor]counter")
            .unwrap();
        let make = healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, ctor));
        let index = instance
            .get_export_index(&mut store, Some(&api), "[method]counter.read")
            .unwrap();
        let read = healthy!(instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "[method]counter.inspect")
            .unwrap();
        let inspect =
            healthy!(instance.get_typed_func::<(ResourceAny, u32), (u64,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "retained")
            .unwrap();
        let retained =
            healthy!(instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, index));
        let stats = if observe {
            Some(healthy!(
                instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
            ))
        } else {
            None
        };
        let drivers = if observe {
            driver_exports(&bytes)
        } else {
            vec![]
        };
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let values = [
                u64::MAX - (scope % 5) as u64,
                (1u64 << 63) + 7 + (scope % 7) as u64,
            ];
            let owners = [
                healthy!(drive(make.call_async(&mut store, (values[0],)))).0,
                healthy!(drive(make.call_async(&mut store, (values[1],)))).0,
            ];
            assert!(owners.iter().all(|v| v.owned()));
            assert_eq!(owners[0].ty(), owners[1].ty());
            for i in 0..2 {
                assert_eq!(
                    healthy!(drive(read.call_async(&mut store, (owners[i],)))).0,
                    values[i]
                );
            }
            let first = scope % 2;
            let last = 1 - first;
            let tickets = [10, 20];
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(inspect.call_concurrent(accessor, (owners[0], 10)));
                let mut b = pin!(inspect.call_concurrent(accessor, (owners[1], 20)));
                let mut both = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    // call_concurrent first queues Wasm work. A host future
                    // which immediately returns Ready cannot run that queue;
                    // this independent guest call yields to the store driver.
                    wasmtime::ensure!(
                        read.call_concurrent(accessor, (owners[0],)).await?.0 == values[0],
                        "caller backing changed while scheduling local methods"
                    );
                    if trace.lock().unwrap().polled.len() == 2 {
                        both = true;
                        break;
                    }
                }
                wasmtime::ensure!(both, "both local calls never became genuinely Pending");
                accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                wasmtime::ensure!(
                    trace.lock().unwrap().destructors.is_empty(),
                    "callee destroyed caller backing"
                );
                for i in 0..2 {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (tickets[i],)).await?.0 == Ok(values[i]),
                        "local view expired while Pending"
                    );
                }
                if let Some(stats) = &stats {
                    let n = stats.call_concurrent(accessor, ()).await?.0;
                    wasmtime::ensure!(
                        n >> 32 == 2 && n & 0xffff_ffff <= 2,
                        "local backing count changed while Pending: {n}"
                    );
                }
                release(&trace, tickets[first]);
                let value = if first == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(value == values[first], "first exact local value changed");
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, (tickets[first],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "retired local view stayed usable"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired local view entered Native read probe"
                );
                wasmtime::ensure!(
                    read.call_concurrent(accessor, (owners[first],)).await?.0 == values[first],
                    "caller owner lost its Source backing before disposal"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().destructors.is_empty(),
                    "callee invoked the local destructor"
                );
                owners[first].resource_drop_concurrent(accessor).await?;
                wasmtime::ensure!(
                    trace.lock().unwrap().destructors == [values[first]],
                    "first canonical Source destructor count/value changed"
                );
                accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                std::future::poll_fn(|cx| {
                    if last == 0 {
                        pending(a.as_mut(), cx)?
                    } else {
                        pending(b.as_mut(), cx)?
                    }
                    Poll::Ready(Ok::<_, wasmtime::Error>(()))
                })
                .await?;
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, (tickets[last],))
                        .await?
                        .0
                        == Ok(values[last]),
                    "caller disposal expired sibling"
                );
                if let Some(stats) = &stats {
                    let n = stats.call_concurrent(accessor, ()).await?.0;
                    wasmtime::ensure!(
                        n >> 32 == 1 && n & 0xffff_ffff <= 2,
                        "local backing sibling did not survive target disposal: {n}"
                    );
                }
                release(&trace, tickets[last]);
                let value = if last == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(value == values[last], "sibling exact local value changed");
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, (tickets[last],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "sibling view did not expire"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired sibling entered Native read probe"
                );
                wasmtime::ensure!(
                    read.call_concurrent(accessor, (owners[last],)).await?.0 == values[last],
                    "sibling owner lost its backing"
                );
                owners[last].resource_drop_concurrent(accessor).await?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|v| v);
            healthy!(result);
            healthy!(store.gc(None));
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.destructors, [values[first], values[last]]);
                assert_eq!(s.returned, [tickets[first], tickets[last]]);
                assert_eq!(s.io_drops, s.returned);
            }
            if let Some(stats) = &stats {
                let n = healthy!(drive(stats.call_async(&mut store, ()))).0;
                assert_eq!(n >> 32, 0);
                assert!(n & 0xffff_ffff <= 2);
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
                for name in &drivers {
                    let f = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, name));
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "local-runtime observed={observe} scope={scope} exact-wide-values=true Source-state-identity=true caller-canonical-destructors=2 expired-before-Native-probe=true sibling-Pending-after-real-drop=true pool-live=0 pool-slots<=2"
                );
            }
        }
        println!(
            "local-runtime observed={observe} scopes={scopes} pairs={scopes} Source-caller-destructors={} native-IO={} callback-entry-GC={} actual-post-Pending-GC={} checked-return-GC={scopes} callee-disposals=0 one-selected-local-type=true drivers={} live=0",
            2 * scopes,
            2 * scopes,
            2 * scopes,
            2 * scopes,
            drivers.len()
        );
    }
}

#[path = "async_local_resource_recursive.rs"]
mod recursive;

#[path = "async_local_resource_future_loops.rs"]
mod future_loops;

// A synchronous guest export may complete Ready without returning control to
// Wasmtime's concurrent driver. CPU continuation callbacks need a real host
// scheduling boundary as well as polling their result futures.
async fn yield_to_store() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut yielded, true) {
            Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

#[path = "async_local_resource_owned.rs"]
mod owned;

#[path = "async_local_resource_rust.rs"]
mod generated_rust;

#[path = "async_local_resource_cancel.rs"]
mod source_cancel;

#[path = "async_local_resource_event6.rs"]
mod event6;

#[path = "async_local_resource_mixed.rs"]
mod mixed;

#[path = "async_local_resource_faults.rs"]
mod faults;

#[path = "async_local_resource_dispose.rs"]
mod dispose;

#[path = "async_local_resource_ready_owned.rs"]
mod ready_owned;

#[path = "async_local_resource_canonical_owned.rs"]
mod canonical_owned;

#[path = "async_local_resource_nested_owned.rs"]
mod nested_owned;

#[path = "async_local_resource_arguments.rs"]
mod arguments;

#[path = "async_local_resource_owned_rust.rs"]
mod generated_owned_rust;

#[path = "async_local_task_scopes.rs"]
mod task_scopes;
