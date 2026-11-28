//! Repeated imports have independent resource types even with one WIT schema.
#![cfg(not(target_family = "wasm"))]
use std::{marker::PhantomData, sync::OnceLock};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};

const API: &str = r#"package test:resource-contexts@1.0.0;
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
    relay: static func(value: own<counter>, tag: u8) -> own<counter>;
  }
}
world api {
  import left: counters;
  import right: counters;
  export run: func(value: u64) -> tuple<u64, u64>;
  export retain: func(value: u64);
  export read-saved: func() -> tuple<u64, u64>;
  export close-saved: func() -> bool;
  export scoped: func(value: u64, fail: bool) -> result<u64, string>;
}
"#;
const SOURCE: &str = r#"(ns ctx.app)
(def saved (atom nil))
(defn rejected [f]
  (when-not (try (f) false (catch :default error true))
    (throw "invalid resource call succeeded")))
(defn run [value]
  (let [l (left/open value)
        r (right/open (+ value 1))]
    (rejected (fn [] (left/read r)))
    (rejected (fn [] (right/read l)))
    (rejected (fn [] (left/relay r 7)))
    (rejected (fn [] (right/relay l 7)))
    (rejected (fn [] (left/relay l 256)))
    (rejected (fn [] (right/relay r 256)))
    (let [l2 (left/relay l 7)
          r2 (right/relay r 7)]
      (rejected (fn [] (left/read l)))
      (rejected (fn [] (right/read r)))
      (let [values [(left/read l2) (right/read r2)]]
        (suss.resource/close! l2)
        (suss.resource/close! r2)
        (rejected (fn [] (left/read l2)))
        (rejected (fn [] (right/read r2)))
        values))))
(defn retain [value]
  (reset! saved [(left/open value) (right/open value)]) nil)
(defn read-saved []
  [(left/read (first @saved)) (right/read (second @saved))])
(defn close-saved []
  (suss.resource/close! (second @saved))
  (suss.resource/close! (first @saved))
  (rejected (fn [] (left/read (first @saved))))
  (rejected (fn [] (right/read (second @saved)))) true)
(defn scoped [value fail]
  (try
    [:ok (suss.resource/call-with-scope
      (fn []
        (left/open value)
        (right/open value)
        (if fail (throw "scope") value)))]
    (catch :default error [:err error])))
