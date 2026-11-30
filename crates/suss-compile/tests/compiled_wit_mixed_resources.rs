//! Imported synchronous resource owners remain live across ordinary pending I/O.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType, Val},
};
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
#[path = "support/mixed_resource_arguments.rs"]
mod mixed_resource_arguments;
#[path = "support/mixed_resource_authority.rs"]
mod mixed_resource_authority;
#[path = "support/mixed_resource_cancellation.rs"]
mod mixed_resource_cancellation;
#[path = "support/mixed_resource_contexts.rs"]
mod mixed_resource_contexts;
#[path = "support/mixed_resource_faults.rs"]
mod mixed_resource_faults;
#[path = "support/mixed_resource_pairs.rs"]
mod mixed_resource_pairs;
#[path = "support/mixed_resource_scopes.rs"]
mod mixed_resource_scopes;
#[path = "support/mixed_resource_rust.rs"]
mod mixed_resource_rust;
const WIT: &str = r#"package test:mixed-resource-await@1.0.0;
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
 import wait:async func(value:u64)->u64;
 export run:async func(value:u64)->tuple<u32,u32,u64,u64,u64>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [value]
 (future
  (let [owner (host/open value) identity (host/identity owner) before (host/read owner)]
   (try
    (let [echoed (host/echo before) reply (await (host/wait value))]
     [identity (host/identity owner) (host/read owner) reply echoed])
    (finally (suss.resource/close! owner))))))"#;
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
fn drive<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let w = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&w);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "resource await stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(1));
            }
        }
    }
}
#[derive(Default)]
struct Probe {
    live: AtomicUsize,
    io_starts: AtomicUsize,
    io_pending_polls: AtomicUsize,
    io_drops: AtomicUsize,
}
#[derive(Default)]
struct State {
    table: ResourceTable,
    probe: Arc<Probe>,
    opened: usize,
    closed: usize,
    last_rep: u32,
    methods: usize,
    statics: usize,
}
struct Counter {
    value: u64,
    probe: Arc<Probe>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        assert!(self.probe.live.fetch_sub(1, Ordering::SeqCst) > 0);
    }
}
struct IoOperation(Arc<Probe>);
impl Drop for IoOperation {
    fn drop(&mut self) {
        self.0.io_drops.fetch_add(1, Ordering::SeqCst);
    }
}
fn artifact(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(dir) = std::env::var_os("SUSS_MIXED_RESOURCE_ARTIFACT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::PathBuf::from(dir).join(format!("{name}.wasm")),
            bytes,
        )
        .unwrap();
    }
}
#[test]
fn synchronous_imported_resource_survives_gc_and_await_then_closes_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    // This positive public-AOT regression must fail on the inspected unsupported
    // profile before any production change. A compiler diagnostic is not a pass.
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("storage#[constructor]counter", "open"),
            ("storage#[method]counter.read", "read"),
            ("storage#[method]counter.identity", "identity"),
            ("storage#[static]counter.echo", "echo"),
        ]
        .into_iter()
        .map(|(path, name)| (path.into(), Symbol::namespaced("host", name)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact("mixed-resource-await-original", &bytes);
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    let mut imports = component
        .component_type()
        .imports(engine())
        .map(|(n, _)| n.to_owned())
        .collect::<Vec<_>>();
    imports.sort();
    assert_eq!(imports, ["storage", "wait"]);
    let mut linker = Linker::<State>::new(engine());
    let mut provider = linker.instance("storage").unwrap();
    provider
        .resource(
            "counter",
            ResourceType::host::<Counter>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                ctx.data_mut()
                    .table
                    .delete(Resource::<Counter>::new_own(rep))?;
                ctx.data_mut().closed += 1;
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                let probe = ctx.data().probe.clone();
                probe.live.fetch_add(1, Ordering::SeqCst);
                let owner = ctx.data_mut().table.push(Counter { value, probe })?;
                ctx.data_mut().opened += 1;
                ctx.data_mut().last_rep = owner.rep();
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
                assert_eq!(owner.rep(), ctx.data().last_rep);
                let value = ctx.data().table.get(&owner)?.value;
                ctx.data_mut().methods += 1;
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
                assert!(ctx.data().table.get(&owner).is_ok());
                ctx.data_mut().methods += 1;
                Ok((owner.rep(),))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[static]counter.echo",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                ctx.data_mut().statics += 1;
                ctx.gc(None)?;
                Ok((value,))
            },
        )
        .unwrap();
    linker
        .root()
        .func_new_concurrent("wait", |accessor, _, params, results| {
            let [Val::U64(value)] = params else {
                panic!("ordinary async request")
            };
            let value = *value;
            let probe = accessor.with(|mut access| {
                let store = access.as_context_mut();
                assert_eq!(store.data().probe.live.load(Ordering::SeqCst), 1);
                assert_eq!(store.data().opened, 1);
                assert_eq!(store.data().closed, 0);
                store.data().probe.clone()
            });
            probe.io_starts.fetch_add(1, Ordering::SeqCst);
            let operation = IoOperation(probe.clone());
            Box::pin(async move {
                let _operation = operation;
                let mut first = true;
                std::future::poll_fn(|cx| {
                    probe.io_pending_polls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(probe.live.load(Ordering::SeqCst), 1);
                    if first {
                        first = false;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    } else {
                        Poll::Ready(())
                    }
                })
                .await;
                accessor
                    .with(|mut access| {
                        let mut store = access.as_context_mut();
                        assert_eq!(store.data().closed, 0);
                        assert_eq!(store.data().probe.live.load(Ordering::SeqCst), 1);
                        store.gc(None)
                    })
                    .unwrap();
                results[0] = Val::U64(value + 1);
                Ok(())
            })
        })
        .unwrap();
    let mut store = Store::new(engine(), State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
    let run = instance
        .get_typed_func::<(u64,), ((u32, u32, u64, u64, u64),)>(&mut store, "run")
        .unwrap();
    let value = u64::MAX - 10;
    let actual =
        drive(store.run_concurrent(async |accessor| run.call_concurrent(accessor, (value,)).await))
            .unwrap()
            .unwrap()
            .0;
    let rep = store.data().last_rep;
    assert_eq!(actual, (rep, rep, value, value + 1, value));
    store.gc(None).unwrap();
    assert_eq!(
        (
            store.data().opened,
            store.data().closed,
            store.data().methods,
            store.data().statics
        ),
        (1, 1, 4, 1)
    );
    let probe = &store.data().probe;
    assert_eq!(probe.live.load(Ordering::SeqCst), 0);
    assert_eq!(probe.io_starts.load(Ordering::SeqCst), 1);
    assert!(probe.io_pending_polls.load(Ordering::SeqCst) >= 2);
    assert_eq!(probe.io_drops.load(Ordering::SeqCst), 1);
    println!(
        "mixed-resource-await exact-u64=true same-physical-identity=true constructors=1 sync-methods=4 static=1 actual-pending-io=1 resource-close=1 native-backing-live=0 native-io-drop=1"
    );
}
