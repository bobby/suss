//! Source implementations of resource interface members preserve imported identity.
#![cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};

const API: &str = r#"package test:resource-exports@1.0.0;
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
    checked: func(fail: bool) -> result<u64, string>;
    echo: static func(value: u64) -> u64;
    stale: static func() -> bool;
    dispose: static func(value: own<counter>) -> bool;
    relay: static func(value: snapshot) -> snapshot;
  }
  record snapshot { value: u64, owner: own<counter> }
}
world api {
  import raw: counters;
  export api: counters;
  export mirror: counters;
  export answer: func() -> u32;
}
"#;
const SOURCE: &str = r#"(ns resource.impl)
(def retained (atom nil))
(defn make [value]
  (let [handle (provider/open (+ value 1))]
    (reset! retained handle)
    handle))
(defn read [handle]
  (reset! retained handle)
  (+ 100 (provider/read handle)))
(defn echo [value] (provider/echo (+ value 3)))
(defn checked [handle fail]
  (reset! retained handle)
  (try
    (if fail (throw :checked) [:ok (provider/read handle)])
    (catch :default error
      (if (= error :checked) [:err "checked"] (throw error)))))
(defn stale []
  (try (provider/read @retained) false (catch :default error true)))
(defn dispose [handle] (suss.resource/close! handle) true)
(defn relay [snapshot]
  (reset! retained (:owner snapshot))
  (assoc snapshot :value (+ (:value snapshot) 7)))
(defn answer [] 42)
"#;
fn options() -> AotOptions {
    let members = [
        ("[constructor]counter", "open", "make"),
        ("[method]counter.read", "read", "read"),
        ("[method]counter.checked", "checked", "checked"),
        ("[static]counter.echo", "echo", "echo"),
        ("[static]counter.stale", "stale", "stale"),
        ("[static]counter.dispose", "dispose", "dispose"),
        ("[static]counter.relay", "relay", "relay"),
    ];
    AotOptions {
        imports: members
            .iter()
            .map(|(member, source, _)| {
                (
                    format!("raw#{member}"),
                    Symbol::namespaced("provider", *source),
                )
            })
            .collect(),
        exports: members
            .iter()
            .flat_map(|(member, _, source)| {
                ["api", "mirror"].map(|interface| {
                    (
                        format!("{interface}#{member}"),
                        Symbol::namespaced("resource.impl", *source),
                    )
                })
            })
            .chain(std::iter::once((
                "answer".into(),
                Symbol::namespaced("resource.impl", "answer"),
            )))
            .collect(),
        ..Default::default()
    }
}
#[derive(Default)]
struct State {
    table: ResourceTable,
    opened: u32,
    dropped: u32,
    last_rep: u32,
    trace: Vec<&'static str>,
}
struct Counter {
    value: u64,
}
#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
struct Snapshot {
    value: u64,
    owner: Resource<Counter>,
}

