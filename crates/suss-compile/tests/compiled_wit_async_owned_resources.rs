//! Regression for owned resources crossing the pending WIT ABI. Native Box
//! addresses and destructor traces witness physical identity and handoff.
#![cfg(not(target_family = "wasm"))]
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    pin::pin,
    sync::{Arc, Mutex, OnceLock},
    task::{Context, Poll, Wake, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};
#[path = "support/async_resource_static_export_event6.rs"]
mod async_resource_static_export_event6;
#[path = "support/async_borrowed_exports.rs"]
mod async_borrowed_exports;
#[path = "support/async_borrowed_imports.rs"]
mod async_borrowed_imports;
#[path = "support/async_owned_export_cancel.rs"]
mod async_owned_export_cancel;
#[path = "support/async_owned_event6.rs"]
mod async_owned_event6;
#[path = "support/async_receipt_race.rs"]
mod async_receipt_race;
#[path = "support/async_owned_nested_receipt.rs"]
mod async_owned_nested_receipt;
#[path = "support/async_owned_faults.rs"]
mod async_owned_faults;
#[path = "support/async_owned_authority.rs"]
mod async_owned_authority;
#[path = "support/async_owned_contexts.rs"]
mod async_owned_contexts;
#[path = "support/async_resource_statics.rs"]
mod async_resource_statics;
#[path = "support/async_owned_type_only.rs"]
mod async_owned_type_only;
#[path = "support/async_owned_nested.rs"]
mod async_owned_nested;
#[path = "support/async_owned_result_stats.rs"]
mod async_owned_result_stats;
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
const PROVIDER: &str = "test:async-owned/storage@1.0.0";
const WIT: &str = r#"package test:async-owned@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;}
 relay:async func(value:own<counter>,ticket:u32)->own<counter>;
 consume:async func(value:own<counter>,ticket:u32,fail:bool)->result<u64,string>;
}
world api {
 import storage;use storage.{counter};
 export run:async func(ticket:u32,value:u64,mode:u32)->result<tuple<u32,u64,bool>,string>;
 export run-alt:async func(ticket:u32,value:u64,mode:u32)->result<tuple<u32,u64,bool>,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn invoke [ticket value mode]
 (future
  (let [owner (host/open value) identity (host/identity owner)
        request (if (== mode 0) (host/relay owner ticket) (host/consume owner ticket (== mode 1)))
        moved (rejected (fn [] (host/read owner)))]
   (if (== mode 0)
    (let [returned (await request)]
     (try (suss.result/ok (list (host/identity returned) (host/read returned) (and moved (rejected (fn [] (host/read owner))))))
      (finally (suss.resource/close! returned))))
    (let [reply (await request) still-moved (rejected (fn [] (host/read owner)))]
     (if (and moved still-moved)
      (if (suss.result/err? reply) reply (suss.result/ok (list identity (suss.result/value reply) true)))
      (throw "typed result resurrected a moved owner")))))))
