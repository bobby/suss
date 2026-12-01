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

fn engine() -> &'static Engine {
    static ENGINE: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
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
fn identity(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
}

fn options() -> AotOptions {
    AotOptions {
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
    }
}

#[test]
fn source_backing_state_survives_external_ownership_gc_and_host_drop() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = options();
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_ARTIFACT") {
        std::fs::write(path, &bytes).unwrap();
    }
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let engine = engine();
    identity("simple", &bytes);
    let component = Component::new(engine, &bytes).unwrap();
    assert_eq!(
        component
            .component_type()
            .imports(engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["dropped"]
    );
    assert_eq!(
        component
            .component_type()
            .exports(engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["api"]
    );
    let mut linker = Linker::new(engine);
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
    let mut store = Store::new(engine, Vec::<u64>::new());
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

#[path = "support/canonical_stats.rs"]
mod canonical_stats;
#[path = "support/local_resource_stats.rs"]
mod local_resource_stats;

#[test]
fn source_resource_scopes_reuse_backing_roots_on_success_and_language_errors() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    let api = API.replace(
        "stale: static func() -> bool;",
        r#"stale: static func() -> bool;
        scoped: static func(value: u64, fail: bool) -> result<u64, string>;
        guards: static func() -> u32;
        reject-close: func() -> bool;
    "#,
    );
    let source_text = format!(
        "{SOURCE}\n{}",
        r#"
(defn scoped [value fail]
  (try
    (suss.resource/call-with-scope
      (fn []
        (let [first (make value) second (make (+ value 1))]
          (if fail (throw "scope-body") [:ok (+' (read first) (read second))]))))
    (catch :default error
      (if (= error "scope-body") [:err "scope-body"] (throw error)))))
(defn reject-close [handle]
  (try (suss.resource/close! handle) false (catch :default error true)))
(defn guards []
  (let [rejected (fn [body] (try (body) 0 (catch :default error 1)))
        escaped (suss.resource/call-with-scope (fn [] (make 0)))]
    (+ (rejected (fn [] (suss.resource/state 42)))
       (rejected (fn [] (suss.resource/state {:value 42})))
       (rejected (fn [] (suss.resource/close! 42)))
       (rejected (fn [] (suss.resource/create "unknown#counter" nil destroy)))
       (rejected (fn [] (suss.resource/create 0 nil destroy)))
       (rejected (fn [] (suss.resource/create "api#counter" nil 42)))
       (rejected (fn [] (suss.resource/create "api#counter" nil)))
       (rejected (fn [] (suss.resource/state escaped))))))
"#
    );
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, api).unwrap();
    let mut options = options();
    for (path, source) in [
        ("[static]counter.scoped", "scoped"),
        ("[static]counter.guards", "guards"),
        ("[method]counter.reject-close", "reject-close"),
    ] {
        options.exports.push((
            format!("api#{path}"),
            Symbol::namespaced("local.impl", source),
        ));
    }
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = canonical_stats::instrument(&local_resource_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_STRESS_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("original.wasm"), &original).unwrap();
        std::fs::write(directory.join("observed.wasm"), &observed).unwrap();
    }
    let engine = engine();
    for (instrumented, bytes) in [(false, original), (true, observed)] {
        identity(
            if instrumented {
                "scope-observed"
            } else {
                "scope-original"
            },
            &bytes,
        );
        let component = Component::new(engine, bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine)
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["dropped"]
        );
        let mut linker = Linker::new(engine);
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
        let mut store = Store::new(engine, Vec::<u64>::new());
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
        let index = member(&mut store, "[static]counter.scoped");
        let scoped = instance
            .get_typed_func::<(u64, bool), (Result<u64, String>,)>(&mut store, index)
            .unwrap();
        let index = member(&mut store, "[static]counter.guards");
        let guards = instance
            .get_typed_func::<(), (u32,)>(&mut store, index)
            .unwrap();
        let index = member(&mut store, "[static]counter.stale");
        let stale = instance
            .get_typed_func::<(), (bool,)>(&mut store, index)
            .unwrap();
        let index = member(&mut store, "[method]counter.reject-close");
        let reject_close = instance
            .get_typed_func::<(ResourceAny,), (bool,)>(&mut store, index)
            .unwrap();
        let stats = instrumented.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
                .unwrap()
        });
        let canonical = instrumented.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        assert_eq!(guards.call(&mut store, ()).unwrap().0, 8);
        assert_eq!(store.data(), &[0]);
        if let Some(stats) = stats {
            assert_eq!(stats.call(&mut store, ()).unwrap().0, 1);
        }
        let mut handles = Vec::new();
        for value in 0..40 {
            handles.push(
                make.call(&mut store, (9_007_199_254_740_993 + value,))
                    .unwrap()
                    .0,
            );
        }
        if let Some(stats) = stats {
            assert_eq!(stats.call(&mut store, ()).unwrap().0, (40 << 32) | 40);
        }
        store.gc(None).unwrap();
        for index in (0..40).rev() {
            assert_eq!(
                read.call(&mut store, (handles[index],)).unwrap().0,
                9_007_199_254_740_993 + index as u64
            );
            assert!(reject_close.call(&mut store, (handles[index],)).unwrap().0);
            assert!(stale.call(&mut store, ()).unwrap().0);
        }
        assert_eq!(store.data(), &[0]);
        for index in (0..40).step_by(2).chain((1..40).step_by(2)) {
            handles[index].resource_drop(&mut store).unwrap();
            assert_eq!(
                *store.data().last().unwrap(),
                9_007_199_254_740_993 + index as u64
            );
        }
        if let Some(stats) = stats {
            assert_eq!(stats.call(&mut store, ()).unwrap().0, 40);
        }
        let values = [0, 9_007_199_254_740_993, u64::MAX / 2 - 1];
        for index in 0..10_000 {
            store.set_fuel(100_000_000).unwrap();
            let value = values[index % values.len()];
            let fail = index % 2 == 1;
            let previous = store.data().len();
            let result = scoped
                .call(&mut store, (value, fail))
                .unwrap_or_else(|error| {
                    panic!("scope {index}, value={value}, fail={fail}: {error:#}")
                })
                .0;
            assert_eq!(
                result,
                if fail {
                    Err("scope-body".into())
                } else {
                    Ok(value * 2 + 1)
                }
            );
            assert_eq!(
                &store.data()[previous..],
                &[value + 1, value],
                "reverse destructor order at {index}"
            );
            assert!(stale.call(&mut store, ()).unwrap().0);
            if let Some(stats) = stats {
                assert_eq!(
                    stats.call(&mut store, ()).unwrap().0,
                    40,
                    "live roots/slots at {index}"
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
        assert_eq!(store.data().len(), 20_041);
        store.gc(None).unwrap();
        if let Some(stats) = stats {
            assert_eq!(stats.call(&mut store, ()).unwrap().0, 40);
        }
        if let Some(canonical) = canonical {
            assert_eq!(canonical.call(&mut store, ()).unwrap().0, 0);
        }
    }
}

#[test]
fn distinct_local_resources_explicitly_destroy_imported_backing_owners() {
    use wasmtime::component::{Resource, ResourceTable, ResourceType};
    const API: &str = r#"package test:local-backed-owners;
interface storage {
  resource entry {
    constructor(value: u64);
    read: func() -> u64;
    relay: static func(value: own<entry>) -> own<entry>;
  }
}
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
    relay: static func(value: own<counter>) -> own<counter>;
    guards: static func() -> u32;
    scoped: static func(value: u64, fail: bool) -> result<u64, string>;
  }
}
interface tickets { resource ticket { constructor(value: u64); read: func() -> u64; } }
world api {
  import storage;
  import dropped: func(value: u64);
  export api: counters;
  export other: tickets;
  export startup: func() -> u64;
}"#;
    const SOURCE: &str = r#"(ns local.impl)
(defn destroy [state]
  (suss.resource/close! (:owner state))
  (probe/dropped (:value state)))
(defn make [value]
  (suss.resource/create "api#counter" {:value value :owner (host/open value)} destroy))
(defn ticket [value]
  (suss.resource/create "other#ticket" {:value value :owner (host/open value)} destroy))
(defn read [handle] (host/read (:owner (suss.resource/state handle))))
(defn relay [handle] handle)
(defn guards []
  (suss.resource/call-with-scope
    (fn []
      (let [a (make 22) b (ticket 22)
            rejected (fn [body] (try (body) 0 (catch :default error 1)))
            count (+ (rejected (fn [] (host/read a)))
                     (rejected (fn [] (host/read b)))
                     (rejected (fn [] (host/relay a)))
                     (rejected (fn [] (host/relay b))))]
        (if (and (= (read a) 22) (= (read b) 22)) count (throw "lost-owner"))))))
(defn scoped [value fail]
  (try
    (suss.resource/call-with-scope
      (fn []
        (let [a (make value) b (ticket (+ value 1))]
          (if fail (throw "scope-body") [:ok (+' (read a) (read b))]))))
    (catch :default error
      (if (= error "scope-body") [:err "scope-body"] (throw error)))))
(def startup (suss.resource/call-with-scope (fn [] (read (make 7)))))
(defn startup-value [] startup)
"#;
    #[derive(Default)]
    struct State {
        table: ResourceTable,
        opened: u32,
        dropped: u32,
        reads: Vec<(u32, u64)>,
        relays: u32,
        source_drops: Vec<u64>,
        read_effects: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    struct Entry(u64);
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [
            (
                "test:local-backed-owners/storage#[constructor]entry",
                "host",
                "open",
            ),
            (
                "test:local-backed-owners/storage#[method]entry.read",
                "host",
                "read",
            ),
            (
                "test:local-backed-owners/storage#[static]entry.relay",
                "host",
                "relay",
            ),
            ("dropped", "probe", "dropped"),
        ]
        .into_iter()
        .map(|(path, ns, source)| (path.into(), Symbol::namespaced(ns, source)))
        .collect(),
        exports: [
            ("api#[constructor]counter", "make"),
            ("api#[method]counter.read", "read"),
            ("api#[static]counter.relay", "relay"),
            ("api#[static]counter.guards", "guards"),
            ("api#[static]counter.scoped", "scoped"),
            ("other#[constructor]ticket", "ticket"),
            ("other#[method]ticket.read", "read"),
            ("startup", "startup-value"),
        ]
        .into_iter()
        .map(|(path, source)| (path.into(), Symbol::namespaced("local.impl", source)))
        .collect(),
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let bytes = local_resource_stats::instrument(&original);
    assert!(bytes.starts_with(&original));
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_BACKING_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("original.wasm"), &original).unwrap();
        std::fs::write(directory.join("observed.wasm"), &bytes).unwrap();
    }
    let engine = engine();
    identity("backing-original-validated", &original);
    identity("backing-observed", &bytes);
    let component = Component::new(engine, &bytes).unwrap();
    let mut imports = component
        .component_type()
        .imports(engine)
        .map(|(name, _)| name.to_owned())
        .collect::<Vec<_>>();
    imports.sort();
    assert_eq!(imports, ["dropped", "test:local-backed-owners/storage"]);
    let mut linker = Linker::new(engine);
    let mut storage = linker.instance("test:local-backed-owners/storage").unwrap();
    storage
        .resource(
            "entry",
            ResourceType::host::<Entry>(),
            |mut cx: StoreContextMut<'_, State>, rep| {
                cx.data_mut()
                    .table
                    .delete(Resource::<Entry>::new_own(rep))?;
                cx.data_mut().dropped += 1;
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[constructor]entry",
            |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
                let handle = cx.data_mut().table.push(Entry(value))?;
                cx.data_mut().opened += 1;
                Ok((handle,))
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[method]entry.read",
            |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Entry>,)| {
                assert!(!handle.owned());
                let value = cx.data().table.get(&handle)?.0;
                cx.data()
                    .read_effects
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                cx.data_mut().reads.push((handle.rep(), value));
                Ok((value,))
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[static]entry.relay",
            |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Entry>,)| {
                cx.data_mut().relays += 1;
                Ok((handle,))
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "dropped",
            |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
                cx.data_mut().source_drops.push(value);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    let mut store = Store::new(engine, State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let startup = instance
        .get_typed_func::<(), (u64,)>(&mut store, "startup")
        .unwrap();
    assert_eq!(startup.call(&mut store, ()).unwrap().0, 7);
    assert_eq!((store.data().opened, store.data().dropped), (1, 1));
    assert!(store.data().table.is_empty());
    let stats = instance
        .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
        .unwrap();
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 1);
    let api = instance.get_export_index(&mut store, None, "api").unwrap();
    let other = instance
        .get_export_index(&mut store, None, "other")
        .unwrap();
    let member = |store: &mut Store<State>, parent, name| {
        instance
            .get_export_index(store, Some(parent), name)
            .unwrap()
    };
    let index = member(&mut store, &api, "[constructor]counter");
    let make = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, &api, "[method]counter.read");
    let read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, &api, "[static]counter.relay");
    let relay = instance
        .get_typed_func::<(ResourceAny,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, &api, "[static]counter.guards");
    let guards = instance
        .get_typed_func::<(), (u32,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, &other, "[constructor]ticket");
    let make_ticket = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, &other, "[method]ticket.read");
    let read_ticket = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
        .unwrap();
    assert_eq!(guards.call(&mut store, ()).unwrap().0, 4);
    assert_eq!(store.data().relays, 0);
    assert_eq!(
        store
            .data()
            .reads
            .iter()
            .map(|(_, value)| *value)
            .collect::<Vec<_>>(),
        [7, 22, 22]
    );
    assert_eq!((store.data().opened, store.data().dropped), (3, 3));
    assert!(store.data().table.is_empty());
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);
    let counter = make.call(&mut store, (u64::MAX,)).unwrap().0;
    let ticket = make_ticket
        .call(&mut store, (9_007_199_254_740_993,))
        .unwrap()
        .0;
    assert_ne!(counter.ty(), ticket.ty());
    store.gc(None).unwrap();
    assert_eq!(read.call(&mut store, (counter,)).unwrap().0, u64::MAX);
    let rep = store.data().reads.last().unwrap().0;
    assert_eq!(
        read_ticket.call(&mut store, (ticket,)).unwrap().0,
        9_007_199_254_740_993
    );
    assert_eq!(stats.call(&mut store, ()).unwrap().0, (2 << 32) | 2);
    let counter = relay.call(&mut store, (counter,)).unwrap().0;
    assert_eq!(read.call(&mut store, (counter,)).unwrap().0, u64::MAX);
    assert_eq!(
        store.data().reads.last().unwrap().0,
        rep,
        "own roundtrip preserves imported backing identity"
    );
    assert_eq!(
        read_ticket.call(&mut store, (ticket,)).unwrap().0,
        9_007_199_254_740_993
    );
    ticket.resource_drop(&mut store).unwrap();
    counter.resource_drop(&mut store).unwrap();
    assert!(store.data().table.is_empty());
    assert_eq!((store.data().opened, store.data().dropped), (5, 5));
    assert_eq!(
        store.data().source_drops,
        [7, 22, 22, 9_007_199_254_740_993, u64::MAX]
    );
    store.gc(None).unwrap();
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);

    let index = member(&mut store, &api, "[static]counter.scoped");
    let scoped = instance
        .get_typed_func::<(u64, bool), (Result<u64, String>,)>(&mut store, index)
        .unwrap();
    let values = [0, 9_007_199_254_740_993, u64::MAX / 2 - 1];
    for index in 0..10_000 {
        store.set_fuel(100_000_000).unwrap();
        let value = values[index % values.len()];
        let fail = index % 2 == 1;
        let previous = store.data().source_drops.len();
        assert_eq!(
            scoped.call(&mut store, (value, fail)).unwrap().0,
            if fail {
                Err("scope-body".into())
            } else {
                Ok(value * 2 + 1)
            }
        );
        assert_eq!(&store.data().source_drops[previous..], &[value + 1, value]);
        assert!(
            store.data().table.is_empty(),
            "imported backing owners at {index}"
        );
        assert_eq!(store.data().opened, store.data().dropped);
        assert_eq!(
            stats.call(&mut store, ()).unwrap().0,
            2,
            "backing roots/slots at {index}"
        );
    }
    assert_eq!(
        (store.data().opened, store.data().dropped),
        (20_005, 20_005)
    );
    assert_eq!(store.data().source_drops.len(), 20_005);
    drop(store);

    // Pinned ResourceAny lowering leaves the instance unenterable even when
    // type mismatch is returned as a host error rather than a Trap variant.
    // Retire the failed Store immediately; only the independent effect probe
    // is read afterwards. No recovery or post-error destructor claim is made.
    let mut bad_store = Store::new(engine, State::default());
    bad_store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut bad_store, &component).unwrap();
    let api = instance
        .get_export_index(&mut bad_store, None, "api")
        .unwrap();
    let other = instance
        .get_export_index(&mut bad_store, None, "other")
        .unwrap();
    let index = instance
        .get_export_index(&mut bad_store, Some(&other), "[constructor]ticket")
        .unwrap();
    let make = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut bad_store, index)
        .unwrap();
    let ticket = make.call(&mut bad_store, (42,)).unwrap().0;
    let index = instance
        .get_export_index(&mut bad_store, Some(&api), "[method]counter.read")
        .unwrap();
    let read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut bad_store, index)
        .unwrap();
    let effects = bad_store.data().read_effects.clone();
    let before = effects.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        before, 1,
        "the independent effect probe must observe startup read"
    );
    let error = read.call(&mut bad_store, (ticket,)).unwrap_err();
    assert!(
        error.downcast_ref::<wasmtime::Trap>().is_none(),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("mismatched resource types"),
        "{error:#}"
    );
    drop(bad_store);
    assert_eq!(effects.load(std::sync::atomic::Ordering::SeqCst), before);
}

