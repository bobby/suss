//! A resource owned by Suss must retain its source state until explicit destruction.
#![cfg(not(target_family = "wasm"))]
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, ResourceAny},
};

const API: &str = r#"package test:local-resources@1.0.0;
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
    relay: static func(value: own<counter>) -> own<counter>;
    dispose: static func(value: own<counter>);
    stale: static func() -> bool;
  }
}
world api {
  import dropped: func(value: u64);
  export api: counters;
}
"#;
const SOURCE: &str = r#"(ns local.impl)
(def retained (atom nil))
(defn destroy [state] (probe/dropped (:value state)))
(defn make [value]
  (let [handle (suss.resource/create "api#counter" {:value value} destroy)]
    (reset! retained handle)
    handle))
(defn read [handle]
  (reset! retained handle)
  (:value (suss.resource/state handle)))
(defn relay [handle] (reset! retained handle) handle)
(defn dispose [handle] (suss.resource/close! handle))
(defn stale []
  (try (suss.resource/state @retained) false (catch :default error true)))
"#;

#[test]
fn source_backing_state_survives_external_ownership_gc_and_host_drop() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: vec![("dropped".into(), Symbol::namespaced("probe", "dropped"))],
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("[static]counter.relay", "relay"),
            ("[static]counter.dispose", "dispose"),
            ("[static]counter.stale", "stale"),
        ]
        .into_iter()
        .map(|(path, source)| {
            (
                format!("api#{path}"),
                Symbol::namespaced("local.impl", source),
            )
        })
        .collect(),
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_ARTIFACT") {
        std::fs::write(path, &bytes).unwrap();
    }
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .gc_heap_initial_size(8 * 1024 * 1024)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_function_references(true)
        .wasm_component_model(true)
        .wasm_component_model_implements(true)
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
        ["dropped"]
    );
    assert_eq!(
        component
            .component_type()
            .exports(&engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["api"]
    );
    let mut linker = Linker::new(&engine);
    linker
        .root()
        .func_wrap(
            "dropped",
            |mut cx: StoreContextMut<'_, Vec<u64>>, (value,): (u64,)| {
                cx.data_mut().push(value);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Vec::<u64>::new());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let api = instance.get_export_index(&mut store, None, "api").unwrap();
    let member = |store: &mut Store<Vec<u64>>, name| {
        instance.get_export_index(store, Some(&api), name).unwrap()
    };
    let index = member(&mut store, "[constructor]counter");
    let make = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[method]counter.read");
    let read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.relay");
    let relay = instance
        .get_typed_func::<(ResourceAny,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.dispose");
    let dispose = instance
        .get_typed_func::<(ResourceAny,), ()>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.stale");
    let stale = instance
        .get_typed_func::<(), (bool,)>(&mut store, index)
        .unwrap();
    let first = make.call(&mut store, (9_007_199_254_740_993,)).unwrap().0;
    let second = make.call(&mut store, (u64::MAX,)).unwrap().0;
    assert!(first.owned() && second.owned());
    assert_eq!(first.ty(), second.ty());
    assert!(
        stale.call(&mut store, ()).unwrap().0,
        "constructor owner alias must move"
    );
    store.gc(None).unwrap();
    assert_eq!(
        read.call(&mut store, (first,)).unwrap().0,
        9_007_199_254_740_993
    );
    assert!(
        stale.call(&mut store, ()).unwrap().0,
        "method borrow must expire"
    );
    assert_eq!(read.call(&mut store, (second,)).unwrap().0, u64::MAX);
    let first = relay.call(&mut store, (first,)).unwrap().0;
    assert!(
        stale.call(&mut store, ()).unwrap().0,
        "relay owner alias must move"
    );
    assert_eq!(
        read.call(&mut store, (first,)).unwrap().0,
        9_007_199_254_740_993
    );
    assert!(store.data().is_empty());
    second.resource_drop(&mut store).unwrap();
    assert_eq!(store.data(), &[u64::MAX]);
    dispose.call(&mut store, (first,)).unwrap();
    assert_eq!(store.data(), &[u64::MAX, 9_007_199_254_740_993]);
    store.gc(None).unwrap();
    assert_eq!(
        store.data().len(),
        2,
        "GC must not perform duplicate destruction"
    );
}