(defn run [ticket value mode] (invoke ticket value mode))
(defn run-alt [ticket value mode] (invoke ticket value mode))
(defn roundtrip [owner ticket]
 (future
  (let [value (host/read owner) identity (host/identity owner)
        request (host/relay owner ticket)]
   (if (rejected (fn [] (host/read owner))) nil (throw "input owner did not move"))
   (let [returned (await request)]
    (if (and (== value (host/read returned)) (== identity (host/identity returned))
             (rejected (fn [] (host/read owner))))
     returned (throw "async ownership changed physical resource or revived a moved alias"))))))"#;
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
                    "owned transfer stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(1));
            }
        }
    }
}
fn artifact(name: &str, b: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        b.len(),
        Sha256::digest(b)
    );
    if let Some(dir) = std::env::var_os("SUSS_ASYNC_OWNED_ARTIFACT_DIR") {
        let p = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join(format!("{name}.wasm")), b).unwrap();
    }
}
fn compile(roundtrip: bool) -> Vec<u8> {
    compile_profile(roundtrip, false)
}
fn compile_profile(roundtrip: bool, cancellation: bool) -> Vec<u8> {
    compile_profile_with_source(roundtrip, cancellation, UNCLAIMED_SOURCE)
}
fn compile_profile_with_source(roundtrip: bool, cancellation: bool, cancellation_source: &str) -> Vec<u8> {
    compile_profile_with_static_imports(roundtrip, cancellation, cancellation_source, false)
}
fn compile_profile_with_static_imports(roundtrip: bool, cancellation: bool, cancellation_source: &str, static_imports: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(
        &source,
        if cancellation {
            format!("{SOURCE}\n{cancellation_source}")
        } else {
            SOURCE.into()
        },
    )
    .unwrap();
    let mut schema = if roundtrip {
        WIT.replace(" export run:"," export roundtrip:async func(value:own<counter>,ticket:u32)->own<counter>;\n export run:")
    } else {
        WIT.into()
    };
    if static_imports {
        assert!(schema.contains("identity:func()->u32;}"));
        schema = schema.replace("identity:func()->u32;}", "identity:func()->u32;")
            .replace("relay:async func", "relay:static async func")
            .replace("consume:async func(value:own<counter>,ticket:u32,fail:bool)->result<u64,string>;",
                     "consume:static async func(value:own<counter>,ticket:u32,fail:bool)->result<u64,string>;}");
    }
    if cancellation {
        schema = schema.replace(" export run:", " export unclaimed-status:func()->u32;\n export cancel-unclaimed:async func(value:u64)->result<tuple<u32,u64,bool>,string>;\n export run:");
    }
    std::fs::write(&wit, &schema).unwrap();
    let mut exports = ["run", "run-alt"]
        .into_iter()
        .map(|n| (n.into(), Symbol::namespaced("app", n)))
        .collect::<Vec<_>>();
    if roundtrip {
        exports.push(("roundtrip".into(), Symbol::namespaced("app", "roundtrip")));
    }
    if cancellation {
        exports.push((
            "cancel-unclaimed".into(),
            Symbol::namespaced("app", "cancel-unclaimed"),
        ));
        exports.push((
            "unclaimed-status".into(),
            Symbol::namespaced("app", "unclaimed-status"),
        ));
    }
    println!(
        "public-file-aot async-owned-profile roundtrip={roundtrip} cancellation={cancellation} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let options = AotOptions {
        exports,
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: ["relay", "consume"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{}", pending_import_name(n, static_imports)),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    // Check the actual selected paths before the AOT assertion, so malformed test
    // options cannot masquerade as the unsupported ownership regression.
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut paths = Vec::new();
    for (k, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for name in resolve.interfaces[*id].functions.keys() {
                paths.push(format!("{}#{name}", resolve.name_world_key(k)));
            }
        }
    }
    paths.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|(p, _)| p.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(paths, mapped);
    if static_imports {
        let kinds = resolve.worlds[world].imports.values().filter_map(|item| {
            if let wit_parser::WorldItem::Interface { id, .. } = item { Some(*id) } else { None }
        }).flat_map(|id| resolve.interfaces[id].functions.values())
            .filter(|function| matches!(function.kind, wit_parser::FunctionKind::AsyncStatic(_))).count();
        assert_eq!(kinds, 2, "both pending callables retain upstream static kinds");
    }
    println!("selected-public-import-paths={paths:?} static-imports={static_imports}");
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
#[derive(Default)]
struct Trace {
    ack: bool,
    cancel_requested: bool,
    mode: u32,
    reads: Vec<u32>,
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
struct Operation {
    ticket: u32,
    owner: Option<HostCounter>,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Operation {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .io_drops
            .push(self.ticket);
    }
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
fn pending_import_name(name: &str, static_imports: bool) -> String {
    if static_imports { format!("[static]counter.{name}") } else { name.to_owned() }
}
fn linker() -> Linker<State> { linker_with_static_imports(false) }
fn linker_with_static_imports(static_imports: bool) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut provider = linker.instance(PROVIDER).unwrap();
    provider
        .resource(
            "counter",
            ResourceType::host::<HostCounter>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                let c = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<HostCounter>::new_own(rep))?;
                ctx.data().trace.lock().unwrap().canonical_drops.push(c.id);
                drop(c);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (v,): (u64,)| Ok((fresh(&mut ctx, v)?,)),
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.read",
            |mut ctx: StoreContextMut<'_, State>, (r,): (Resource<HostCounter>,)| {
                assert!(!r.owned());
                let owner = ctx.data().table.get(&r)?;
                let (v, id) = (owner.value, owner.id);
                ctx.data().trace.lock().unwrap().reads.push(id);
                ctx.gc(None)?;
                Ok((v,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.identity",
            |mut ctx: StoreContextMut<'_, State>, (r,): (Resource<HostCounter>,)| {
                assert!(!r.owned());
                let v = ctx.data().table.get(&r)?.id;
                ctx.gc(None)?;
                Ok((v,))
            },
        )
        .unwrap();
    provider
        .func_wrap_concurrent(
            &pending_import_name("relay", static_imports),
            |accessor, (r, ticket): (Resource<HostCounter>, u32)| {
                let mut op = take(accessor, r, ticket);
                Box::pin(async move {
                    wait(&mut op).await;
                    let owner = op.owner.take().unwrap();
                    let id = owner.id;
                    let address = (&*owner as *const Counter) as usize;
                    let returned = accessor.with(|mut a| {
                        let mut ctx = a.as_context_mut();
                        assert_eq!(ctx.data().trace.lock().unwrap().live[&id].1, address);
                        let r = ctx.data_mut().table.push(owner)?;
                        ctx.data_mut().peak_rep = ctx.data().peak_rep.max(r.rep());
                        ctx.gc(None)?;
                        Ok::<_, wasmtime::Error>(r)
                    })?;
                    op.trace.lock().unwrap().returned.push(ticket);
                    Ok((returned,))
                })
            },
        )
        .unwrap();
    provider
        .func_wrap_concurrent(
            &pending_import_name("consume", static_imports),
            |accessor, (r, ticket, fail): (Resource<HostCounter>, u32, bool)| {
                let mut op = take(accessor, r, ticket);
                Box::pin(async move {
                    wait(&mut op).await;
                    let owner = op.owner.take().unwrap();
                    let value = owner.value;
                    drop(owner);
                    op.trace.lock().unwrap().returned.push(ticket);
                    Ok((if fail {
                        Err(format!("typed-λ𝄞-{ticket}-{value}"))
                    } else {
                        Ok(value)
                    },))
                })
            },
        )
        .unwrap();
    linker
}
fn take(
    accessor: &wasmtime::component::Accessor<State>,
    r: Resource<HostCounter>,
    ticket: u32,
) -> Operation {
    assert!(r.owned());
    let (owner, trace) = accessor.with(|mut a| {
        let mut ctx = a.as_context_mut();
        let owner = ctx.data_mut().table.delete(r).unwrap();
        let trace = ctx.data().trace.clone();
        ctx.gc(None).unwrap();
        (owner, trace)
    });
    {
        let mut s = trace.lock().unwrap();
        let address = (&*owner as *const Counter) as usize;
        assert_eq!(s.live[&owner.id], (owner.value, address));
        assert!(
            s.starts
                .insert(ticket, (owner.id, owner.value, address))
                .is_none()
        );
        for w in s.wakers.drain(..) {
            w.wake();
        }
    }
    Operation {
        ticket,
        owner: Some(owner),
        trace,
    }
}
async fn wait(op: &mut Operation) {
    let mut first = true;
    std::future::poll_fn(|cx| {
        let mut s = op.trace.lock().unwrap();
        let owner = op.owner.as_ref().unwrap();
        assert_eq!(
            s.live[&owner.id],
            (owner.value, (&**owner as *const Counter) as usize)
        );
        if first {
            first = false;
            assert!(s.polled.insert(op.ticket));
            for w in s.wakers.drain(..) {
                w.wake();
            }
            s.wakers.push(cx.waker().clone());
            cx.waker().wake_by_ref();
            Poll::Pending
        } else if s.released.contains(&op.ticket) {
            Poll::Ready(())
        } else {
            s.wakers.push(cx.waker().clone());
            Poll::Pending
        }
    })
    .await;
}
#[test]
fn owned_imports_preserve_physical_identity_and_commit_moves_before_pending_io() {
    let original = compile(false);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_OWNED_SCOPES").map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "async-owned-imports-observed"
            } else {
                "async-owned-imports-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let names = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, [PROVIDER]);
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
        let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
        type Reply = Result<(u32, u64, bool), String>;
        let run = instance
            .get_typed_func::<(u32, u64, u32), (Reply,)>(&mut store, "run")
            .unwrap();
        let alt = instance
            .get_typed_func::<(u32, u64, u32), (Reply,)>(&mut store, "run-alt")
            .unwrap();
        for scope in 0..scopes {
            {
                let mut s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                *s = Trace::default();
            }
            store.set_fuel(100_000_000).unwrap();
            let values = [
                [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope as usize % 5],
                [
                    u64::MAX - 17,
                    (1u64 << 63) + 11,
                    9007199254740995,
                    1,
                    88,
                    1024,
                    57,
                ][scope as usize % 7],
            ];
            let modes = [scope % 3, (scope / 3) % 3];
            let first = if scope % 3 == 0 { 1 } else { 2 };
            let last = 3 - first;
            let second = if scope % 5 == 0 { run } else { alt };
            drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (1, values[0], modes[0])));
                let mut b = pin!(second.call_concurrent(accessor, (2, values[1], modes[1])));
                std::future::poll_fn(|cx| {
                    assert!(a.as_mut().poll(cx).is_pending());
                    assert!(b.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.polled.len() == 2 {
                        assert_eq!(s.live.len(), 2);
                        assert!(s.canonical_drops.is_empty() && s.backing_drops.is_empty());
                        s.released.insert(first);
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
                let reply = if first == 1 {
                    a.as_mut().await
                } else {
                    b.as_mut().await
                }
                .unwrap()
                .0;
                assert_eq!(
                    reply,
                    expected(
                        &trace,
                        first,
                        values[(first - 1) as usize],
                        modes[(first - 1) as usize]
                    )
                );
                {
                    let mut s = trace.lock().unwrap();
                    assert_eq!(s.live.len(), 1);
                    assert_eq!(s.io_drops, [first]);
                    assert_eq!(s.backing_drops, [s.starts[&first].0]);
                    assert!(!s.returned.contains(&last));
                    s.released.insert(last);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let reply = if last == 1 {
                    a.as_mut().await
                } else {
                    b.as_mut().await
                }
                .unwrap()
                .0;
                assert_eq!(
                    reply,
                    expected(
                        &trace,
                        last,
                        values[(last - 1) as usize],
                        modes[(last - 1) as usize]
                    )
                );
            }))
            .unwrap();
            store.gc(None).unwrap();
            assert!(store.data().table.is_empty());
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.returned, [first, last]);
            assert_eq!(s.io_drops, [first, last]);
            assert_eq!(s.backing_drops, [s.starts[&first].0, s.starts[&last].0]);
            assert_eq!(
                s.canonical_drops,
                [first, last]
                    .into_iter()
                    .filter(|t| modes[(*t - 1) as usize] == 0)
                    .map(|t| s.starts[&t].0)
                    .collect::<Vec<_>>()
            );
            drop(s);
            assert!(store.data().peak_rep <= 1);
            if observe {
                for n in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, n)
                        .unwrap();
                    let v = drive(f.call_async(&mut store, ())).unwrap().0;
                    if n == "canonical-stats" {
                        assert_eq!(v, 0);
                    } else {
                        assert_eq!(v & 0xffff_ffff, 0);
                        assert!(v >> 32 <= if n == "owned-result-stats" { 2 } else { 256 });
                    }
                }
                for n in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, n)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            if scope < 4 || scope % 1000 == 999 {
                println!(
                    "async-owned-imports observed={observe} scope={scope} modes={modes:?} first={first} physical-box-identities-preserved=true native-backing-live=0 resource-drops=2 io-drops=2 table-slots<=2"
                );
            }
        }
    }
}
fn expected(
    trace: &Arc<Mutex<Trace>>,
    ticket: u32,
    value: u64,
    mode: u32,
) -> Result<(u32, u64, bool), String> {
    if mode == 1 {
        Err(format!("typed-λ𝄞-{ticket}-{value}"))
    } else {
        Ok((trace.lock().unwrap().starts[&ticket].0, value, true))
    }
}
#[test]
fn owned_exports_return_the_same_physical_owner_after_async_handoff() {
    let original = compile(true);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_OWNED_EXPORT_SCOPES")
        .map_or(10_000, |value| value.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(if observe { "async-owned-exports-observed" } else { "async-owned-exports-original" }, &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(engine(), State {
            table: ResourceTable::new(), trace: trace.clone(), next: 1, peak_rep: 0,
        });
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
        let roundtrip = instance.get_typed_func::<(Resource<HostCounter>, u32), (Resource<HostCounter>,)>(&mut store, "roundtrip").unwrap();
        let leases = observe.then(|| instance.get_typed_func::<(), (u64,)>(&mut store, "owned-result-stats").unwrap());
        for scope in 0..scopes {
            store.set_fuel(100_000_000).unwrap();
            { let mut s = trace.lock().unwrap(); assert!(s.live.is_empty()); *s = Trace::default(); }
            let values = [
                [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope as usize % 5],
                [u64::MAX - 17, (1u64 << 63) + 11, 9007199254740995, 1, 88, 1024, 57][scope as usize % 7],
            ];
            let a_owner = fresh(&mut store.as_context_mut(), values[0]).unwrap();
            let b_owner = fresh(&mut store.as_context_mut(), values[1]).unwrap();
            let first = if scope % 3 == 0 { 2 } else { 1 };
            let last = 3 - first;
            let execution = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(roundtrip.call_concurrent(accessor, (a_owner, 1)));
                let mut b = pin!(roundtrip.call_concurrent(accessor, (b_owner, 2)));
                std::future::poll_fn(|cx| {
                    assert!(a.as_mut().poll(cx).is_pending());
                    assert!(b.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.polled.len() == 2 {
                        assert_eq!(s.live.len(), 2);
                        s.released.insert(first);
                        for w in s.wakers.drain(..) { w.wake(); }
                        Poll::Ready(())
                    } else { s.wakers.push(cx.waker().clone()); Poll::Pending }
                }).await;
                let first_owner = if first == 1 { a.as_mut().await?.0 } else { b.as_mut().await?.0 };
                assert!(first_owner.owned());
                accessor.with(|mut access| {
                    let mut ctx = access.as_context_mut();
                    let owner = ctx.data_mut().table.delete(first_owner).unwrap();
                    let expected = ctx.data().trace.lock().unwrap().starts[&first];
                    assert_eq!((owner.id, owner.value, (&*owner as *const Counter) as usize), expected);
                    assert_eq!(owner.value, values[(first - 1) as usize]);
                    drop(owner); ctx.gc(None).unwrap();
                });
                if let Some(f) = leases {
                    assert_eq!(f.call_concurrent(accessor, ()).await?.0, (2u64 << 32) | 1);
                }
                {
                    let mut s = trace.lock().unwrap();
                    assert_eq!(s.backing_drops, [s.starts[&first].0]);
                    assert_eq!(s.io_drops, [first]);
                    assert!(s.canonical_drops.is_empty());
                    assert!(!s.returned.contains(&last));
                    assert_eq!(s.live.len(), 1);
                    s.released.insert(last);
                    for w in s.wakers.drain(..) { w.wake(); }
                }
                let last_owner = if last == 1 { a.await?.0 } else { b.await?.0 };
                assert!(last_owner.owned());
                accessor.with(|mut access| {
                    let mut ctx = access.as_context_mut();
                    let owner = ctx.data_mut().table.delete(last_owner).unwrap();
                    let expected = ctx.data().trace.lock().unwrap().starts[&last];
                    assert_eq!((owner.id, owner.value, (&*owner as *const Counter) as usize), expected);
                    assert_eq!(owner.value, values[(last - 1) as usize]);
                    drop(owner); ctx.gc(None).unwrap();
                });
                Ok::<(), wasmtime::Error>(())
            })).and_then(|result| result);
            if let Err(error) = execution {
                drop(store); let s = trace.lock().unwrap();
                eprintln!("failed-export-store-consumed starts={:?} returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}", s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live);
                panic!("owned export pair failed: {error:#}");
            }
            store.gc(None).unwrap(); assert!(store.data().table.is_empty());
            { let s = trace.lock().unwrap(); assert!(s.live.is_empty()); assert!(s.canonical_drops.is_empty());
              assert_eq!(s.backing_drops, [s.starts[&first].0, s.starts[&last].0]); assert_eq!(s.io_drops, [first, last]); }
            if observe {
                for name in ["canonical-stats", "async-ownership-stats", "owned-result-stats"] {
                    let f = instance.get_typed_func::<(), (u64,)>(&mut store, name).unwrap();
                    let count = drive(f.call_async(&mut store, ())).unwrap().0;
                    if name == "canonical-stats" { assert_eq!(count, 0); }
                    else { assert_eq!(count & 0xffff_ffff, 0); assert!(count >> 32 <= if name == "owned-result-stats" { 2 } else { 256 }); }
                }
                for name in ["async-retirement-stats", "async-retirement-stats-1", "async-retirement-stats-2"] {
                    let f = instance.get_typed_func::<(), (u32,)>(&mut store, name).unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            assert!(store.data().peak_rep <= 1, "two native resource slots reused");
            if scope < 4 || scope % 1000 == 999 {
                println!("async-owned-export observed={observe} scope={scope} first={first} values={values:?} exact-physical-identities=true source-canonical-drops=0 caller-backing-drops=2 io-drops=2 live=0 slots<=2");
            }
        }
        println!("async-owned-export observed={observe} scopes={scopes} caller-backing-drops={} io-drops={} source-canonical-drops=0 observed-roots=0-if-observed", 2 * scopes, 2 * scopes);
    }
}

// Keep the returned future Ready without reading its payload. The child is
// suspended on a different imported operation when its parent cancels it.
const UNCLAIMED_SOURCE: &str = r#"
(def unclaimed (atom nil))
(defn unclaimed-status [] (if (nil? @unclaimed) 0 (suss.internal.async/status @unclaimed)))
(defn cancel-unclaimed [value]
 (future
  (try
  (let [child (future
               (let [request (host/relay (host/open value) 1)
                     blocker (host/consume (host/open 31) 101 false)]
                (if (and (rejected (fn [] (suss.async/resolve! request nil)))
                         (rejected (fn [] (suss.async/reject! request "forged")))
                         (== (suss.internal.async/status request) 0))
                 nil (throw "source settlement bypassed a pending owned completion"))
                (reset! unclaimed request)
                (await blocker)
                (let [returned (await request)]
                 (try (host/read returned) (finally (suss.resource/close! returned))))))
        control (host/consume (host/open 41) 201 false)]
   (await control)
   (if (== (suss.internal.async/status @unclaimed) 1) nil
    (throw "owned result was not Ready before child cancellation"))
   (if (or (suss.async/resolve! @unclaimed nil)
           (suss.async/reject! @unclaimed "late")
           (suss.async/cancel! @unclaimed))
    (throw "settled owned completion changed its first outcome") nil)
   (if (suss.async/cancel! child) nil (throw "child was not pending"))
   (try (do (await child) (suss.result/err "cancelled child unexpectedly succeeded"))
    (catch :default error
     (reset! unclaimed nil)
     (suss.result/ok (list 0 value true)))))
   (catch :default error (suss.result/err (str "source guard: " error))))))"#;

fn check_cancelled_owned_profile(cleanup: Option<bool>) {
    check_cancelled_owned_profile_with_static(cleanup, false);
}
fn check_cancelled_owned_profile_with_static(cleanup: Option<bool>, static_imports: bool) {
    let source = match cleanup {
        None => UNCLAIMED_SOURCE.into(),
        Some(claim) => FINALLY_OWNED_SOURCE.replace("CLEANUP_ACTION", if claim {
            "(let [returned (await request)] (try (if (== value (host/read returned)) nil (throw \"cleanup value changed\")) (finally (suss.resource/close! returned))))"
        } else { "nil" }),
    };
    let profile = cleanup.map_or_else(|| "unclaimed-body".to_owned(), |claim| format!("finally-claim-{claim}"));
    let profile = if static_imports { format!("static-{profile}") } else { profile };
    let drops = if cleanup.is_some() { 6 } else { 4 };
    let original = compile_profile_with_static_imports(false, true, &source, static_imports);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = if static_imports {
        std::env::var("SUSS_ASYNC_STATIC_CANCEL_SCOPES").map_or(16, |value| value.parse::<u32>().unwrap())
    } else {
        std::env::var(if cleanup.is_some() { "SUSS_ASYNC_OWNED_CLEANUP_SCOPES" } else { "SUSS_ASYNC_OWNED_CANCEL_SCOPES" })
            .map_or(if cleanup.is_some() { 16 } else { 10_000 }, |value| value.parse::<u32>().unwrap())
    };
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("async-owned-{profile}-observed-{observe}"), &bytes);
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
        let instance = match drive(linker_with_static_imports(static_imports).instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => { drop(store); panic!("cancellation instantiation Store consumed: {error:#}"); }
        };
        type Reply = Result<(u32, u64, bool), String>;
        let cancel = instance
            .get_typed_func::<(u64,), (Reply,)>(&mut store, "cancel-unclaimed")
            .unwrap();
        let sibling = instance
            .get_typed_func::<(u32, u64, u32), (Reply,)>(&mut store, "run-alt")
            .unwrap();
        let probe = instance
            .get_typed_func::<(), (u32,)>(&mut store, "unclaimed-status")
            .unwrap();
        let lease_stats = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "owned-result-stats")
                .unwrap()
        });
        for scope in 0..scopes {
            store.set_fuel(100_000_000).unwrap();
            {
                let mut state = trace.lock().unwrap();
                assert!(state.live.is_empty());
                *state = Trace::default();
            }
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope as usize % 5];
            let sibling_value = [
                u64::MAX - 17,
                (1u64 << 63) + 11,
                9007199254740995,
                1,
                88,
                1024,
                57,
            ][scope as usize % 7];
            let execution = drive(store.run_concurrent(async |accessor| {
            let mut a = pin!(cancel.call_concurrent(accessor, (value,)));
            let mut b = pin!(sibling.call_concurrent(accessor, (2, sibling_value, 0)));
            std::future::poll_fn(|cx| {
                match a.as_mut().poll(cx) {
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Ready(Ok(_)) => return Poll::Ready(Err(wasmtime::Error::msg("cancellation control returned before release"))),
                    Poll::Pending => (),
                }
                match b.as_mut().poll(cx) {
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Ready(Ok(_)) => return Poll::Ready(Err(wasmtime::Error::msg("cancellation control returned before release"))),
                    Poll::Pending => (),
                }
                let mut s = trace.lock().unwrap();
                if s.polled.len() == 4 {
                    assert_eq!(s.live.len(), 4);
                    s.released.insert(1);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    if s.returned.contains(&1) {
                        Poll::Ready(Ok::<(), wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                } else {
                    s.wakers.push(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await?;
            accessor.with(|mut access| access.as_context_mut().gc(None))?;
            let mut ready = false;
            for _ in 0..64 {
                if probe.call_concurrent(accessor, ()).await?.0 == 1 { ready = true; break; }
                let mut first = true;
                std::future::poll_fn(|cx| {
                    if first { first = false; cx.waker().wake_by_ref(); Poll::Pending } else { Poll::Ready(Ok::<(), wasmtime::Error>(())) }
                }).await?;
            }
            assert!(ready, "native return never became Ready in the guest");
            if let Some(stats) = lease_stats {
                let value = stats.call_concurrent(accessor, ()).await?.0;
                assert_eq!(value, (2u64 << 32) | 2, "two unclaimed owned results before cancellation");
            }
            if scope < 4 || scope % 1000 == 999 { println!("async-owned-{profile} observed={observe} scope={scope} guest-probe-ready-before-parent-release=true"); }
            {
                let mut s = trace.lock().unwrap();
                s.released.insert(201);
                for w in s.wakers.drain(..) { w.wake(); }
            }
            if cleanup.is_some() {
            std::future::poll_fn(|cx| {
                match a.as_mut().poll(cx) {
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Ready(Ok(_)) => return Poll::Ready(Err(wasmtime::Error::msg("cancellation control returned before release"))),
                    Poll::Pending => (),
                }
                match b.as_mut().poll(cx) {
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Ready(Ok(_)) => return Poll::Ready(Err(wasmtime::Error::msg("cancellation control returned before release"))),
                    Poll::Pending => (),
                }
                let mut s = trace.lock().unwrap();
                if s.polled.contains(&301) && s.polled.contains(&401) {
                    s.released.insert(301);
                    for w in s.wakers.drain(..) { w.wake(); }
                    if s.returned.contains(&301) { return Poll::Ready(Ok::<(), wasmtime::Error>(())); }
                }
                s.wakers.push(cx.waker().clone());
                Poll::Pending
            }).await?;
            let mut cleanup_ready = false;
            for _ in 0..64 {
                if probe.call_concurrent(accessor, ()).await?.0 == 1 { cleanup_ready = true; break; }
                let mut first = true;
                std::future::poll_fn(|cx| {
                    if first { first = false; cx.waker().wake_by_ref(); Poll::Pending } else { Poll::Ready(Ok::<(), wasmtime::Error>(())) }
                }).await?;
            }
            assert!(cleanup_ready, "finally-created result must become Ready under a consumed latch");
            accessor.with(|mut access| access.as_context_mut().gc(None))?;
            if let Some(stats) = lease_stats {
                assert_eq!(stats.call_concurrent(accessor, ()).await?.0, (2u64 << 32) | 2);
            }
            {
                let mut s = trace.lock().unwrap();
                // The detached body dependency is cancelled by the bridge at
                // invocation retirement, after the child finishes its finally.
                assert_eq!(s.live.len(), 4, "sibling, cleanup result, and both native blockers remain live");
                assert!(s.live.contains_key(&s.starts[&101].0));
                assert!(!s.live.contains_key(&s.starts[&1].0));
                assert!(s.live.contains_key(&s.starts[&301].0));
                assert!(!s.returned.contains(&401) && !s.returned.contains(&2));
                s.released.insert(401);
                for w in s.wakers.drain(..) { w.wake(); }
            }
            }
            assert_eq!(a.await?.0, Ok((0, value, true)));
            if let Some(stats) = lease_stats {
                let value = stats.call_concurrent(accessor, ()).await?.0;
                assert_eq!(value, (2u64 << 32) | 1, "only the sibling's pending result remains leased");
            }
            {
                let mut s = trace.lock().unwrap();
                let sibling_id = s.starts[&2].0;
                let returned_id = s.starts[&1].0;
                let returned_live = s.live.contains_key(&returned_id);
                drop(s);
                assert!(!returned_live, "Ready unclaimed owner leaked after source-child cancellation");
                let mut s = trace.lock().unwrap();
                assert_eq!(s.live.keys().copied().collect::<Vec<_>>(), [sibling_id]);
                let mut expected_drops = vec![returned_id];
                if cleanup.is_some() {
                    let cleanup_id = s.starts[&301].0;
                    assert!(!s.live.contains_key(&cleanup_id), "finally-created Ready owner leaked at terminal");
                    expected_drops.push(cleanup_id);
                }
                assert_eq!(s.canonical_drops, expected_drops);
                assert!(!s.returned.contains(&101) && !s.returned.contains(&2));
                s.released.insert(2);
                for w in s.wakers.drain(..) {
                    w.wake();
                }
            }
            assert_eq!(b.await?.0, expected(&trace, 2, sibling_value, 0));
            Ok::<(), wasmtime::Error>(())
        })).and_then(|result| result);
            if let Err(error) = execution {
                drop(store);
                let s = trace.lock().unwrap();
                eprintln!(
                    "failed-store-retired-before-rust-trace starts={:?} returned={:?} polled={:?} backing-drops={:?} canonical-drops={:?} io-drops={:?} live={:?}",
                    s.starts,
                    s.returned,
                    s.polled,
                    s.backing_drops,
                    s.canonical_drops,
                    s.io_drops,
                    s.live
                );
                panic!("owned cancellation execution failed: {error:#}");
            }
            if let Err(error) = store.gc(None) { drop(store); panic!("cancellation return GC Store consumed: {error:#}"); }
            assert!(store.data().table.is_empty());
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.backing_drops.len(), drops);
            assert_eq!(s.io_drops.len(), drops);
            drop(s);
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let value = match drive(f.call_async(&mut store, ())) {
                        Ok((value,)) => value,
                        Err(error) => { drop(store); panic!("cancellation observer Store consumed: {error:#}"); }
                    };
                    if name == "canonical-stats" {
                        assert_eq!(value, 0);
                    } else {
                        assert_eq!(value & 0xffff_ffff, 0);
                        assert!(value >> 32 <= if name == "owned-result-stats" { 2 } else { 256 });
                    }
                }
                for name in [
                    "async-retirement-stats",
                    "async-retirement-stats-1",
                    "async-retirement-stats-2",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    let value = match drive(f.call_async(&mut store, ())) {
                        Ok((value,)) => value,
                        Err(error) => { drop(store); panic!("cancellation driver observer Store consumed: {error:#}"); }
                    };
                    assert_eq!(value, 0);
                }
            }
            assert!(
                store.data().peak_rep <= 3,
                "at most four reusable native resource slots"
            );
            if scope < 4 || scope % 1000 == 999 {
                println!(
                    "async-owned-{profile} observed={observe} scope={scope} exact-value={value} sibling-value={sibling_value} source-child-cancel=true sibling-isolated=true checked-Pending-GC={} checked-return-GC=1 backing-drops={drops} io-drops={drops} lease-slots<=2-if-observed native-slots<=4", if cleanup.is_some() { 2 } else { 1 }
                );
            }
        }
        println!(
            "async-owned-{profile} observed={observe} scopes={scopes} resource-backing-drops={} native-io-drops={} lease-live-after-each-scope=0-if-observed",
            drops as u32 * scopes,
            drops as u32 * scopes
        );
    }
}