#[test]
fn local_resource_capabilities_preserve_macro_isolation_and_pure_import_shape() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &source,
        "(ns app) (defmacro effect [] (throw \"macro-ran\")) (defn run [] (effect))",
    )
    .unwrap();
    for (schema, member) in [
        (
            "interface values { resource item { wait: async func(); } } world api { export api: values; }",
            "[method]item.wait",
        ),
        (
            "interface values { resource item { wait: static async func(); } } world api { export api: values; }",
            "[static]item.wait",
        ),
    ] {
        std::fs::write(&wit, format!("package test:local-guards; {schema}")).unwrap();
        let error =
            compile_file_with_options(&source, &wit, Some("api"), &[], &AotOptions::default())
                .unwrap_err();
        assert!(
            error.contains(
                "Async export mapping does not name the selected callable path exactly once"
            ),
            "{schema}: {error}"
        );
        assert!(
            !error.contains("compiled macro invocation"),
            "premature Macro effect: {error}"
        );
        // Complete selections of these supported local members reach user Macro.
        let options = AotOptions {
            exports: vec![(format!("api#{member}"), Symbol::namespaced("app", "run"))],
            ..Default::default()
        };
        let error =
            compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap_err();
        assert!(
            error.contains("compiled macro invocation"),
            "supported local member did not reach Macro: {error}"
        );
        println!(
            "local-selection member={member} missing-mapping-before-Macro=true complete-mapping-reached-Macro=true"
        );
    }
    std::fs::write(&wit, "package test:local-pure; interface counters { resource counter { constructor(value: u64); } } world api { export api: counters; }").unwrap();
    let options = AotOptions {
        exports: vec![(
            "api#[constructor]counter".into(),
            Symbol::namespaced("app", "make"),
        )],
        ..Default::default()
    };
    for expression in [
        "(suss.resource/create \"api#counter\" nil (fn [state] nil))",
        "(suss.resource/state nil)",
    ] {
        std::fs::write(
            &source,
            format!("(ns app) (defmacro effect [] {expression}) (defn make [value] (effect))"),
        )
        .unwrap();
        let error =
            compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap_err();
        assert!(
            error.contains("Macro") || error.contains("macro"),
            "{error}"
        );
    }
    std::fs::write(&source, "(ns app) (defmacro made [] '(suss.resource/create \"api#counter\" nil (fn [state] nil))) (defn make [value] (made))").unwrap();
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_PURE_ARTIFACT") {
        std::fs::write(path, &bytes).unwrap();
    }
    let engine = engine();
    identity("pure", &bytes);
    let component = Component::new(engine, bytes).unwrap();
    assert_eq!(component.component_type().imports(engine).count(), 0);
    assert_eq!(
        component
            .component_type()
            .exports(engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["api"]
    );
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let api = instance.get_export_index(&mut store, None, "api").unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&api), "[constructor]counter")
        .unwrap();
    let make = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let owner = make.call(&mut store, (u64::MAX,)).unwrap().0;
    assert!(owner.owned());
    store.gc(None).unwrap();
    owner.resource_drop(&mut store).unwrap();
    store.gc(None).unwrap();
}