"#;
fn options() -> AotOptions {
    AotOptions {
        imports: ["left", "right"]
            .into_iter()
            .flat_map(|side| {
                [
                    ("[constructor]counter", "open"),
                    ("[method]counter.read", "read"),
                    ("[static]counter.relay", "relay"),
                ]
                .map(|(member, source)| {
                    (format!("{side}#{member}"), Symbol::namespaced(side, source))
                })
            })
            .collect(),
        exports: ["run", "retain", "read-saved", "close-saved", "scoped"]
            .map(|name| (name.into(), Symbol::namespaced("ctx.app", name)))
            .into(),
        ..Default::default()
    }
}
fn compile(source: &str, wit: &str, options: &AotOptions) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("app.sus");
    let wit_path = dir.path().join("api.wit");
    std::fs::write(&source_path, source).unwrap();
    std::fs::write(&wit_path, wit).unwrap();
    compile_file_with_options(&source_path, &wit_path, Some("api"), &[], options)
}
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stats {
    opened: u32,
    dropped: u32,
}
#[derive(Default)]
struct State {
    table: ResourceTable,
    stats: [Stats; 3],
    last_rep: [u32; 3],
    trace: Vec<(usize, &'static str)>,
}
trait Side: Send + Sync + 'static {
    const INDEX: usize;
}
struct Left;
struct Right;
struct Primary;
impl Side for Left {
    const INDEX: usize = 0;
}
impl Side for Right {
    const INDEX: usize = 1;
}
impl Side for Primary {
    const INDEX: usize = 2;
}
struct Counter<M: Side> {
    value: u64,
    side: PhantomData<M>,
}
fn provider<M: Side>(linker: &mut Linker<State>, name: &str) {
    let mut host = linker.instance(name).unwrap();
    host.resource(
        "counter",
        ResourceType::host::<Counter<M>>(),
        |mut cx: StoreContextMut<'_, State>, rep| {
            cx.data_mut()
                .table
                .delete(Resource::<Counter<M>>::new_own(rep))?;
            cx.data_mut().stats[M::INDEX].dropped += 1;
            cx.data_mut().trace.push((M::INDEX, "drop"));
            Ok(())
        },
    )
    .unwrap();
    host.func_wrap(
        "[constructor]counter",
        |mut cx: StoreContextMut<'_, State>, (value,): (u64,)| {
            let handle = cx.data_mut().table.push(Counter::<M> {
                value,
                side: PhantomData,
            })?;
            cx.data_mut().stats[M::INDEX].opened += 1;
            cx.data_mut().last_rep[M::INDEX] = handle.rep();
            cx.data_mut().trace.push((M::INDEX, "open"));
            Ok((handle,))
        },
    )
    .unwrap();
    host.func_wrap(
        "[method]counter.read",
        |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Counter<M>>,)| {
            assert!(!handle.owned());
            let value = cx.data().table.get(&handle)?.value;
            cx.data_mut().trace.push((M::INDEX, "read"));
            cx.gc(None)?;
            Ok((value,))
        },
    )
    .unwrap();
    host.func_wrap(
        "[static]counter.relay",
        |mut cx: StoreContextMut<'_, State>, (handle, tag): (Resource<Counter<M>>, u8)| {
            assert!(handle.owned());
            assert_eq!(tag, 7, "invalid later argument reached provider");
            assert_eq!(
                handle.rep(),
                cx.data().last_rep[M::INDEX],
                "physical resource identity changed"
            );
            cx.data().table.get(&handle)?;
            cx.data_mut().trace.push((M::INDEX, "relay"));
            Ok((handle,))
        },
    )
    .unwrap();
}
#[test]
fn repeated_resource_providers_keep_nominal_types_moves_and_destructors_separate() {
    let bytes = compile(SOURCE, API, &options()).unwrap();
    if let Some(path) = std::env::var_os("SUSS_WIT_CONTEXT_ARTIFACT") {
        std::fs::write(path, &bytes).unwrap();
    }
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(
        component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
    let mut linker = Linker::new(engine());
    provider::<Left>(&mut linker, "left");
    provider::<Right>(&mut linker, "right");
    let mut store = Store::new(engine(), State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let run = instance
        .get_typed_func::<(u64,), ((u64, u64),)>(&mut store, "run")
        .unwrap();
    let retain = instance
        .get_typed_func::<(u64,), ()>(&mut store, "retain")
        .unwrap();
    let read_saved = instance
        .get_typed_func::<(), ((u64, u64),)>(&mut store, "read-saved")
        .unwrap();
    let close_saved = instance
        .get_typed_func::<(), (bool,)>(&mut store, "close-saved")
        .unwrap();
    let scoped = instance
        .get_typed_func::<(u64, bool), (Result<u64, String>,)>(&mut store, "scoped")
        .unwrap();
    for value in [0, 9_007_199_254_740_993, u64::MAX - 1] {
        store.set_fuel(100_000_000).unwrap();
        let before = store.data().trace.len();
        assert_eq!(
            run.call(&mut store, (value,)).unwrap().0,
            (value, value + 1)
        );
        assert_eq!(
            &store.data().trace[before..],
            &[
                (0, "open"),
                (1, "open"),
                (0, "relay"),
                (1, "relay"),
                (0, "read"),
                (1, "read"),
                (0, "drop"),
                (1, "drop")
            ]
        );
        assert!(store.data().table.is_empty());
    }
    retain.call(&mut store, (u64::MAX,)).unwrap();
    store.gc(None).unwrap();
    assert_eq!(
        read_saved.call(&mut store, ()).unwrap().0,
        (u64::MAX, u64::MAX)
    );
    assert!(close_saved.call(&mut store, ()).unwrap().0);
    assert!(store.data().table.is_empty());
    let before_stats = store.data().stats;
    let before_trace = store.data().trace.len();
    for i in 0..10_000 {
        store.set_fuel(100_000_000).unwrap();
        // The independent 2/3 cycles exercise every payload on both outcomes.
        let fail = i % 2 == 0;
        let value = [0, 9_007_199_254_740_993, u64::MAX][i % 3];
        assert_eq!(
            scoped.call(&mut store, (value, fail)).unwrap().0,
            if fail { Err("scope".into()) } else { Ok(value) }
        );
        assert!(
            store.data().table.is_empty(),
            "scope {i} leaked a physical resource"
        );
        if i % 1000 == 0 {
            store.gc(None).unwrap();
        }
    }
    for side in 0..2 {
        assert_eq!(
            store.data().stats[side].opened,
            before_stats[side].opened + 10_000
        );
        assert_eq!(
            store.data().stats[side].dropped,
            before_stats[side].dropped + 10_000
        );
    }
    for scope in store.data().trace[before_trace..].chunks_exact(4) {
        assert_eq!(scope, [(0, "open"), (1, "open"), (1, "drop"), (0, "drop")]);
    }
    println!(
        "PASS independent provider types/physical identities, before-effects rejections, exact u64, GC retention and10000 normal/exceptional scopes with distinct destructors and zero live resources"
    );
}

#[test]
fn ambiguous_resource_member_exports_reject_before_source_macros() {
    let wit = API.split("world api").next().unwrap().to_owned()
        + "world api { import left: counters; import right: counters; export api: counters; }";
    let source = "(ns ctx.app) (defmacro effect [] (throw :macro-ran)) (defn run [] (effect))";
    let error = compile(source, &wit, &options()).unwrap_err();
    assert!(error.contains("ambiguous"), "{error}");
    assert!(!error.contains("macro-ran"), "{error}");
}

#[test]
fn canonical_dependencies_and_exported_owners_keep_the_canonical_provider_identity() {
    let wit = API.split("world api").next().unwrap().to_owned()
        + r#"
interface view {
  use counters.{counter};
  inspect: func(value: borrow<counter>) -> u64;
}
world api {
  import counters;
  import left: counters;
  import right: counters;
  import view;
  use counters.{counter};
  export check: func(value: u64) -> u64;
  export roundtrip: func(value: own<counter>) -> own<counter>;
  export dispose: func(value: own<counter>);
}"#;
    let source = SOURCE.to_owned()
        + r#"
(defn check [value]
  (let [l (left/open value)
        r (right/open value)
        c (canonical/open value)]
    (rejected (fn [] (view/inspect l)))
    (rejected (fn [] (view/inspect r)))
    (let [result (view/inspect c)]
      (suss.resource/close! c)
      (suss.resource/close! r)
      (suss.resource/close! l)
      result)))
(defn roundtrip [value]
  (view/inspect value)
  (canonical/relay value 7))
(defn dispose [value] (suss.resource/close! value))
"#;
    let mut options = options();
    options.imports.extend(
        [
            (
                "test:resource-contexts/counters@1.0.0#[constructor]counter",
                "canonical/open",
            ),
            (
                "test:resource-contexts/counters@1.0.0#[method]counter.read",
                "canonical/read",
            ),
            (
                "test:resource-contexts/counters@1.0.0#[static]counter.relay",
                "canonical/relay",
            ),
            ("test:resource-contexts/view@1.0.0#inspect", "view/inspect"),
        ]
        .map(|(path, source)| (path.into(), Symbol::parse(source))),
    );
    options.exports = ["check", "roundtrip", "dispose"]
        .map(|name| (name.into(), Symbol::namespaced("ctx.app", name)))
        .into();
    let bytes = compile(&source, &wit, &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    let mut names = component
        .component_type()
        .imports(engine())
        .map(|(name, _)| name.to_owned())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "left",
            "right",
            "test:resource-contexts/counters@1.0.0",
            "test:resource-contexts/view@1.0.0"
        ]
    );
    let mut linker = Linker::new(engine());
    provider::<Left>(&mut linker, "left");
    provider::<Right>(&mut linker, "right");
    provider::<Primary>(&mut linker, "test:resource-contexts/counters@1.0.0");
    linker
        .instance("test:resource-contexts/view@1.0.0")
        .unwrap()
        .func_wrap(
            "inspect",
            |mut cx: StoreContextMut<'_, State>, (handle,): (Resource<Counter<Primary>>,)| {
                assert!(!handle.owned());
                let value = cx.data().table.get(&handle)?.value;
                cx.data_mut().trace.push((2, "view"));
                cx.gc(None)?;
                Ok((value,))
            },
        )
        .unwrap();
    let mut store = Store::new(engine(), State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let check = instance
        .get_typed_func::<(u64,), (u64,)>(&mut store, "check")
        .unwrap();
    assert_eq!(check.call(&mut store, (u64::MAX,)).unwrap().0, u64::MAX);
    assert_eq!(
        store.data().trace,
        [
            (0, "open"),
            (1, "open"),
            (2, "open"),
            (2, "view"),
            (2, "drop"),
            (1, "drop"),
            (0, "drop")
        ]
    );
    assert!(store.data().table.is_empty());
    let handle = store
        .data_mut()
        .table
        .push(Counter::<Primary> {
            value: u64::MAX,
            side: PhantomData,
        })
        .unwrap();
    let rep = handle.rep();
    store.data_mut().stats[2].opened += 1;
    store.data_mut().last_rep[2] = rep;
    let roundtrip = instance
        .get_typed_func::<(Resource<Counter<Primary>>,), (Resource<Counter<Primary>>,)>(
            &mut store,
            "roundtrip",
        )
        .unwrap();
    let returned = roundtrip.call(&mut store, (handle,)).unwrap().0;
    assert_eq!(returned.rep(), rep);
    store.gc(None).unwrap();
    let dispose = instance
        .get_typed_func::<(Resource<Counter<Primary>>,), ()>(&mut store, "dispose")
        .unwrap();
    dispose.call(&mut store, (returned,)).unwrap();
    assert!(store.data().table.is_empty());
    assert!(
        store
            .data()
            .stats
            .iter()
            .all(|stats| stats.opened == stats.dropped)
    );
}

#[test]
fn repeated_resource_only_interfaces_install_distinct_types_without_function_mappings() {
    let wit = "package test:only-contexts; interface counters { resource counter; } world api { import left: counters; import right: counters; export run: func() -> u64; }";
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("ctx.app", "run"))],
        ..Default::default()
    };
    let bytes = compile("(ns ctx.app) (defn run [] 42)", wit, &options).unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(
        component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
    let mut linker = Linker::new(engine());
    provider::<Left>(&mut linker, "left");
    provider::<Right>(&mut linker, "right");
    let mut store = Store::new(engine(), State::default());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "run")
            .unwrap()
            .call(&mut store, ())
            .unwrap()
            .0,
        42
    );
    assert!(store.data().trace.is_empty());
    assert!(store.data().table.is_empty());
}