const FINALLY_OWNED_SOURCE: &str = r#"
(def unclaimed (atom nil))
(defn unclaimed-status [] (if (nil? @unclaimed) 0 (suss.internal.async/status @unclaimed)))
(defn cancel-unclaimed [value]
 (future
  (try
   (let [child (future
                (try
                 (let [request (host/relay (host/open value) 1)
                       blocker (host/consume (host/open 31) 101 false)]
                  (reset! unclaimed request)
                  (await blocker)
                  (let [returned (await request)] (suss.resource/close! returned)))
                 (finally
                  (let [request (host/relay (host/open value) 301)
                        blocker (host/consume (host/open 51) 401 false)]
                   (reset! unclaimed request)
                   (await blocker)
                   CLEANUP_ACTION))))
         control (host/consume (host/open 41) 201 false)]
    (await control)
    (if (== (suss.internal.async/status @unclaimed) 1) nil
     (throw "body owned result was not Ready before child cancellation"))
    (if (suss.async/cancel! child) nil (throw "child was not pending"))
    (try (do (await child) (suss.result/err "cancelled child unexpectedly succeeded"))
     (catch :default error
      (reset! unclaimed nil)
      (suss.result/ok (list 0 value true)))))
   (catch :default error (suss.result/err (str "source guard: " error))))))"#;