#[test]
fn local_resource_consumers_share_nominal_identity_across_export_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:local-consumers;
interface counters { resource counter { constructor(value:u64); read:func()->u64; } }
interface consumers { use counters.{counter}; read:func(value:borrow<counter>)->u64; }
world api { export counters; export left:consumers; export right:consumers; }
"#,
    )
    .unwrap();
    std::fs::write(&source, r#"(ns app)
(defn make [value] (suss.resource/create "test:local-consumers/counters#counter" {:value value} (fn [state] nil)))
(defn read [handle] (:value (suss.resource/state handle)))
"#).unwrap();
    let options = AotOptions {
        exports: [
            ("test:local-consumers/counters#[constructor]counter", "make"),
            ("test:local-consumers/counters#[method]counter.read", "read"),
            ("left#read", "read"),
            ("right#read", "read"),
        ]
        .into_iter()
        .map(|(path, source)| (path.into(), Symbol::namespaced("app", source)))
        .collect(),
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let engine = engine();
    let unmodified = Component::new(engine, &original).unwrap();
    assert_eq!(unmodified.component_type().imports(engine).count(), 0);
    let mut names = unmodified
        .component_type()
        .exports(engine)
        .map(|(name, _)| name.to_owned())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, ["left", "right", "test:local-consumers/counters"]);
    let bytes = local_resource_stats::instrument(&original);
    assert!(bytes.starts_with(&original));
    identity("consumer-original-validated", &original);
    identity("consumer-observed", &bytes);
    if let Some(path) = std::env::var_os("SUSS_WIT_LOCAL_RESOURCE_CONSUMER_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("original.wasm"), &original).unwrap();
        std::fs::write(directory.join("observed.wasm"), &bytes).unwrap();
    }
    let component = Component::new(engine, &bytes).unwrap();
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let counters = instance
        .get_export_index(&mut store, None, "test:local-consumers/counters")
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&counters), "[constructor]counter")
        .unwrap();
    let make = instance
        .get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index)
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&counters), "[method]counter.read")
        .unwrap();
    let owner_read = instance
        .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
        .unwrap();
    let mut reads = vec![owner_read];
    for name in ["left", "right"] {
        let consumer = instance.get_export_index(&mut store, None, name).unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&consumer), "read")
            .unwrap();
        reads.push(
            instance
                .get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index)
                .unwrap(),
        );
    }
    let stats = instance
        .get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
        .unwrap();
    let values = [9_007_199_254_740_993, u64::MAX];
    let owners = values.map(|value| make.call(&mut store, (value,)).unwrap().0);
    assert_eq!(stats.call(&mut store, ()).unwrap().0, (2 << 32) | 2);
    for _ in 0..3 {
        store.gc(None).unwrap();
        for (owner, value) in owners.iter().zip(values) {
            for read in &reads {
                assert_eq!(read.call(&mut store, (*owner,)).unwrap().0, value);
            }
        }
    }
    for owner in owners {
        owner.resource_drop(&mut store).unwrap();
    }
    store.gc(None).unwrap();
    assert_eq!(stats.call(&mut store, ()).unwrap().0, 2);
}
