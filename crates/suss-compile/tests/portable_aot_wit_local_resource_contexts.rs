//! Distinct local defining instances share a schema, not a resource identity.
#![cfg(not(target_family = "wasm"))]
use std::sync::{Arc, Mutex, OnceLock};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, ResourceAny},
};

#[path = "support/canonical_stats.rs"]
mod canonical_stats;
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
    scoped: static func(value:u64, fail:bool) -> result<u64,string>;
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
(defn scoped [value fail]
  (try
    (suss.resource/call-with-scope
      (fn []
        (let [a (left-open value) b (right-open (+' value 1))
              total (+' (read a) (read b))]
          (if fail (throw "scope-body") [:ok total]))))
    (catch :default error
      (if (= error "scope-body") [:err "scope-body"] (throw error)))))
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
                    ("[static]counter.scoped", "scoped".into()),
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
    let bytes = canonical_stats::instrument(&local_resource_stats::instrument(&original));
    assert!(bytes.starts_with(&original));
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_EXPORT_CONTEXT_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("original.wasm"), &original).unwrap();
        std::fs::write(directory.join("observed.wasm"), &bytes).unwrap();
    }
    identity("original", &original);
    identity("observed", &bytes);
    for (bytes, observed) in [(&original, false), (&bytes, true)] {
        exercise_instances(bytes, observed);
    }
}

fn identity(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_EXPORT_CONTEXT_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(format!("{name}.wasm")), bytes).unwrap();
    }
}
fn exercise_instances(bytes: &[u8], observed: bool) {
    let engine = engine();
    let component = Component::new(engine, bytes).unwrap();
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
    let stats = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
            .unwrap()
    });
    let canonical = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
            .unwrap()
    });
    let mut opens = Vec::new();
    let mut reads = Vec::new();
    let mut adds = Vec::new();
    let mut relays = Vec::new();
    let mut stale = Vec::new();
    let mut dispose = Vec::new();
    let mut scopes = Vec::new();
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
    for side in ["left", "right"] {
        let interface = instance.get_export_index(&mut store, None, side).unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&interface), "[static]counter.scoped")
            .unwrap();
        scopes.push(
            instance
                .get_typed_func::<(u64, bool), (Result<u64, String>,)>(&mut store, index)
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
    if let Some(stats) = stats {
        assert_eq!(stats.call(&mut store, ()).unwrap().0, (2 << 32) | 2);
    }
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
    if let Some(stats) = stats {
        assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);
    }
    assert!(stale[0].call(&mut store, ()).unwrap().0);
    assert!(stale[1].call(&mut store, ()).unwrap().0);
    events.lock().unwrap().clear();
    let values = [0, 9_007_199_254_740_993, u64::MAX / 2 - 1];
    for index in 0..10_000 {
        store.set_fuel(100_000_000).unwrap();
        let value = values[index % values.len()];
        let fail = index % 2 == 1;
        let result = scopes[index % scopes.len()]
            .call(&mut store, (value, fail))
            .unwrap()
            .0;
        assert_eq!(
            result,
            if fail {
                Err("scope-body".into())
            } else {
                Ok(value * 2 + 1)
            },
            "scope {index}"
        );
        assert_eq!(
            *events.lock().unwrap(),
            [
                (0, 1, value),
                (0, 2, value + 1),
                (1, 1, value),
                (1, 2, value + 1),
                (2, 2, value + 1),
                (2, 1, value)
            ],
            "scope {index}"
        );
        events.lock().unwrap().clear();
        assert!(stale[0].call(&mut store, ()).unwrap().0);
        assert!(stale[1].call(&mut store, ()).unwrap().0);
        if let Some(stats) = stats {
            assert_eq!(
                stats.call(&mut store, ()).unwrap().0,
                2,
                "roots/slots at {index}"
            );
        }
        if let Some(canonical) = canonical {
            assert_eq!(
                canonical.call(&mut store, ()).unwrap().0,
                0,
                "canonical live blocks/bytes at {index}"
            );
        }
        if index % 127 == 0 {
            store.gc(None).unwrap();
        }
    }
    drop(store);
    // A host-lowering mismatch can leave its instance unenterable. Retire this
    // separate Store immediately and inspect only its independent effect trace.
    let effects = Events::default();
    let mut bad_store = Store::new(engine, effects.clone());
    bad_store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut bad_store, &component).unwrap();
    let right = instance
        .get_export_index(&mut bad_store, None, "right")
        .unwrap();
    let index = instance
        .get_export_index(&mut bad_store, Some(&right), "[constructor]counter")
        .unwrap();
    let open = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut bad_store, index)
        .unwrap();
    let owner = open.call(&mut bad_store, (42,)).unwrap().0;
    assert_eq!(*effects.lock().unwrap(), [(0, 2, 42)]);
    let left = instance
        .get_export_index(&mut bad_store, None, "left")
        .unwrap();
    let index = instance
        .get_export_index(&mut bad_store, Some(&left), "[method]counter.read")
        .unwrap();
    let read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut bad_store, index)
        .unwrap();
    let error = read.call(&mut bad_store, (owner,)).unwrap_err();
    assert!(
        error.downcast_ref::<wasmtime::Trap>().is_none(),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("mismatched resource types"),
        "{error:#}"
    );
    drop(bad_store);
    assert_eq!(*effects.lock().unwrap(), [(0, 2, 42)]);
}

