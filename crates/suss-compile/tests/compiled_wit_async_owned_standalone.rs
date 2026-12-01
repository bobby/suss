//! Standalone async exports must not require a dummy asynchronous host import.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};

#[path = "support/async_owned_result_stats.rs"]
mod async_owned_result_stats;
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
fn artifact(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(dir) = std::env::var_os("SUSS_STANDALONE_OWNED_ARTIFACT_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.wasm")), bytes).unwrap();
    }
}
const WIT: &str = r#"package test:standalone-owned@1.0.0;
interface storage {
 resource counter;
 record parcel { owner:own<counter>, info:tuple<u64,string> }
}
world api {
 import storage; use storage.{counter,parcel};
 export relay:async func(value:own<counter>)->own<counter>;
 export nested:async func(value:option<list<parcel>>)->result<option<list<parcel>>,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn relay [value] (future (await (future value))))
(defn nested [value] (future [:ok (await (future value))]))"#;

struct Counter {
    value: u64,
    drops: Arc<AtomicUsize>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
struct Parcel {
    owner: Resource<Box<Counter>>,
    info: (u64, String),
}
type Packet = Option<Vec<Parcel>>;
fn drive<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(std::task::Waker::noop());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "standalone relay stalled"
                );
                std::thread::yield_now();
            }
        }
    }
}
#[test]
fn type_only_provider_owners_roundtrip_without_async_imports() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["relay", "nested"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-owned compiler-source-sha256={} selected-host-functions=0",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options)
        .expect("standalone owned async exports must compile without dummy imports");
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let mut canonical_calls = 0;
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::ModuleSection {
            unchecked_range, ..
        } = payload.unwrap()
        {
            for payload in wasmparser::Parser::new(0).parse_all(
                &bytes[usize::try_from(unchecked_range.start).unwrap()
                    ..usize::try_from(unchecked_range.end).unwrap()],
            ) {
                if let wasmparser::Payload::ImportSection(imports) = payload.unwrap() {
                    for import in imports.into_imports() {
                        let import = import.unwrap();
                        canonical_calls +=
                            usize::from(import.module == "suss.canonical" && import.name == "call");
                    }
                }
            }
        }
    }
    assert_eq!(
        canonical_calls, 0,
        "export-only codecs must not fabricate canonical host calls"
    );
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model_async(true)
        .wasm_component_model_implements(true)
        .wasm_component_model_async_stackful(false)
        .wasm_component_model_more_async_builtins(true)
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    artifact("standalone-owned-production", &bytes);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&bytes),
    ));
    assert!(observed.starts_with(&bytes));
    let scopes = std::env::var("SUSS_STANDALONE_OWNED_SCOPES")
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(10_000);
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, bytes), (true, observed)] {
        artifact(&format!("standalone-owned-observed-{observe}"), &bytes);
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(&engine)
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["test:standalone-owned/storage@1.0.0"]
        );
        let mut linker = Linker::<ResourceTable>::new(&engine);
        linker
            .instance("test:standalone-owned/storage@1.0.0")
            .unwrap()
            .resource(
                "counter",
                ResourceType::host::<Box<Counter>>(),
                |mut store: StoreContextMut<'_, ResourceTable>, rep| {
                    drop(
                        store
                            .data_mut()
                            .delete(Resource::<Box<Counter>>::new_own(rep))?,
                    );
                    Ok(())
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, ResourceTable::new());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let relay = instance
            .get_typed_func::<(Resource<Box<Counter>>,), (Resource<Box<Counter>>,)>(
                &mut store, "relay",
            )
            .unwrap();
        let nested = instance
            .get_typed_func::<(Packet,), (Result<Packet, String>,)>(&mut store, "nested")
            .unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        let mut expected_drops = 0;
        let mut peak_rep = 0;
        for scope in 0..scopes {
            store.set_fuel(100_000_000).unwrap();
            let value = [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope % 5];
            let owner = Box::new(Counter {
                value,
                drops: drops.clone(),
            });
            let address = (&*owner as *const Counter) as usize;
            let handle = store.data_mut().push(owner).unwrap();
            peak_rep = peak_rep.max(handle.rep());
            let returned = drive(relay.call_async(&mut store, (handle,))).unwrap().0;
            {
                let owner = store.data().get(&returned).unwrap();
                assert_eq!(owner.value, value);
                assert_eq!((&**owner as *const Counter) as usize, address);
            }
            let other_value = [
                u64::MAX - 19,
                (1u64 << 63) + 17,
                9_007_199_254_740_997,
                1,
                89,
                1024,
                57,
            ][scope % 7];
            let mut expected = vec![];
            let packet = match scope % 3 {
                0 => {
                    let other = Box::new(Counter {
                        value: other_value,
                        drops: drops.clone(),
                    });
                    let other_address = (&*other as *const Counter) as usize;
                    let other = store.data_mut().push(other).unwrap();
                    peak_rep = peak_rep.max(other.rep());
                    let info = (value.wrapping_add(17), format!("standalone-λ𝄞-{scope}-a"));
                    let other_info = (
                        other_value.wrapping_add(31),
                        format!("standalone-λ𝄞-{scope}-b"),
                    );
                    expected.extend([
                        (value, address, info.clone()),
                        (other_value, other_address, other_info.clone()),
                    ]);
                    Some(vec![
                        Parcel {
                            owner: returned,
                            info,
                        },
                        Parcel {
                            owner: other,
                            info: other_info,
                        },
                    ])
                }
                1 => {
                    drop(store.data_mut().delete(returned).unwrap());
                    expected_drops += 1;
                    Some(vec![])
                }
                _ => {
                    drop(store.data_mut().delete(returned).unwrap());
                    expected_drops += 1;
                    None
                }
            };
            let reply = drive(nested.call_async(&mut store, (packet,)))
                .unwrap()
                .0
                .unwrap();
            assert_eq!(reply.is_some(), scope % 3 != 2);
            let parcels = reply.unwrap_or_default();
            assert_eq!(parcels.len(), expected.len());
            for (parcel, (value, address, info)) in parcels.into_iter().zip(expected) {
                assert_eq!(parcel.info, info);
                let owner = store.data_mut().delete(parcel.owner).unwrap();
                assert_eq!(owner.value, value);
                assert_eq!((&*owner as *const Counter) as usize, address);
                drop(owner);
                expected_drops += 1;
            }
            store.gc(None).unwrap();
            assert!(store.data().is_empty());
            assert_eq!(drops.load(Ordering::SeqCst), expected_drops);
            assert!(
                peak_rep <= 1,
                "at most two reusable physical resource slots"
            );
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let function = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(
                        drive(function.call_async(&mut store, ())).unwrap().0,
                        0,
                        "{name}: no import journals or owned-import result leases"
                    );
                }
                for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let function = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(drive(function.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
        }
        println!(
            "standalone-owned observed={observe} scopes={scopes} physical-identity=true exact-u64-unicode=true some-full-empty-none=true caller-drops={expected_drops} native-table-empty=true native-slots<=2 observed-alloc-journal-driver-lease-roots=0-if-observed"
        );
    }
}

