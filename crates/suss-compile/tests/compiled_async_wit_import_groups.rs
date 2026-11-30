//! Execute multiple distinct async import functions through public file AOT.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store,
    component::{Component, Linker, Val},
};
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_map(true)
            .wasm_component_model_fixed_length_lists(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .wasm_backtrace(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
struct WakeThread(std::thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "canonical data transfer stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(2));
            }
        }
    }
}

const WIT: &str = "package test:async-import-group; world api { import step: async func(value:u64)->u64; import label: async func(value:string)->string; export run: async func(value:u64,text:string)->tuple<u64,string>; }";
const SOURCE: &str = r#"(ns host)
(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) initialized))
(defn replace-label [] (set! host/label nil))
(def step-guarded
 (try (do (set! host/step nil) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def label-guarded
 (try (do (replace-label) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def step-var-guarded
 (try (do (alter-var-root #'host/step (fn [_] nil)) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def label-var-guarded
 (try (do (alter-var-root #'host/label (fn [_] nil)) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(defn run [value text]
 (future
  (if (and (== marker 1) (== initialized 1)) nil (throw "initializer replay"))
  (if (and step-guarded label-guarded step-var-guarded label-var-guarded) nil (throw "mapped initializer replacement accepted"))
  (with-redefs [host/step nil host/label nil]
   (if (and (nil? host/step) (nil? host/label)) nil (throw "invocation rebinding failed")))
  (let [number (host/step value) label (host/label text)]
    (conj [(await number)] (await label)))))"#;

#[derive(Default)]
struct Order {
    starts: AtomicUsize,
    label_first: AtomicBool,
    preferred_done: AtomicBool,
    waiters: Mutex<Vec<Waker>>,
    finished: Mutex<Vec<bool>>,
    drops: AtomicUsize,
    collections: AtomicUsize,
}
impl Order {
    fn wake(&self) {
        for waker in self.waiters.lock().unwrap().drain(..) {
            waker.wake();
        }
    }
}
struct Operation(Arc<Order>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.0.drops.fetch_add(1, Ordering::SeqCst);
    }
}
async fn ready(order: &Order, label: bool) {
    let mut first = true;
    std::future::poll_fn(|cx| {
        let preferred = label == order.label_first.load(Ordering::SeqCst);
        if first {
            first = false;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        if order.starts.load(Ordering::SeqCst) != 2
            || (!preferred && !order.preferred_done.load(Ordering::SeqCst))
        {
            order.waiters.lock().unwrap().push(cx.waker().clone());
            return Poll::Pending;
        }
        Poll::Ready(())
    })
    .await;
}
fn finish(order: &Order, label: bool) {
    order.finished.lock().unwrap().push(label);
    if label == order.label_first.load(Ordering::SeqCst) {
        order.preferred_done.store(true, Ordering::SeqCst);
        order.wake();
    }
}

fn execute_pair(case: &str, selected_wit: &str, step_path: &str, label_path: &str, extra: &[&str]) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, selected_wit).unwrap();
    let mut options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: step_path.into(),
                source: Symbol::namespaced("host", "step"),
            },
            AsyncImportMapping {
                wit_name: label_path.into(),
                source: Symbol::namespaced("host", "label"),
            },
        ],
        ..Default::default()
    };
    for (index, path) in extra.iter().enumerate() {
        options.async_imports.push(AsyncImportMapping {
            wit_name: (*path).into(),
            source: Symbol::namespaced("unused", &format!("operation{index}")),
        });
    }
    // Mapping order is configuration order, not WIT declaration/alias order.
    options.async_imports.reverse();
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("{case}-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_GROUP_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        let mut required = [step_path, label_path]
            .into_iter()
            .chain(extra.iter().copied())
            .map(|path| {
                path.split_once('#')
                    .map_or(path, |(instance, _)| instance)
                    .to_owned()
            })
            .collect::<Vec<_>>();
        required.sort();
        required.dedup();
        assert_eq!(names, required);
        let component_type = component.component_type();
        let mut exports = component_type
            .exports(engine())
            .map(|(name, item)| {
                assert!(matches!(
                    item.ty,
                    wasmtime::component::types::ComponentItem::ComponentFunc(_)
                ));
                name.to_owned()
            })
            .collect::<Vec<_>>();
        exports.sort();
        assert_eq!(
            exports,
            if kind == "observed" {
                vec![
                    "async-ownership-stats",
                    "async-retirement-stats",
                    "canonical-stats",
                    "run",
                ]
            } else {
                vec!["run"]
            }
        );
        if case == "external-metadata" {
            let metadata = component_type
                .imports(engine())
                .find(|(name, _)| *name == "wire")
                .unwrap()
                .1;
            assert_eq!(metadata.external_id, Some("urn:suss:group:wire"));
            assert_eq!(
                metadata.implements,
                Some("test:async-import-group/operations@1.0.0")
            );
            let wasmtime::component::types::ComponentItem::ComponentInstance(provider) =
                metadata.ty
            else {
                panic!("selected interface")
            };
            let ids = provider
                .exports(engine())
                .map(|(name, item)| (name.to_owned(), item.external_id.map(str::to_owned)))
                .collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(
                ids,
                std::collections::BTreeMap::from([
                    ("step".into(), Some("urn:suss:group:step".into())),
                    ("label".into(), Some("urn:suss:group:label".into()))
                ])
            );
            assert_eq!(
                component_type
                    .exports(engine())
                    .find(|(name, _)| *name == "run")
                    .unwrap()
                    .1
                    .external_id,
                Some("urn:suss:group:run")
            );
        }

        let order = Arc::new(Order::default());
        let expected = Arc::new(Mutex::new(None::<(u64, String)>));
        let mut linker = Linker::new(engine());
        let (state, input) = (order.clone(), expected.clone());
        let mut provider = if let Some((instance, _)) = step_path.split_once('#') {
            linker.instance(instance).unwrap()
        } else {
            linker.root()
        };
        provider
            .func_new_concurrent(
                step_path
                    .split_once('#')
                    .map_or(step_path, |(_, name)| name),
                move |accessor, _, params, results| {
                    let (number, _) = input.lock().unwrap().clone().unwrap();
                    assert_eq!(params, &[Val::U64(number)]);
                    state.starts.fetch_add(1, Ordering::SeqCst);
                    state.wake();
                    let operation = Operation(state.clone());
                    let state = state.clone();
                    Box::pin(async move {
                        let _operation = operation;
                        ready(&state, false).await;
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        state.collections.fetch_add(1, Ordering::SeqCst);
                        results[0] = Val::U64(number + 1);
                        finish(&state, false);
                        Ok(())
                    })
                },
            )
            .unwrap();
        let (state, input) = (order.clone(), expected.clone());
        let mut provider = if let Some((instance, _)) = label_path.split_once('#') {
            linker.instance(instance).unwrap()
        } else {
            linker.root()
        };
        provider
            .func_new_concurrent(
                label_path
                    .split_once('#')
                    .map_or(label_path, |(_, name)| name),
                move |accessor, _, params, results| {
                    let (_, text) = input.lock().unwrap().clone().unwrap();
                    assert_eq!(params, &[Val::String(text.clone())]);
                    state.starts.fetch_add(1, Ordering::SeqCst);
                    state.wake();
                    let operation = Operation(state.clone());
                    let state = state.clone();
                    Box::pin(async move {
                        let _operation = operation;
                        ready(&state, true).await;
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        state.collections.fetch_add(1, Ordering::SeqCst);
                        results[0] = Val::String(format!("{text}|label"));
                        finish(&state, true);
                        Ok(())
                    })
                },
            )
            .unwrap();
        for path in extra {
            let mut binding = if let Some((instance, _)) = path.split_once('#') {
                linker.instance(instance).unwrap()
            } else {
                linker.root()
            };
            binding
                .func_new_concurrent(
                    path.split_once('#').map_or(*path, |(_, name)| name),
                    |_, _, _, _| panic!("uncalled selected binding invoked"),
                )
                .unwrap();
        }
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(u64, String), ((u64, String),)>(&mut store, "run")
            .unwrap();
        for index in 0..6 {
            let number = [9007199254740993, u64::MAX - 1, 0][index % 3];
            let text = format!("input{index}λ\0𝄞");
            let label_first = index % 2 == 1;
            *expected.lock().unwrap() = Some((number, text.clone()));
            order.starts.store(0, Ordering::SeqCst);
            order.label_first.store(label_first, Ordering::SeqCst);
            order.preferred_done.store(false, Ordering::SeqCst);
            order.finished.lock().unwrap().clear();
            store.set_fuel(10_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (number, text.clone())).await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, (number + 1, format!("{text}|label")));
            assert_eq!(*order.finished.lock().unwrap(), [label_first, !label_first]);
            assert_eq!(order.drops.load(Ordering::SeqCst), 2 * (index + 1));
            store.gc(None).unwrap();
            if kind == "observed" {
                let stats = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    ((2 + extra.len()) as u64 * 64) << 32
                );
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(order.collections.load(Ordering::SeqCst), 12);
    }
}

#[test]
fn distinct_async_import_functions_keep_native_types_and_both_completion_orders() {
    execute_pair("two-functions", WIT, "step", "label", &[]);
}
#[test]
fn members_of_one_interface_keep_their_distinct_native_signatures() {
    execute_pair(
        "same-interface",
        "package test:async-import-group; interface operations { step: async func(value:u64)->u64; label: async func(value:string)->string; } world api { import wire: operations; export run: async func(value:u64,text:string)->tuple<u64,string>; }",
        "wire#step",
        "wire#label",
        &[],
    );
}
#[test]
fn mixed_world_and_interface_imports_keep_their_selected_paths() {
    execute_pair(
        "mixed-imports",
        "package test:async-import-group; interface strings { label: async func(value:string)->string; } world api { import step: async func(value:u64)->u64; import wire: strings; export run: async func(value:u64,text:string)->tuple<u64,string>; }",
        "step",
        "wire#label",
        &[],
    );
}
#[test]
fn separate_providers_keep_canonical_version_paths() {
    execute_pair(
        "canonical-providers",
        "package test:async-import-group@1.0.0; interface numbers { step: async func(value:u64)->u64; } interface strings { label: async func(value:string)->string; } world api { import numbers; import strings; export run: async func(value:u64,text:string)->tuple<u64,string>; }",
        "test:async-import-group/numbers@1.0.0#step",
        "test:async-import-group/strings@1.0.0#label",
        &[],
    );
}
#[test]
fn aliases_of_one_provider_have_distinct_callable_bindings() {
    let wit = "package test:async-import-group; interface operations { step: async func(value:u64)->u64; label: async func(value:string)->string; } world api { import left: operations; import right: operations; export run: async func(value:u64,text:string)->tuple<u64,string>; }";
    execute_pair(
        "aliases-left-right",
        wit,
        "left#step",
        "right#label",
        &["left#label", "right#step"],
    );
    execute_pair(
        "aliases-right-left",
        wit,
        "right#step",
        "left#label",
        &["right#label", "left#step"],
    );
}
const THROWING_MACRO: &str = "(ns app) (defmacro explode [] (throw \"macro-must-not-run\")) (explode) (defn run [n s] (suss.async/future* [n s]))";
fn reject_group(
    wit_text: &str,
    mappings: &[(&str, &str)],
    owned: bool,
    source_text: &str,
) -> String {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    resolve.select_world(&[package], Some("api")).unwrap();
    if owned {
        std::fs::write(
            directory.path().join("second.sus"),
            "(ns second) (def label identity)",
        )
        .unwrap();
    }
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: mappings
            .iter()
            .map(|(path, source)| AsyncImportMapping {
                wit_name: (*path).into(),
                source: Symbol::parse(source),
            })
            .collect(),
        ..Default::default()
    };
    compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[directory.path().to_owned()],
        &options,
    )
    .unwrap_err()
}
#[test]
fn group_mappings_and_all_selected_schemas_reject_before_user_macros() {
    let valid = [("step", "host/step"), ("label", "second/label")];
    let error = reject_group(WIT, &valid, false, THROWING_MACRO);
    assert!(
        error.contains("Compiled macro expansion failed"),
        "positive Macro control: {error}"
    );
    for (label, wit, mappings, owned, expected) in [
        (
            "missing",
            WIT.to_owned(),
            vec![("step", "host/step")],
            false,
            "every selected callable path exactly once",
        ),
        (
            "duplicate path",
            WIT.to_owned(),
            vec![("step", "host/step"), ("step", "second/label")],
            false,
            "selected callable path exactly once",
        ),
        (
            "unknown path",
            WIT.to_owned(),
            vec![("step", "host/step"), ("missing", "second/label")],
            false,
            "selected callable path exactly once",
        ),
        (
            "duplicate cell",
            WIT.to_owned(),
            vec![("step", "host/step"), ("label", "host/step")],
            false,
            "distinct qualified source vars",
        ),
        (
            "unqualified second",
            WIT.to_owned(),
            vec![("step", "host/step"), ("label", "label")],
            false,
            "namespace-qualified",
        ),
        (
            "core second",
            WIT.to_owned(),
            vec![("step", "host/step"), ("label", "clojure.core/label")],
            false,
            "outside core imports",
        ),
        (
            "source-owned second",
            WIT.to_owned(),
            valid.to_vec(),
            true,
            "owned by a source module",
        ),
        (
            "synchronous second",
            WIT.replace("label: async func", "label: func"),
            valid.to_vec(),
            false,
            "requires an asynchronous freestanding function",
        ),
        (
            "unsupported second",
            WIT.replace(
                "label: async func(value:string)->string",
                "label: async func(value:future<string>)->string",
            ),
            valid.to_vec(),
            false,
            "future boundary adapters remain unimplemented",
        ),
    ] {
        let error = reject_group(&wit, &mappings, owned, THROWING_MACRO);
        assert!(error.contains(expected), "{label}: {error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: premature Macro effects: {error}"
        );
        println!("negative={label} diagnostic={error}");
    }
}
#[derive(
    Debug,
    Clone,
    PartialEq,
    wasmtime::component::ComponentType,
    wasmtime::component::Lift,
    wasmtime::component::Lower,
)]
#[component(record)]
struct Packet {
    wide: u64,
    signed: i64,
    label: String,
    points: Vec<u64>,
    maybe: Option<(u64, String)>,
}
fn packet_value(packet: &Packet) -> Val {
    Val::Record(vec![
        ("wide".into(), Val::U64(packet.wide)),
        ("signed".into(), Val::S64(packet.signed)),
        ("label".into(), Val::String(packet.label.clone())),
        (
            "points".into(),
            Val::List(packet.points.iter().copied().map(Val::U64).collect()),
        ),
        (
            "maybe".into(),
            Val::Option(
                packet
                    .maybe
                    .as_ref()
                    .map(|(n, s)| Box::new(Val::Tuple(vec![Val::U64(*n), Val::String(s.clone())]))),
            ),
        ),
    ])
}
const RETIRE_WIT: &str = r#"package test:async-group-retirement@1.0.0;
interface data { record packet { wide:u64, signed:s64, label:string, points:list<u64>, maybe:option<tuple<u64,string>>, } }
interface operations { use data.{packet}; work: async func(value:packet,mode:u32)->result<packet,string>; }
world api {
 import data; import wire:operations; use data.{packet};
 import stamp: async func(text:string)->string;
 export run: async func(value:packet,mode:u32,scope:u32)->result<packet,string>;
}"#;
const RETIRE_SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(def trace 0)
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) initialized))
(defn run [packet mode scope]
 (future
  (if (and (== initialized 1) (== marker 1)) nil (throw "initializer replay"))
  (if (== mode 4)
   [:ok (assoc packet :wide trace)]
   (do
    (if (== trace scope) nil (throw "finally count changed"))
    (let [dependency (host/work packet mode)
          cleanup (host/stamp (str "cleanup|" (:label packet)))]
     (if (>= mode 2) (suss.async/cancel! dependency) nil)
     (try
      (let [result (await dependency)]
       (if (= (nth result 0) :ok)
        [:ok (assoc (nth result 1) :points (conj (:points (nth result 1)) scope))]
        result))
      (catch :default error [:err "cancelled"])
      (finally
       (if (= (await cleanup) (str "returned|" (:label packet))) nil (throw "cleanup provider routing"))
       (set! trace (+ trace 1)))))))))"#;