#[test]
fn source_resource_members_reexport_imported_nominal_identity_and_lifetimes() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options()).unwrap();
    if let Some(path) = std::env::var_os("SUSS_WIT_MEMBER_ARTIFACT") {
        std::fs::write(path, &bytes).unwrap();
        println!(
            "artifact=resource-member-exports bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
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
        ["raw"]
    );
    assert_eq!(
        component
            .component_type()
            .exports(&engine)
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["answer", "api", "mirror"]
    );
    let mut linker = Linker::new(&engine);
    let mut raw = linker.instance("raw").unwrap();
    raw.resource(
        "counter",
        ResourceType::host::<Counter>(),
        |mut cx: StoreContextMut<'_, State>, rep| {
            cx.data_mut()
                .table
                .delete(Resource::<Counter>::new_own(rep))?;
            cx.data_mut().dropped += 1;
            cx.data_mut().trace.push("drop");
            cx.gc(None)?;
            Ok(())
        },
    )
    .unwrap();
    raw.func_wrap(
        "[static]counter.relay",
        |_cx: StoreContextMut<'_, State>,
         (_value,): (Snapshot,)|
         -> wasmtime::Result<(Snapshot,)> {
            panic!("the resource-bearing record must use the source implementation")
        },
    )
    .unwrap();
    raw.func_wrap(
        "[constructor]counter",
        |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
            let handle = cx.data_mut().table.push(Counter { value })?;
            cx.data_mut().last_rep = handle.rep();
            cx.data_mut().opened += 1;
            cx.data_mut().trace.push("open");
            Ok((handle,))
        },
    )
    .unwrap();
    raw.func_wrap(
        "[method]counter.read",
        |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Counter>,)| {
            assert!(!handle.owned());
            let value = cx.data().table.get(&handle)?.value;
            cx.data_mut().trace.push("read");
            Ok((value,))
        },
    )
    .unwrap();
    raw.func_wrap(
        "[static]counter.echo",
        |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
            cx.data_mut().trace.push("echo");
            Ok((value,))
        },
    )
    .unwrap();
    raw.func_wrap(
        "[static]counter.stale",
        |_cx: StoreContextMut<'_, State>, (): ()| -> wasmtime::Result<(bool,)> {
            panic!("the exported source implementation must run")
        },
    )
    .unwrap();
    raw.func_wrap(
        "[static]counter.dispose",
        |_cx: StoreContextMut<'_, State>,
         (_handle,): (Resource<Counter>,)|
         -> wasmtime::Result<(bool,)> {
            panic!("source close must use the one owning destructor")
        },
    )
    .unwrap();
    raw.func_wrap(
        "[method]counter.checked",
        |_cx: StoreContextMut<'_, State>,
         (_handle, _fail): (Resource<Counter>, bool)|
         -> wasmtime::Result<(Result<u64, String>,)> {
            panic!("the result-returning source method must run")
        },
    )
    .unwrap();
    let mut store = Store::new(&engine, State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let api = instance.get_export_index(&mut store, None, "api").unwrap();
    let member = |store: &mut Store<State>, name| {
        instance.get_export_index(store, Some(&api), name).unwrap()
    };
    let index = member(&mut store, "[constructor]counter");
    let make = instance
        .get_typed_func::<(u64,), (Resource<Counter>,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[method]counter.read");
    let read = instance
        .get_typed_func::<(Resource<Counter>,), (u64,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[method]counter.checked");
    let checked = instance
        .get_typed_func::<(Resource<Counter>, bool), (Result<u64, String>,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.echo");
    let echo = instance
        .get_typed_func::<(u64,), (u64,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.stale");
    let stale = instance
        .get_typed_func::<(), (bool,)>(&mut store, index)
        .unwrap();
    let index = member(&mut store, "[static]counter.dispose");
    let dispose = instance
        .get_typed_func::<(Resource<Counter>,), (bool,)>(&mut store, index)
        .unwrap();
    let mirror = instance
        .get_export_index(&mut store, None, "mirror")
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&mirror), "[static]counter.relay")
        .unwrap();
    let relay = instance
        .get_typed_func::<(Snapshot,), (Snapshot,)>(&mut store, index)
        .unwrap();
    let answer = instance
        .get_typed_func::<(), (u32,)>(&mut store, "answer")
        .unwrap();
    assert_eq!(answer.call(&mut store, ()).unwrap().0, 42);
    for value in [0, 9_007_199_254_740_993, u64::MAX - 101] {
        store.set_fuel(100_000_000).unwrap();
        let handle = make.call(&mut store, (value,)).unwrap().0;
        let rep = handle.rep();
        assert_eq!(rep, store.data().last_rep);
        assert_eq!(
            store
                .data()
                .table
                .get(&Resource::<Counter>::new_borrow(rep))
                .unwrap()
                .value,
            value + 1
        );
        store.gc(None).unwrap();
        assert!(
            stale.call(&mut store, ()).unwrap().0,
            "constructor owner escaped handoff"
        );
        for _ in 0..2 {
            assert_eq!(
                read.call(&mut store, (Resource::<Counter>::new_borrow(rep),))
                    .unwrap()
                    .0,
                value + 101
            );
            store.gc(None).unwrap();
            assert!(
                stale.call(&mut store, ()).unwrap().0,
                "method borrow escaped call"
            );
        }
        for fail in [true, false] {
            assert_eq!(
                checked
                    .call(&mut store, (Resource::<Counter>::new_borrow(rep), fail))
                    .unwrap()
                    .0,
                if fail {
                    Err("checked".into())
                } else {
                    Ok(value + 1)
                }
            );
            store.gc(None).unwrap();
            assert!(
                stale.call(&mut store, ()).unwrap().0,
                "result/error method borrow escaped call"
            );
        }
        assert_eq!(echo.call(&mut store, (u64::MAX - 3,)).unwrap().0, u64::MAX);
        let relayed = relay
            .call(
                &mut store,
                (Snapshot {
                    value,
                    owner: handle,
                },),
            )
            .unwrap()
            .0;
        assert_eq!(relayed.value, value + 7);
        assert_eq!(relayed.owner.rep(), rep);
        store.gc(None).unwrap();
        assert!(
            stale.call(&mut store, ()).unwrap().0,
            "nested owner escaped handoff"
        );
        assert!(dispose.call(&mut store, (relayed.owner,)).unwrap().0);
        assert!(
            store
                .data()
                .table
                .get(&Resource::<Counter>::new_borrow(rep))
                .is_err()
        );
        assert_eq!(store.data().opened, store.data().dropped);
    }
    assert_eq!(
        store.data().trace,
        ["open", "read", "read", "read", "echo", "drop"].repeat(3)
    );
    println!(
        "PASS exact selected imports/exports, two resource-member scopes, resource-bearing record retyping, physical Rust identity, moves, expired borrows, caught errors, exact u64 and single destructor"
    );
}

#[test]
fn resource_export_capability_guards_precede_supported_macro_effects() {
    println!(
        "resource-export-guard compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &source,
        "(ns resource.impl) (defmacro effect [] (throw :macro-executed)) (effect)",
    )
    .unwrap();
    for (label, schema, export, expected, macro_witness) in [
        (
            "local async method without selected async imports",
            "package test:resource-export-guards; interface counters { resource counter { wait: async func(); } } world api { export api: counters; export mirror: counters; }",
            "api#[method]counter.wait",
            "Portable AOT resource function adapters remain unimplemented",
            false,
        ),
        (
            "supported incoming async borrow",
            "package test:resource-export-guards; interface counters { resource counter; } world api { import counters; use counters.{counter}; export run: async func(value: borrow<counter>); }",
            "run",
            "Compiled macro expansion failed during compiled macro invocation",
            true,
        ),
    ] {
        std::fs::write(&wit, schema).unwrap();
        let error = compile_file_with_options(
            &source,
            &wit,
            Some("api"),
            &[],
            &AotOptions {
                exports: vec![(
                    export.into(),
                    Symbol::namespaced("resource.impl", "missing"),
                )],
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.contains(expected), "{label}: {error}");
        // The local method still rejects before Source effects. Incoming
        // asynchronous borrows now have a lifetime adapter, so the unchanged
        // throwing Macro is a positive witness that the schema was admitted.
        assert_eq!(
            error.contains("Compiled macro expansion failed"),
            macro_witness
        );
        println!(
            "resource-export-phase label={label:?} positive-Macro-witness={macro_witness} runtime-execution=false diagnostic={error}"
        );
    }
}