fn compile(source_text: &str, wit_text: &str, options: &AotOptions) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    compile_file_with_options(&source, &wit, Some("api"), &[], options).unwrap()
}

#[test]
fn canonical_export_dependencies_keep_the_canonical_owner_alongside_named_definitions() {
    let wit = r#"package test:export-dependencies;
interface counters { resource counter { constructor(value:u64); read:func()->u64; } }
interface consumers { use counters.{counter}; read:func(value:borrow<counter>)->u64; }
world api { export left:counters; export counters; export right:counters; export consumers; }
"#;
    let source = r#"(ns app)
(defn make [path value] (suss.resource/create path {:value value} (fn [state] nil)))
(defn left [value] (make "left#counter" value))
(defn right [value] (make "right#counter" value))
(defn canonical [value] (make "test:export-dependencies/counters#counter" value))
(defn read [handle] (:value (suss.resource/state handle)))
"#;
    let options = AotOptions {
        exports: [
            ("left#[constructor]counter", "left"),
            ("left#[method]counter.read", "read"),
            ("right#[constructor]counter", "right"),
            ("right#[method]counter.read", "read"),
            (
                "test:export-dependencies/counters#[constructor]counter",
                "canonical",
            ),
            (
                "test:export-dependencies/counters#[method]counter.read",
                "read",
            ),
            ("test:export-dependencies/consumers#read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| (path.into(), Symbol::namespaced("app", name)))
        .collect(),
        ..Default::default()
    };
    let original = compile(source, wit, &options);
    let bytes = local_resource_stats::instrument(&original);
    identity("canonical-original-validated", &original);
    identity("canonical-observed", &bytes);
    let engine = engine();
    let component = Component::new(engine, &bytes).unwrap();
    assert_eq!(component.component_type().imports(engine).count(), 0);
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let stats = instance
        .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
        .unwrap();
    let mut owners = Vec::new();
    let mut reads = Vec::new();
    for name in ["left", "right", "test:export-dependencies/counters"] {
        let interface = instance.get_export_index(&mut store, None, name).unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&interface), "[constructor]counter")
            .unwrap();
        let make = instance
            .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
            .unwrap();
        owners.push(make.call(&mut store, (u64::MAX,)).unwrap().0);
        let index = instance
            .get_export_index(&mut store, Some(&interface), "[method]counter.read")
            .unwrap();
        reads.push(
            instance
                .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
                .unwrap(),
        );
    }
    for i in 0..owners.len() {
        for j in 0..i {
            assert_ne!(owners[i].ty(), owners[j].ty());
        }
    }
    let consumer = instance
        .get_export_index(&mut store, None, "test:export-dependencies/consumers")
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&consumer), "read")
        .unwrap();
    let read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
        .unwrap();
    for _ in 0..3 {
        store.gc(None).unwrap();
        for (owner, read) in owners.iter().zip(&reads) {
            assert_eq!(read.call(&mut store, (*owner,)).unwrap().0, u64::MAX);
        }
        assert_eq!(read.call(&mut store, (owners[2],)).unwrap().0, u64::MAX);
    }
    assert_eq!(stats.call(&mut store, ()).unwrap().0, (3 << 32) | 3);
    for owner in owners {
        owner.resource_drop(&mut store).unwrap();
    }
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 3);
}