#[derive(Default)]
struct Retirement {
    starts: [AtomicUsize; 2],
    drops: [AtomicUsize; 2],
    returns: [AtomicUsize; 2],
    collections: AtomicUsize,
    pending_polls: [AtomicUsize; 2],
}
struct RetirementOperation(Arc<Retirement>, usize);
impl Drop for RetirementOperation {
    fn drop(&mut self) {
        self.0.drops[self.1].fetch_add(1, Ordering::SeqCst);
    }
}
async fn suspend_once(state: &Retirement, provider: usize) {
    let mut first = true;
    std::future::poll_fn(|cx| {
        state.pending_polls[provider].fetch_add(1, Ordering::SeqCst);
        if first {
            first = false;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
}
#[test]
fn multiple_providers_retire_ten_thousand_varied_scopes_and_awaited_cleanup() {
    const SCOPES: usize = 10_000;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, RETIRE_SOURCE).unwrap();
    std::fs::write(&wit, RETIRE_WIT).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "stamp".into(),
                source: Symbol::namespaced("host", "stamp"),
            },
            AsyncImportMapping {
                wit_name: "wire#work".into(),
                source: Symbol::namespaced("host", "work"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("group-retirement-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_GROUP_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(
            names,
            ["stamp", "test:async-group-retirement/data@1.0.0", "wire"]
        );
        let state = Arc::new(Retirement::default());
        let expected = Arc::new(Mutex::new(None::<(Packet, u32, usize)>));
        let mut linker = Linker::new(engine());
        linker
            .instance("test:async-group-retirement/data@1.0.0")
            .unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .instance("wire")
            .unwrap()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                let (mut packet, mode, _) = input.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[packet_value(&packet), Val::U32(mode)]);
                host.starts[0].fetch_add(1, Ordering::SeqCst);
                let operation = RetirementOperation(host.clone(), 0);
                let host = host.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if mode == 2 {
                        std::future::pending::<()>().await;
                        unreachable!();
                    }
                    if mode != 3 {
                        suspend_once(&host, 0).await;
                    }
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    host.collections.fetch_add(1, Ordering::SeqCst);
                    packet.wide += 1;
                    packet.signed -= 1;
                    packet.label.push_str("|host");
                    results[0] = if mode == 1 {
                        Val::Result(Err(Some(Box::new(Val::String("host-error".into())))))
                    } else {
                        Val::Result(Ok(Some(Box::new(packet_value(&packet)))))
                    };
                    host.returns[0].fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let (host, input) = (state.clone(), expected.clone());
        linker
            .root()
            .func_new_concurrent("stamp", move |accessor, _, params, results| {
                let (packet, _, scope) = input.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[Val::String(format!("cleanup|{}", packet.label))]);
                host.starts[1].fetch_add(1, Ordering::SeqCst);
                let operation = RetirementOperation(host.clone(), 1);
                let host = host.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if scope % 3 != 0 {
                        suspend_once(&host, 1).await;
                    }
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    host.collections.fetch_add(1, Ordering::SeqCst);
                    results[0] = Val::String(format!("returned|{}", packet.label));
                    host.returns[1].fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(Packet, u32, u32), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let stats = (kind == "observed").then(|| {
            (
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap(),
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap(),
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap(),
            )
        });
        for scope in 0..SCOPES {
            // Payload(3), outcome(4), nested length(7) vary independently.
            let input = Packet {
                wide: [9007199254740993, u64::MAX - 1, scope as u64][scope % 3],
                signed: -(scope as i64) * 17,
                label: format!("scope{scope}λ\0𝄞"),
                points: (0..scope % 7).map(|n| u64::MAX - n as u64).collect(),
                maybe: (scope % 3 != 0).then(|| (u64::MAX, format!("nested{scope}𝄞"))),
            };
            let mode = (scope % 4) as u32;
            *expected.lock().unwrap() = Some((input.clone(), mode, scope));
            let want = match mode {
                0 | 3 => {
                    let mut reply = input.clone();
                    reply.wide += 1;
                    reply.signed -= 1;
                    reply.label.push_str("|host");
                    reply.points.push(scope as u64);
                    Ok(reply)
                }
                1 => Err("host-error".into()),
                _ => Err("cancelled".into()),
            };
            store.set_fuel(10_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input, mode, scope as u32))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, want, "{kind} scope{scope}");
            for provider in 0..2 {
                assert_eq!(state.starts[provider].load(Ordering::SeqCst), scope + 1);
                assert_eq!(
                    state.drops[provider].load(Ordering::SeqCst),
                    scope + 1,
                    "native operation disposal before acknowledgement"
                );
            }
            store.gc(None).unwrap();
            if let Some((canonical, roots, driver)) = stats {
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    128u64 << 32,
                    "both bounded journals empty"
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
            if (scope + 1) % 1000 == 0 {
                println!("group-retired={kind} scopes={}", scope + 1);
            }
        }
        assert_eq!(state.returns[0].load(Ordering::SeqCst), SCOPES * 3 / 4);
        assert_eq!(state.returns[1].load(Ordering::SeqCst), SCOPES);
        assert_eq!(state.collections.load(Ordering::SeqCst), SCOPES * 7 / 4);
        assert!(
            state
                .pending_polls
                .iter()
                .all(|count| count.load(Ordering::SeqCst) > 0)
        );
        let probe = Packet {
            wide: SCOPES as u64,
            signed: 0,
            label: "finally-count".into(),
            points: vec![],
            maybe: None,
        };
        store.set_fuel(10_000_000).unwrap();
        assert_eq!(
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (probe.clone(), 4, SCOPES as u32))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0,
            Ok(probe)
        );
        if let Some((canonical, roots, driver)) = stats {
            assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
            assert_eq!(
                drive(roots.call_async(&mut store, ())).unwrap().0,
                128u64 << 32
            );
            assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
        }
    }
}

