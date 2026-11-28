//! Distinct local defining instances share a schema, not a resource identity.
#![cfg(not(target_family = "wasm"))]
use std::sync::{Arc, Mutex, OnceLock};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, ResourceAny},
};

#[path = "support/local_resource_stats.rs"]
mod local_resource_stats;

const API: &str = r#"package test:local-export-contexts;
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
    add: func(delta: u64) -> u64;
    relay: static func(value: snapshot) -> snapshot;
    stale: static func() -> bool;
    dispose: static func(value: own<counter>);
  }
  record snapshot { owner: own<counter>, value: u64 }
}
world api {
  import observe: func(event: u32, which: u32, value: u64);
  export left: counters;
  export right: counters;
}
"#;
const SOURCE: &str = r#"(ns contexts.impl)
(def held-left (atom nil))
(def held-right (atom nil))
(defn remember [handle which]
  (reset! (if (= which 1) held-left held-right) handle))
(defn destroy [state] (probe/observe 2 (:which state) @(:value state)))
(defn make [path which value]
  (let [handle (suss.resource/create path {:which which :value (atom value)} destroy)]
    (remember handle which)
    (probe/observe 0 which value)
    handle))
(defn left-open [value] (make "left#counter" 1 value))
(defn right-open [value] (make "right#counter" 2 value))
(defn read [handle]
  (let [state (suss.resource/state handle) value @(:value state)]
    (remember handle (:which state))
    (probe/observe 1 (:which state) value)
    value))
(defn add [handle delta]
  (let [state (suss.resource/state handle) value (swap! (:value state) +' delta)]
    (remember handle (:which state))
    (probe/observe 1 (:which state) value)
    value))
(defn relay [snapshot]
  (let [handle (:owner snapshot) state (suss.resource/state handle)]
    (remember handle (:which state))
    (assoc snapshot :value (+' (:value snapshot) 7))))
(defn stale [cell] (try (suss.resource/state @cell) false (catch :default error true)))
(defn left-stale [] (stale held-left))
(defn right-stale [] (stale held-right))
(defn dispose [handle] (suss.resource/close! handle))
"#;

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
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
        Engine::new(&config).unwrap()
    })
}
fn options() -> AotOptions {
    AotOptions {
        imports: vec![("observe".into(), Symbol::namespaced("probe", "observe"))],
        exports: ["left", "right"]
            .into_iter()
            .flat_map(|side| {
                [
                    ("[constructor]counter", format!("{side}-open")),
                    ("[method]counter.read", "read".into()),
                    ("[method]counter.add", "add".into()),
                    ("[static]counter.relay", "relay".into()),
                    ("[static]counter.stale", format!("{side}-stale")),
                    ("[static]counter.dispose", "dispose".into()),
                ]
                .into_iter()
                .map(move |(member, source)| {
                    (
                        format!("{side}#{member}"),
                        Symbol::namespaced("contexts.impl", source),
                    )
                })
            })
            .collect(),
        ..Default::default()
    }
}
type Events = Arc<Mutex<Vec<(u32, u32, u64)>>>;
#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
struct Snapshot {
    owner: ResourceAny,
    value: u64,
}

#[test]
fn repeated_local_definitions_have_independent_types_state_and_destruction() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options()).unwrap();
    let bytes = local_resource_stats::instrument(&original);
    assert!(bytes.starts_with(&original));
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_EXPORT_CONTEXT_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("original.wasm"), &original).unwrap();
        std::fs::write(directory.join("observed.wasm"), &bytes).unwrap();
    }
    let engine = engine();
    let component = Component::new(engine, &bytes).unwrap();
    assert_eq!(
        component
            .component_type()
            .imports(engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["observe"]
    );
    let events = Events::default();
    let mut linker = Linker::new(engine);
    linker
        .root()
        .func_wrap(
            "observe",
            |mut cx: StoreContextMut<'_, Events>, (event, which, value): (u32, u32, u64)| {
                cx.data().lock().unwrap().push((event, which, value));
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    let mut store = Store::new(engine, events.clone());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let stats = instance
        .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
        .unwrap();
    let mut opens = Vec::new();
    let mut reads = Vec::new();
    let mut adds = Vec::new();
    let mut relays = Vec::new();
    let mut stale = Vec::new();
    let mut dispose = Vec::new();
    for side in ["left", "right"] {
        let interface = instance.get_export_index(&mut store, None, side).unwrap();
        let member = |store: &mut Store<Events>, name| {
            instance
                .get_export_index(store, Some(&interface), name)
                .unwrap()
        };
        let index = member(&mut store, "[constructor]counter");
        opens.push(
            instance
                .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
                .unwrap(),
        );
        let index = member(&mut store, "[method]counter.read");
        reads.push(
            instance
                .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
                .unwrap(),
        );
        let index = member(&mut store, "[method]counter.add");
        adds.push(
            instance
                .get_typed_func::<(ResourceAny, u64), (u64,)>(&mut store, index)
                .unwrap(),
        );
        let index = member(&mut store, "[static]counter.relay");
        relays.push(
            instance
                .get_typed_func::<(Snapshot,), (Snapshot,)>(&mut store, index)
                .unwrap(),
        );
        let index = member(&mut store, "[static]counter.stale");
        stale.push(
            instance
                .get_typed_func::<(), (bool,)>(&mut store, index)
                .unwrap(),
        );
        let index = member(&mut store, "[static]counter.dispose");
        dispose.push(
            instance
                .get_typed_func::<(ResourceAny,), ()>(&mut store, index)
                .unwrap(),
        );
    }
    let value = u64::MAX - 8;
    let left = opens[0].call(&mut store, (value,)).unwrap().0;
    let right = opens[1].call(&mut store, (value,)).unwrap().0;
    assert_ne!(left.ty(), right.ty());
    assert!(stale[0].call(&mut store, ()).unwrap().0);
    assert!(stale[1].call(&mut store, ()).unwrap().0);
    store.gc(None).unwrap();
    assert_eq!(reads[0].call(&mut store, (left,)).unwrap().0, value);
    assert_eq!(reads[1].call(&mut store, (right,)).unwrap().0, value);
    assert_eq!(adds[0].call(&mut store, (left, 1)).unwrap().0, value + 1);
    assert_eq!(reads[1].call(&mut store, (right,)).unwrap().0, value);
    let snapshot = relays[0]
        .call(
            &mut store,
            (Snapshot {
                owner: left,
                value: 2,
            },),
        )
        .unwrap()
        .0;
    assert_eq!(snapshot.value, 9);
    assert!(stale[0].call(&mut store, ()).unwrap().0);
    assert_eq!(
        reads[0].call(&mut store, (snapshot.owner,)).unwrap().0,
        value + 1
    );
    assert!(stale[0].call(&mut store, ()).unwrap().0);
    assert!(stale[1].call(&mut store, ()).unwrap().0);
    assert_eq!(stats.call(&mut store, ()).unwrap().0, (2 << 32) | 2);
    right.resource_drop(&mut store).unwrap();
    dispose[0].call(&mut store, (snapshot.owner,)).unwrap();
    assert_eq!(
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|(event, _, _)| *event == 2)
            .copied()
            .collect::<Vec<_>>(),
        [(2, 2, value), (2, 1, value + 1)]
    );
    store.gc(None).unwrap();
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);
}