#[test]
fn resource_only_export_contexts_need_no_member_mappings() {
    let wit = "package test:only-local-contexts; interface values { resource item; } world api { export left:values; export right:values; export run:func(value:u64)->u64; }";
    let source = r#"(ns app)
(defn run [value]
  (suss.resource/call-with-scope
    (fn []
      (let [a (suss.resource/create "left#item" value (fn [state] nil))
            b (suss.resource/create "right#item" (+' value 1) (fn [state] nil))]
        (+' (suss.resource/state a) (suss.resource/state b))))))"#;
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        ..Default::default()
    };
    let bytes = compile(source, wit, &options);
    identity("resource-only", &bytes);
    let engine = engine();
    let component = Component::new(engine, &bytes).unwrap();
    assert_eq!(component.component_type().imports(engine).count(), 0);
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let mut types = Vec::new();
    for name in ["left", "right"] {
        let interface = instance.get_export_index(&mut store, None, name).unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&interface), "item")
            .unwrap();
        types.push(instance.get_resource(&mut store, index).unwrap());
    }
    assert_ne!(types[0], types[1]);
    let run = instance
        .get_typed_func::<(u64,), (u64,)>(&mut store, "run")
        .unwrap();
    for value in [0, 9_007_199_254_740_993, u64::MAX / 2 - 1] {
        assert_eq!(run.call(&mut store, (value,)).unwrap().0, value * 2 + 1);
        store.gc(None).unwrap();
    }
}

#[test]
fn local_contexts_preserve_imported_reexport_identity_and_backing_owners() {
    use wasmtime::component::{Resource, ResourceTable, ResourceType};
    let wit = r#"package test:mixed-export-contexts;
interface external { resource fd { constructor(value:u64); read:func()->u64; relay:static func(value:own<fd>)->own<fd>; } }
interface counters { use external.{fd}; resource counter { constructor(value:u64); read:func()->u64; } }
world api { import external; export external; export left:counters; export right:counters; }
"#;
    let source = r#"(ns app)
(defn destroy [state] (suss.resource/close! state))
(defn left [value] (suss.resource/create "left#counter" (host/open value) destroy))
(defn right [value] (suss.resource/create "right#counter" (host/open value) destroy))
(defn read [handle] (host/read (suss.resource/state handle)))
(defn external-open [value] (host/open value))
(defn external-read [handle] (host/read handle))
(defn external-relay [handle] (host/relay handle))
"#;
    let options = AotOptions {
        imports: [
            ("[constructor]fd", "open"),
            ("[method]fd.read", "read"),
            ("[static]fd.relay", "relay"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("test:mixed-export-contexts/external#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        exports: [
            ("left#[constructor]counter", "left"),
            ("left#[method]counter.read", "read"),
            ("right#[constructor]counter", "right"),
            ("right#[method]counter.read", "read"),
            (
                "test:mixed-export-contexts/external#[constructor]fd",
                "external-open",
            ),
            (
                "test:mixed-export-contexts/external#[method]fd.read",
                "external-read",
            ),
            (
                "test:mixed-export-contexts/external#[static]fd.relay",
                "external-relay",
            ),
        ]
        .into_iter()
        .map(|(path, name)| (path.into(), Symbol::namespaced("app", name)))
        .collect(),
        ..Default::default()
    };
    let original = compile(source, wit, &options);
    let bytes = local_resource_stats::instrument(&original);
    identity("mixed-original-validated", &original);
    identity("mixed-observed", &bytes);
    struct Entry(u64);
    #[derive(Default)]
    struct State {
        table: ResourceTable,
        reads: Vec<(u32, u64)>,
        drops: Vec<u64>,
    }
    let engine = engine();
    let component = Component::new(engine, &bytes).unwrap();
    assert_eq!(
        component
            .component_type()
            .imports(engine)
            .map(|(n, _)| n)
            .collect::<Vec<_>>(),
        ["test:mixed-export-contexts/external"]
    );
    let mut linker = Linker::new(engine);
    let mut provider = linker
        .instance("test:mixed-export-contexts/external")
        .unwrap();
    provider
        .resource(
            "fd",
            ResourceType::host::<Entry>(),
            |mut cx: StoreContextMut<'_, State>, rep| {
                let entry = cx
                    .data_mut()
                    .table
                    .delete(Resource::<Entry>::new_own(rep))?;
                cx.data_mut().drops.push(entry.0);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[constructor]fd",
            |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
                Ok((cx.data_mut().table.push(Entry(value))?,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]fd.read",
            |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Entry>,)| {
                assert!(!handle.owned());
                let value = cx.data().table.get(&handle)?.0;
                cx.data_mut().reads.push((handle.rep(), value));
                Ok((value,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[static]fd.relay",
            |_: StoreContextMut<'_, State>, (handle,): (Resource<Entry>,)| Ok((handle,)),
        )
        .unwrap();
    let mut store = Store::new(engine, State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let stats = instance
        .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
        .unwrap();
    let mut owners = Vec::new();
    let mut reads = Vec::new();
    for (name, ty, value) in [
        ("left", "counter", u64::MAX),
        ("right", "counter", 9_007_199_254_740_993),
        ("test:mixed-export-contexts/external", "fd", 42),
    ] {
        let interface = instance.get_export_index(&mut store, None, name).unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&interface), &format!("[constructor]{ty}"))
            .unwrap();
        let make = instance
            .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
            .unwrap();
        owners.push(make.call(&mut store, (value,)).unwrap().0);
        let index = instance
            .get_export_index(&mut store, Some(&interface), &format!("[method]{ty}.read"))
            .unwrap();
        reads.push(
            instance
                .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
                .unwrap(),
        );
    }
    assert_ne!(owners[0].ty(), owners[1].ty());
    assert_eq!(owners[2].ty(), ResourceType::host::<Entry>());
    let interface = instance
        .get_export_index(&mut store, None, "test:mixed-export-contexts/external")
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&interface), "[static]fd.relay")
        .unwrap();
    let relay = instance
        .get_typed_func::<(ResourceAny,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let values = [u64::MAX, 9_007_199_254_740_993, 42];
    let mut physical = None;
    for _ in 0..3 {
        store.gc(None).unwrap();
        store.data_mut().reads.clear();
        for ((owner, read), value) in owners.iter().zip(&reads).zip(values) {
            assert_eq!(read.call(&mut store, (*owner,)).unwrap().0, value);
        }
        let trace = store.data().reads.clone();
        if let Some(expected) = &physical {
            assert_eq!(&trace, expected);
        } else {
            physical = Some(trace);
        }
        owners[2] = relay.call(&mut store, (owners[2],)).unwrap().0;
        assert_eq!(owners[2].ty(), ResourceType::host::<Entry>());
    }
    assert_eq!(stats.call(&mut store, ()).unwrap().0, (2 << 32) | 2);
    for owner in owners.into_iter().rev() {
        owner.resource_drop(&mut store).unwrap();
    }
    assert!(store.data().table.is_empty());
    assert_eq!(store.data().drops, [42, values[1], values[0]]);
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);
}