#[test]
fn group_interface_and_member_external_ids_preserve_implements_metadata() {
    execute_pair(
        "external-metadata",
        r#"package test:async-import-group@1.0.0;
    interface operations {
      @external-id("urn:suss:group:step") step: async func(value:u64)->u64;
      @external-id("urn:suss:group:label") label: async func(value:string)->string;
    }
    world api {
      @external-id("urn:suss:group:wire") import wire:operations;
      @external-id("urn:suss:group:run") export run: async func(value:u64,text:string)->tuple<u64,string>;
    }"#,
        "wire#step",
        "wire#label",
        &[],
    );
}
#[test]
fn zero_argument_void_import_and_indirect_data_import_share_the_serial_driver() {
    let fields = (0..17)
        .map(|i| format!("field{i}:u64,"))
        .collect::<String>();
    let wit_text = format!(
        "package test:async-group-indirect; world api {{ record packet {{ {fields} label:string, }} import tick: async func(); import exchange: async func(value:packet,step:u32)->packet; export run: async func(value:packet)->packet; }}"
    );
    let source_text = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (defn run [packet]
      (future
        (let [tick (host/tick)
              output (host/exchange (assoc packet :field0 (+' (:field0 packet) 1)) 7)]
          (if (nil? (await tick)) nil (throw "void import must yield nil"))
          (let [reply (await output)] (assoc reply :label (str (:label reply) "|source"))))))"#;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, &wit_text).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let functions = resolve.worlds[world]
        .imports
        .values()
        .filter_map(|item| {
            if let wit_parser::WorldItem::Function(f) = item {
                Some(f)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let exchange = functions.iter().find(|f| f.name == "exchange").unwrap();
    assert!(
        resolve
            .wasm_signature(wit_parser::abi::AbiVariant::GuestImportAsync, exchange)
            .indirect_params
    );
    let export = resolve.worlds[world]
        .exports
        .values()
        .find_map(|item| {
            if let wit_parser::WorldItem::Function(f) = item {
                Some(f)
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        resolve
            .wasm_signature(wit_parser::abi::AbiVariant::GuestExportAsync, export)
            .indirect_params
    );
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "exchange".into(),
                source: Symbol::namespaced("host", "exchange"),
            },
            AsyncImportMapping {
                wit_name: "tick".into(),
                source: Symbol::namespaced("host", "tick"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("group-indirect-void-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_GROUP_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let order = Arc::new(Order::default());
        let expected = Arc::new(Mutex::new(None::<(Val, Val)>));
        let mut linker = Linker::new(engine());
        let state = order.clone();
        linker
            .root()
            .func_new_concurrent("tick", move |accessor, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                state.starts.fetch_add(1, Ordering::SeqCst);
                state.wake();
                let operation = Operation(state.clone());
                let state = state.clone();
                Box::pin(async move {
                    let _operation = operation;
                    ready(&state, false).await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    state.collections.fetch_add(1, Ordering::SeqCst);
                    finish(&state, false);
                    Ok(())
                })
            })
            .unwrap();
        let (state, input) = (order.clone(), expected.clone());
        linker
            .root()
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let (request, reply) = input.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[request, Val::U32(7)]);
                state.starts.fetch_add(1, Ordering::SeqCst);
                state.wake();
                let operation = Operation(state.clone());
                let state = state.clone();
                Box::pin(async move {
                    let _operation = operation;
                    ready(&state, true).await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    state.collections.fetch_add(1, Ordering::SeqCst);
                    results[0] = reply;
                    finish(&state, true);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance.get_func(&mut store, "run").unwrap();
        for round in 0..6 {
            let mut input = (0..17)
                .map(|i| {
                    (
                        format!("field{i}"),
                        Val::U64([9007199254740993, u64::MAX - 1, round as u64][i % 3]),
                    )
                })
                .collect::<Vec<_>>();
            input.push(("label".into(), Val::String(format!("indirect{round}λ\0𝄞"))));
            let mut request = input.clone();
            let Val::U64(first) = request[0].1 else {
                unreachable!()
            };
            request[0].1 = Val::U64(first + 1);
            let mut reply = request.clone();
            reply[17].1 = Val::String(format!("indirect{round}λ\0𝄞|host"));
            let mut want = reply.clone();
            want[17].1 = Val::String(format!("indirect{round}λ\0𝄞|host|source"));
            *expected.lock().unwrap() = Some((Val::Record(request), Val::Record(reply)));
            let preferred = round % 2 == 1;
            order.starts.store(0, Ordering::SeqCst);
            order.label_first.store(preferred, Ordering::SeqCst);
            order.preferred_done.store(false, Ordering::SeqCst);
            order.finished.lock().unwrap().clear();
            let mut output = [Val::Bool(false)];
            let params = [Val::Record(input)];
            store.set_fuel(10_000_000).unwrap();
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, &params, &mut output).await
            }))
            .unwrap()
            .unwrap();
            assert_eq!(output, [Val::Record(want)]);
            assert_eq!(*order.finished.lock().unwrap(), [preferred, !preferred]);
            assert_eq!(order.drops.load(Ordering::SeqCst), 2 * (round + 1));
            store.gc(None).unwrap();
            if kind == "observed" {
                let canonical = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    128u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(order.collections.load(Ordering::SeqCst), 12);
    }
}
#[path = "support/async_allocation_attempts.rs"]
mod async_allocation_attempts;
#[test]
fn every_group_import_validates_arguments_before_its_frame_allocation() {
    let wit_text = r#"package test:async-group-guards;
    world api {
      record packet { wide:u64,signed:s64,label:string,points:list<u64>,maybe:option<tuple<u64,string>>, }
      import work:async func(value:packet,fail:bool)->result<packet,string>;
      import other:async func(value:packet,fail:bool)->result<packet,string>;
      export run:async func(value:packet,valid:bool)->result<packet,string>;
    }"#;
    let source_text = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (def startup-work (try (host/work {:wide 0 :signed 0 :label "startup" :points [] :maybe [:none]} false) false (catch :default error true)))
    (def startup-other (try (host/other {:wide 0 :signed 0 :label "startup" :points [] :maybe [:none]} false) false (catch :default error true)))
    (def trace "")
    (defn rejected? [thunk] (try (thunk) false (catch :default error true)))
    (defn run [packet valid]
      (future
        (set! trace "")
        (let [later (rejected? (fn [] (host/work (do (set! trace (str trace "a")) packet) (do (set! trace (str trace "b")) :bad))))
              earlier (rejected? (fn [] (host/other (do (set! trace (str trace "c")) (assoc packet :wide -1)) (do (set! trace (str trace "d")) false))))
              arity-work (rejected? (fn [] (host/work packet)))
              arity-other (rejected? (fn [] (host/other)))
              nested (rejected? (fn [] (host/other (do (set! trace (str trace "e")) (assoc packet :maybe [:some [0]])) (do (set! trace (str trace "f")) false))))]
          (if (and startup-work startup-other later earlier arity-work arity-other nested (= trace "abcdef"))
            (if valid (let [first (host/work packet false) second (host/other packet false)] (await first) (await second))
              [:ok (assoc packet :label trace)])
            (throw "group argument validation or source order changed")))))"#;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "other".into(),
                source: Symbol::namespaced("host", "other"),
            },
            AsyncImportMapping {
                wit_name: "work".into(),
                source: Symbol::namespaced("host", "work"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let counted = async_allocation_attempts::instrument_import(
        &async_allocation_attempts::instrument_import(&observed, 0, "work-allocation-attempts"),
        1,
        "other-allocation-attempts",
    );
    for (kind, bytes) in [
        ("original", original),
        ("observed", observed),
        ("counted", counted),
    ] {
        use sha2::{Digest, Sha256};
        let name = format!("group-argument-guards-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_GROUP_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let state = Arc::new(Retirement::default());
        let expected = Arc::new(Mutex::new(None::<Packet>));
        let mut linker = Linker::new(engine());
        for (provider, name) in ["work", "other"].into_iter().enumerate() {
            let (host, input) = (state.clone(), expected.clone());
            linker
                .root()
                .func_new_concurrent(name, move |accessor, _, params, results| {
                    let packet =
                        input.lock().unwrap().clone().expect(
                            "startup and rejected arguments must not reach either provider",
                        );
                    assert_eq!(params, &[packet_value(&packet), Val::Bool(false)]);
                    host.starts[provider].fetch_add(1, Ordering::SeqCst);
                    let operation = RetirementOperation(host.clone(), provider);
                    let host = host.clone();
                    Box::pin(async move {
                        let _operation = operation;
                        suspend_once(&host, provider).await;
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        results[0] = Val::Result(Ok(Some(Box::new(packet_value(&packet)))));
                        host.returns[provider].fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                })
                .unwrap();
        }
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(Packet, bool), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let counters = if kind == "counted" {
            ["work-allocation-attempts", "other-allocation-attempts"]
                .into_iter()
                .map(|name| {
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for counter in &counters {
            assert_eq!(
                drive(counter.call_async(&mut store, ())).unwrap().0,
                0,
                "startup rejected before allocation"
            );
        }
        for round in 0..6 {
            let packet = Packet {
                wide: [9007199254740993, u64::MAX - 1, 0][round % 3],
                signed: -(round as i64),
                label: format!("guard{round}λ\0𝄞"),
                points: vec![u64::MAX, 9007199254740993],
                maybe: Some((u64::MAX, "nested𝄞".into())),
            };
            let valid = round % 2 == 1;
            *expected.lock().unwrap() = valid.then_some(packet.clone());
            let mut want = packet.clone();
            if !valid {
                want.label = "abcdef".into();
            }
            store.set_fuel(10_000_000).unwrap();
            assert_eq!(
                drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (packet, valid)).await
                }))
                .unwrap()
                .unwrap()
                .0,
                Ok(want)
            );
            let completed = (round + 1) / 2;
            for provider in 0..2 {
                assert_eq!(state.starts[provider].load(Ordering::SeqCst), completed);
                assert_eq!(state.drops[provider].load(Ordering::SeqCst), completed);
            }
            for counter in &counters {
                assert_eq!(
                    drive(counter.call_async(&mut store, ())).unwrap().0,
                    completed as u64,
                    "each rejected call causes zero allocator entries, even allocate-then-free"
                );
            }
            store.gc(None).unwrap();
            if kind != "original" {
                let canonical = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    128u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
    }
}
#[test]
fn group_runtime_authority_rejects_second_cell_macros_overwrites_and_aliases() {
    let mappings = [("step", "host/step"), ("label", "second/label")];
    let error = reject_group(
        WIT,
        &mappings,
        false,
        "(ns app) (defmacro bad [] (second/label \"x\")) (bad) (defn run [n s] (suss.async/future* [n s]))",
    );
    assert!(
        error.contains("Macro") && error.contains("second/label"),
        "{error}"
    );
    let error = reject_group(
        WIT,
        &mappings,
        false,
        "(ns second) (def label (fn [x] x)) (ns app) (defmacro explode [] (throw \"macro-must-not-run\")) (explode) (defn run [n s] (suss.async/future* [n s]))",
    );
    assert!(
        error.contains("import cell must not have a source definition"),
        "{error}"
    );
    let error = reject_group(
        WIT,
        &[("step", "host/step"), ("label", "alias/label")],
        true,
        "(ns app (:require [second :as alias])) (defn run [n s] (suss.async/future* [n s]))",
    );
    assert!(
        error.contains("Ambiguous namespace alias alias"),
        "{error}"
    );
}
#[test]
fn native_and_recursive_release_faults_retire_group_store_without_source_recovery() {
    let wit_text = r#"package test:async-group-fault;
    world api {
      record packet { wide:u64,signed:s64,label:string,points:list<u64>,maybe:option<tuple<u64,string>>, }
      import work:async func(value:packet,fail:bool)->result<packet,string>;
      import cleanup:async func(value:packet,fail:bool)->result<packet,string>;
      export run:async func(value:packet)->result<packet,string>;
    }"#;
    let source_text = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (defn run [packet]
      (future
        (try (await (host/work packet true))
          (catch :default error (await (host/cleanup (assoc packet :label (str (:label packet) "|caught")) false)))
          (finally (await (host/cleanup (assoc packet :label (str (:label packet) "|finally")) false))))))"#;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "cleanup".into(),
                source: Symbol::namespaced("host", "cleanup"),
            },
            AsyncImportMapping {
                wit_name: "work".into(),
                source: Symbol::namespaced("host", "work"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let (first_fault, first_release) =
        async_allocation_attempts::trap_import_returned_data_free(&observed, 0);
    let (second_fault, second_release) =
        async_allocation_attempts::trap_import_returned_data_free(&observed, 1);
    for (kind, bytes, release, retired_providers) in [
        ("original", original, None, 0),
        ("observed", observed, None, 0),
        ("first-fault", first_fault, Some(first_release), 1),
        ("second-fault", second_fault, Some(second_release), 2),
    ] {
        use sha2::{Digest, Sha256};
        let name = format!("group-fault-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_GROUP_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        for payload in 0..3 {
            for native_fault in if release.is_some() {
                vec![false]
            } else {
                vec![false, true]
            } {
                let packet = Packet {
                    wide: [9007199254740993, u64::MAX - 1, 0][payload],
                    signed: -9007199254740993,
                    label: format!("fault{payload}λ\0𝄞"),
                    points: vec![u64::MAX, 9007199254740993],
                    maybe: Some((u64::MAX, "nested𝄞".into())),
                };
                let events = Arc::new(Mutex::new(Vec::<String>::new()));
                struct Operation(&'static str, Arc<Mutex<Vec<String>>>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.1.lock().unwrap().push(format!("drop:{}", self.0));
                    }
                }
                let mut linker = Linker::new(engine());
                for name in ["work", "cleanup"] {
                    let (trace, input) = (events.clone(), packet.clone());
                    linker
                        .root()
                        .func_new_concurrent(name, move |_, _, params, results| {
                            let mut request = input.clone();
                            if name == "cleanup" {
                                request.label.push_str("|finally");
                            }
                            assert_eq!(
                                params,
                                &[packet_value(&request), Val::Bool(name == "work")]
                            );
                            trace.lock().unwrap().push(format!("start:{name}"));
                            let operation = Operation(name, trace.clone());
                            let trace = trace.clone();
                            Box::pin(async move {
                                let _operation = operation;
                                let mut first = true;
                                std::future::poll_fn(|cx| {
                                    if first {
                                        first = false;
                                        cx.waker().wake_by_ref();
                                        Poll::Pending
                                    } else {
                                        Poll::Ready(())
                                    }
                                })
                                .await;
                                if name == "work" && native_fault {
                                    trace.lock().unwrap().push("fault:work".into());
                                    wasmtime::bail!("group-provider-fault-after-start");
                                }
                                results[0] = if name == "work" {
                                    Val::Result(Err(Some(Box::new(Val::String(
                                        "typed-errorλ\0𝄞".into(),
                                    )))))
                                } else {
                                    Val::Result(Ok(Some(Box::new(packet_value(&request)))))
                                };
                                trace.lock().unwrap().push(format!("return:{name}"));
                                Ok(())
                            })
                        })
                        .unwrap();
                }
                let mut store = Store::new(engine(), ());
                store.set_fuel(100_000_000).unwrap();
                let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
                let run = instance
                    .get_typed_func::<(Packet,), (Result<Packet, String>,)>(&mut store, "run")
                    .unwrap();
                let result = drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (packet,)).await
                }));
                if native_fault || release.is_some() {
                    let error = match result {
                        Err(error) | Ok(Err(error)) => error,
                        Ok(Ok(value)) => panic!("fault recovered as {value:?}"),
                    };
                    if let Some(function) = release {
                        assert_eq!(
                            error.downcast_ref::<wasmtime::Trap>(),
                            Some(&wasmtime::Trap::UnreachableCodeReached)
                        );
                        let backtrace = error
                            .downcast_ref::<wasmtime::WasmBacktrace>()
                            .expect("actual VM trap");
                        let frame = &backtrace.frames()[0];
                        assert_eq!(frame.func_index(), function);
                        assert!(
                            frame
                                .module()
                                .exports()
                                .any(|export| export.name() == "allocate-arguments")
                        );
                    } else {
                        assert!(format!("{error:#}").contains("group-provider-fault-after-start"));
                    }
                    // Never reenter failed Wasm, even for observers. Inspect only native
                    // traces after consuming the Store; no source cleanup or retry.
                    drop(store);
                    let expected = if native_fault {
                        vec!["start:work", "fault:work", "drop:work"]
                    } else if retired_providers == 1 {
                        vec!["start:work", "return:work", "drop:work"]
                    } else {
                        vec![
                            "start:work",
                            "return:work",
                            "drop:work",
                            "start:cleanup",
                            "return:cleanup",
                            "drop:cleanup",
                        ]
                    };
                    assert_eq!(*events.lock().unwrap(), expected);
                } else {
                    assert_eq!(result.unwrap().unwrap().0, Err("typed-errorλ\0𝄞".into()));
                    assert_eq!(
                        *events.lock().unwrap(),
                        [
                            "start:work",
                            "return:work",
                            "drop:work",
                            "start:cleanup",
                            "return:cleanup",
                            "drop:cleanup"
                        ]
                    );
                    store.gc(None).unwrap();
                    if kind == "observed" {
                        let canonical = instance
                            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                            .unwrap();
                        let roots = instance
                            .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                            .unwrap();
                        let driver = instance
                            .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                            .unwrap();
                        assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                        assert_eq!(
                            drive(roots.call_async(&mut store, ())).unwrap().0,
                            128u64 << 32
                        );
                        assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
            }
        }
    }
}