#[test]
fn cancelled_child_retires_ready_unclaimed_owner_while_sibling_stays_pending() {
    check_cancelled_owned_profile(None);
}

#[test]
fn cancelled_finally_owns_new_results_until_claim_or_task_terminal() {
    for claim in [false, true] { check_cancelled_owned_profile(Some(claim)); }
}


const RECEIPT_OWNED_SOURCE: &str = r#"
(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom nil))
(def cancellations (atom 0))
(defn cancel-saved []
 (if (nil? @saved) nil
  (if (suss.async/cancel! @saved) (swap! cancellations inc)
   (throw "returned callback hook did not cancel a Pending completion"))))
(defn run [ticket value mode]
 (future
  (let [owner (host/open value) request (host/relay owner ticket)]
   (if (== ticket 1) (do (reset! cancellations 0) (reset! saved request)) nil)
   (try
    (let [returned (await request)]
     (try (suss.result/ok (list (host/identity returned) (host/read returned) true))
      (finally (suss.resource/close! returned))))
    (catch :default error
     (if (and (== ticket 1) (== @cancellations 1)) (suss.result/ok (list 0 value true)) (throw error)))
    (finally (if (== ticket 1) (reset! saved nil) nil))))))"#;

#[test]
fn returned_owned_receipt_cancelled_before_copy_drops_once_with_pending_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, RECEIPT_OWNED_SOURCE).unwrap();
    let schema = WIT.replace(" export run-alt:async func(ticket:u32,value:u64,mode:u32)->result<tuple<u32,u64,bool>,string>;", "");
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [("[constructor]counter", "open"), ("[method]counter.read", "read"), ("[method]counter.identity", "identity")]
            .into_iter().map(|(p,n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n))).collect(),
        async_imports: ["relay", "consume"].into_iter().map(|n| AsyncImportMapping {
            wit_name: format!("{PROVIDER}#{n}"), source: Symbol::namespaced("host", n),
        }).collect(),
        ..Default::default()
    };
    println!("public-file-aot async-owned-receipt compiler-source-sha256={}", suss_compile::compiler_source_sha256());
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact("async-owned-receipt-production", &original);
    for hooked in [false, true] {
        // This wrapper changes callback ordering, preserves all original core
        // modules, and runs real source cancellation before the production
        // Returned callback. It is not an exact prefix of the original.
        let base = if hooked { async_receipt_race::cancel_before_returned_callback(&original) } else { original.clone() };
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(&canonical_stats::instrument(&base)));
        assert!(observed.starts_with(&base));
        for (observe, bytes) in [(false, base), (true, observed)] {
            artifact(&format!("async-owned-receipt-hook-{hooked}-observed-{observe}"), &bytes);
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(engine(), State { table:ResourceTable::new(), trace:trace.clone(), next:1, peak_rep:0 });
            store.set_fuel(100_000_000).unwrap();
            let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
            type Reply = Result<(u32,u64,bool),String>;
            let run = instance.get_typed_func::<(u32,u64,u32),(Reply,)>(&mut store,"run").unwrap();
            for scope in 0..16usize {
                store.set_fuel(100_000_000).unwrap();
                { let mut s=trace.lock().unwrap();assert!(s.live.is_empty());*s=Trace::default(); }
                let value=[u64::MAX,(1u64<<63)+7,9007199254740993,0,29][scope%5];
                let sibling_value=[u64::MAX-17,(1u64<<63)+11,9007199254740995,1,88,1024,57][scope%7];
                let execution=drive(store.run_concurrent(async |accessor| {
                    let mut a=pin!(run.call_concurrent(accessor,(1,value,0)));
                    let mut b=pin!(run.call_concurrent(accessor,(2,sibling_value,0)));
                    std::future::poll_fn(|cx| {
                        assert!(a.as_mut().poll(cx).is_pending());assert!(b.as_mut().poll(cx).is_pending());
                        let mut s=trace.lock().unwrap();
                        if s.polled.len()==2 {
                            assert_eq!(s.live.len(),2);s.released.insert(1);
                            for w in s.wakers.drain(..) { w.wake(); } Poll::Ready(())
                        } else { s.wakers.push(cx.waker().clone());Poll::Pending }
                    }).await;
                    let reply=a.await?.0;
                    assert_eq!(reply,if hooked { Ok((0,value,true)) } else { expected(&trace,1,value,0) });
                    {
                        let mut s=trace.lock().unwrap();let target=s.starts[&1].0;let sibling=s.starts[&2].0;
                        assert_eq!(s.returned,[1]);assert_eq!(s.canonical_drops,[target]);assert_eq!(s.backing_drops,[target]);assert_eq!(s.io_drops,[1]);
                        assert_eq!(s.live.keys().copied().collect::<Vec<_>>(),[sibling]);
                        s.released.insert(2);for w in s.wakers.drain(..) { w.wake(); }
                    }
                    assert_eq!(b.await?.0,expected(&trace,2,sibling_value,0));
                    Ok::<(),wasmtime::Error>(())
                }));
                if let Err(error)=execution {
                    drop(store);let s=trace.lock().unwrap();
                    eprintln!("failed-store-consumed returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}",s.returned,s.canonical_drops,s.backing_drops,s.io_drops,s.live);
                    panic!("owned receipt race failed: {error:#}");
                }
                store.gc(None).unwrap();assert!(store.data().table.is_empty());
                {let s=trace.lock().unwrap();assert!(s.live.is_empty());assert_eq!(s.canonical_drops.len(),2);assert_eq!(s.backing_drops.len(),2);assert_eq!(s.io_drops.len(),2);}
                assert!(store.data().peak_rep<=1);
                if observe {
                    for name in ["canonical-stats","async-ownership-stats","owned-result-stats"] {
                        let f=instance.get_typed_func::<(),(u64,)>(&mut store,name).unwrap();let count=drive(f.call_async(&mut store,())).unwrap().0;
                        if name=="canonical-stats" {assert_eq!(count,0);}else{assert_eq!(count&0xffff_ffff,0);assert!(count>>32<=if name=="owned-result-stats"{2}else{256});}
                    }
                    for name in ["async-retirement-stats"] {
                        let f=instance.get_typed_func::<(),(u32,)>(&mut store,name).unwrap();assert_eq!(drive(f.call_async(&mut store,())).unwrap().0,0);
                    }
                }
            }
            println!("async-owned-receipt hooked={hooked} observed={observe} scopes=16 sibling-isolated=true physical-backing-drops=32 native-io-drops=32 canonical-drops=32 observed-healthy-roots=0-if-observed");
        }
    }
}