#[test]
fn supported_standalone_schema_reaches_user_macro_after_authority_validation() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &source,
        "(ns app) (defmacro witness [] (throw :standalone-macro-witness)) (witness)",
    )
    .unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["relay", "nested"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    let error = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap_err();
    assert!(
        error.contains("Compiled macro expansion failed during compiled macro invocation"),
        "{error}"
    );
    println!(
        "standalone-owned supported-schema=true effectful-macro-witness=reached phase-only-no-component-claim"
    );
}

#[test]
fn synchronous_resource_provider_preserves_identity_moves_and_explicit_close_without_async_imports()
{
    const API: &str = r#"package test:standalone-sync-owned@1.0.0;
interface storage { resource counter { constructor(value:u64); read:func()->u64; } }
world api { import storage;use storage.{counter};
 export make:async func(value:u64)->own<counter>;
 export relay:async func(value:own<counter>)->own<counter>;
 export close:async func(value:own<counter>)->u64;
 export stale:func()->bool;
}"#;
    const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom nil))
(defn make [value]
 (future (let [owner (host/open value)]
  (if (== value (host/read owner)) nil (throw "constructor changed exact u64"))
  (reset! saved owner) owner)))
(defn relay [owner] (future (host/read owner) (reset! saved owner) (await (future owner))))
(defn close [owner] (future (let [value (host/read owner)] (reset! saved owner) (suss.resource/close! owner) value)))
(defn stale [] (try (do (suss.resource/close! @saved) false) (catch :default error true)))"#;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("test:standalone-sync-owned/storage@1.0.0#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        exports: ["make", "relay", "close", "stale"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-sync-owned compiler-source-sha256={} sync-mappings=2 async-mappings=0",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    artifact("standalone-sync-owned-production", &original);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model_async(true)
        .wasm_component_model_implements(true)
        .wasm_component_model_async_stackful(false)
        .wasm_component_model_more_async_builtins(true)
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("standalone-sync-owned-observed-{observe}"), &bytes);
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(&engine)
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["test:standalone-sync-owned/storage@1.0.0"]
        );
        let drops = Arc::new(AtomicUsize::new(0));
        let attempts = Arc::new(AtomicUsize::new(0));
        let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut linker = Linker::<ResourceTable>::new(&engine);
        let mut provider = linker
            .instance("test:standalone-sync-owned/storage@1.0.0")
            .unwrap();
        let trace = attempts.clone();
        provider
            .resource(
                "counter",
                ResourceType::host::<Box<Counter>>(),
                move |mut store: StoreContextMut<'_, ResourceTable>, rep| {
                    trace.fetch_add(1, Ordering::SeqCst);
                    drop(
                        store
                            .data_mut()
                            .delete(Resource::<Box<Counter>>::new_own(rep))?,
                    );
                    Ok(())
                },
            )
            .unwrap();
        let trace = drops.clone();
        provider
            .func_wrap(
                "[constructor]counter",
                move |mut store: StoreContextMut<'_, ResourceTable>, (value,): (u64,)| {
                    let owner = store.data_mut().push(Box::new(Counter {
                        value,
                        drops: trace.clone(),
                    }))?;
                    Ok((owner,))
                },
            )
            .unwrap();
        let trace = reads.clone();
        provider
            .func_wrap(
                "[method]counter.read",
                move |store: StoreContextMut<'_, ResourceTable>,
                      (owner,): (Resource<Box<Counter>>,)| {
                    assert!(!owner.owned());
                    let backing = store.data().get(&owner)?;
                    trace
                        .lock()
                        .unwrap()
                        .push((backing.value, (&**backing as *const Counter) as usize));
                    Ok((backing.value,))
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, ResourceTable::new());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let make = instance
            .get_typed_func::<(u64,), (Resource<Box<Counter>>,)>(&mut store, "make")
            .unwrap();
        let relay = instance
            .get_typed_func::<(Resource<Box<Counter>>,), (Resource<Box<Counter>>,)>(
                &mut store, "relay",
            )
            .unwrap();
        let close = instance
            .get_typed_func::<(Resource<Box<Counter>>,), (u64,)>(&mut store, "close")
            .unwrap();
        let stale = instance
            .get_typed_func::<(), (bool,)>(&mut store, "stale")
            .unwrap();
        for scope in 0..16usize {
            store.set_fuel(100_000_000).unwrap();
            reads.lock().unwrap().clear();
            let value = [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope % 5];
            let owner = drive(make.call_async(&mut store, (value,))).unwrap().0;
            let address = {
                let backing = store.data().get(&owner).unwrap();
                assert_eq!(backing.value, value);
                (&**backing as *const Counter) as usize
            };
            assert_eq!(owner.rep(), 0);
            assert!(drive(stale.call_async(&mut store, ())).unwrap().0);
            assert_eq!(attempts.load(Ordering::SeqCst), scope);
            assert_eq!(drops.load(Ordering::SeqCst), scope);
            let owner = drive(relay.call_async(&mut store, (owner,))).unwrap().0;
            {
                let backing = store.data().get(&owner).unwrap();
                assert_eq!(backing.value, value);
                assert_eq!((&**backing as *const Counter) as usize, address);
            }
            assert!(drive(stale.call_async(&mut store, ())).unwrap().0);
            assert_eq!(
                drive(close.call_async(&mut store, (owner,))).unwrap().0,
                value
            );
            assert!(drive(stale.call_async(&mut store, ())).unwrap().0);
            assert_eq!(*reads.lock().unwrap(), vec![(value, address); 3]);
            assert_eq!(attempts.load(Ordering::SeqCst), scope + 1);
            assert_eq!(drops.load(Ordering::SeqCst), scope + 1);
            store.gc(None).unwrap();
            assert!(store.data().is_empty());
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
                for name in [
                    "async-retirement-stats",
                    "async-retirement-stats-1",
                    "async-retirement-stats-2",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
        }
        println!(
            "standalone-sync-owned observed={observe} scopes=16 exact-u64-physical-identity=true old-moved-and-closed-aliases-rejected=48 canonical-drop-attempts=16 backing-drops=16 native-reads=48 native-slots<=1 observed-alloc-journal-driver-lease-roots=0-if-observed"
        );
    }
}

#[path = "support/standalone_owned_rust.rs"]
mod standalone_owned_rust;

#[path = "support/standalone_owned_cancel.rs"]
mod standalone_owned_cancel;

#[path = "support/standalone_owned_contexts.rs"]
mod standalone_owned_contexts;

#[path = "support/standalone_owned_completions.rs"]
mod standalone_owned_completions;

#[path = "support/standalone_owned_passive_cancel.rs"]
mod standalone_owned_passive_cancel;
