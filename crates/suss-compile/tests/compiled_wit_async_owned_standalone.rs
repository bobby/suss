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
        .get_typed_func::<(Resource<Box<Counter>>,), (Resource<Box<Counter>>,)>(&mut store, "relay")
        .unwrap();
    let nested = instance
        .get_typed_func::<(Packet,), (Result<Packet, String>,)>(&mut store, "nested")
        .unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    for scope in 0..16usize {
        store.set_fuel(100_000_000).unwrap();
        let value = [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope % 5];
        let owner = Box::new(Counter {
            value,
            drops: drops.clone(),
        });
        let address = (&*owner as *const Counter) as usize;
        let handle = store.data_mut().push(owner).unwrap();
        let returned = drive(relay.call_async(&mut store, (handle,))).unwrap().0;
        {
            let owner = store.data().get(&returned).unwrap();
            assert_eq!(owner.value, value);
            assert_eq!((&**owner as *const Counter) as usize, address);
        }
        let info = (value.wrapping_add(17), format!("standalone-λ𝄞-{scope}"));
        let reply = drive(nested.call_async(
            &mut store,
            (Some(vec![Parcel {
                owner: returned,
                info: info.clone(),
            }]),),
        ))
        .unwrap()
        .0
        .unwrap()
        .unwrap();
        assert_eq!(reply.len(), 1);
        let parcel = reply.into_iter().next().unwrap();
        assert_eq!(parcel.info, info);
        let owner = store.data_mut().delete(parcel.owner).unwrap();
        assert_eq!(owner.value, value);
        assert_eq!((&*owner as *const Counter) as usize, address);
        drop(owner);
        store.gc(None).unwrap();
        assert!(store.data().is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), scope + 1);
    }
    println!(
        "standalone-owned scopes=16 physical-identity=true exact-u64-unicode=true caller-drops=16 native-table-empty=true"
    );
}
