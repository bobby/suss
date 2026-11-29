//! Execute synchronous values and asynchronous futures in one selected WIT world.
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
#[path = "support/mixed_scopes.rs"]
mod mixed_scopes;
#[path = "support/mixed_shapes.rs"]
mod mixed_shapes;
#[path = "support/mixed_wasi.rs"]
mod mixed_wasi;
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

const WIT: &str = r#"package test:mixed-imports;
world api {
  import decorate: func(value:u64,text:string)->tuple<u64,string>;
  import step: async func(value:u64)->u64;
  import label: async func(value:string)->string;
  export run: async func(value:u64,text:string)->tuple<u64,string>;
}"#;
const SOURCE: &str = r#"(ns host)
(ns unused)
(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) (host/decorate 0 "startup")))
(defn replace-sync [] (set! host/decorate nil))
(def sync-guarded
 (try (do (replace-sync) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def async-guarded
 (try (do (set! host/label nil) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def sync-var-guarded
 (try (do (alter-var-root #'host/decorate (fn [_] nil)) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(def async-var-guarded
 (try (do (alter-var-root #'host/step (fn [_] nil)) false)
  (catch :default error (= (ex-message error) "Mapped host import cannot be replaced during initialization"))))
(defn run [value text]
 (future
  (if (and (== initialized 1) (= marker [2 "startup|sync"])) nil (throw "initializer replay or sync binding unavailable"))
  (if (and sync-guarded async-guarded sync-var-guarded async-var-guarded) nil (throw "mapped initializer replacement accepted"))
  (with-redefs [host/decorate nil host/step nil host/label nil]
    (if (and (nil? host/decorate) (nil? host/step) (nil? host/label)) nil (throw "invocation rebinding failed")))
  (let [input (host/decorate value text)
        number (host/step (nth input 0))
        label (host/label (nth input 1))]
    (host/decorate (await number) (await label)))))"#;
fn provider<'a>(
    linker: &'a mut Linker<()>,
    path: &str,
) -> wasmtime::component::LinkerInstance<'a, ()> {
    match path.split_once('#') {
        Some((instance, _)) => linker.instance(instance).unwrap(),
        None => linker.root(),
    }
}
fn member(path: &str) -> &str {
    path.split_once('#').map_or(path, |(_, name)| name)
}
fn execute_pair(case: &str, wit_text: &str, paths: [&str; 3], export_path: &str, unused: &[&str]) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    let mut source_text = SOURCE.to_owned();
    let mut guards = String::new();
    let mut guard_names = String::new();
    let mut binding_pairs = String::new();
    let mut nil_checks = String::new();
    for index in 0..unused.len() {
        guards += &format!(
            "(def unused-guard{index} (try (do (set! unused/operation{index} nil) false) (catch :default error (= (ex-message error) \"Mapped host import cannot be replaced during initialization\"))))\n"
        );
        guards += &format!(
            "(def unused-var-guard{index} (try (do (alter-var-root #'unused/operation{index} (fn [_] nil)) false) (catch :default error (= (ex-message error) \"Mapped host import cannot be replaced during initialization\"))))\n"
        );
        guard_names += &format!("unused-guard{index} unused-var-guard{index} ");
        binding_pairs += &format!("unused/operation{index} nil ");
        nil_checks += &format!("(nil? unused/operation{index}) ");
    }
    source_text = source_text
        .replace(
            "(and sync-guarded async-guarded",
            &format!("(and {guard_names}sync-guarded async-guarded"),
        )
        .replace(
            "[host/decorate nil host/step nil host/label nil",
            &format!("[{binding_pairs}host/decorate nil host/step nil host/label nil"),
        )
        .replace(
            "(and (nil? host/decorate)",
            &format!("(and {nil_checks}(nil? host/decorate)"),
        );
    if !unused.is_empty() {
        source_text = source_text.replace("[host] [suss.async]", "[host] [unused] [suss.async]");
    }
    source_text = source_text.replace("(defn run", &(guards + "(defn run"));
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let mut options = AotOptions {
        exports: vec![(export_path.into(), Symbol::namespaced("app", "run"))],
        imports: vec![(paths[0].into(), Symbol::namespaced("host", "decorate"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: paths[2].into(),
                source: Symbol::namespaced("host", "label"),
            },
            AsyncImportMapping {
                wit_name: paths[1].into(),
                source: Symbol::namespaced("host", "step"),
            },
        ],
        ..Default::default()
    };
    for (index, path) in unused.iter().enumerate() {
        let source = Symbol::namespaced("unused", &format!("operation{index}"));
        if member(path) == "decorate" {
            options.imports.push(((*path).into(), source));
        } else {
            options.async_imports.push(AsyncImportMapping {
                wit_name: (*path).into(),
                source,
            });
        }
    }
    options.imports.reverse();
    let capacity = 64 * options.async_imports.len() as u64;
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
        if let Some(path) = std::env::var_os("SUSS_MIXED_IMPORT_ARTIFACT_DIR") {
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
        let required = paths
            .iter()
            .copied()
            .chain(unused.iter().copied())
            .map(|path| {
                path.split_once('#')
                    .map_or(path, |(instance, _)| instance)
                    .to_owned()
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        assert_eq!(names, required);
        let component_type = component.component_type();
        let public_name = export_path
            .split_once('#')
            .map_or(export_path, |(name, _)| name);
        let mut exports = component_type
            .exports(engine())
            .map(|(name, item)| {
                if name == public_name {
                    if export_path.contains('#') {
                        assert!(matches!(
                            item.ty,
                            wasmtime::component::types::ComponentItem::ComponentInstance(_)
                        ));
                    } else {
                        assert!(matches!(
                            item.ty,
                            wasmtime::component::types::ComponentItem::ComponentFunc(_)
                        ));
                    }
                } else {
                    assert!(
                        kind == "observed"
                            && matches!(
                                item.ty,
                                wasmtime::component::types::ComponentItem::ComponentFunc(_)
                            )
                    );
                }
                name.to_owned()
            })
            .collect::<Vec<_>>();
        exports.sort();
        let mut expected_exports = vec![public_name.to_owned()];
        if kind == "observed" {
            expected_exports.extend(
                [
                    "canonical-stats",
                    "async-ownership-stats",
                    "async-retirement-stats",
                ]
                .map(str::to_owned),
            );
        }
        expected_exports.sort();
        assert_eq!(exports, expected_exports);
        if case == "mixed-external" {
            let imported = component_type
                .imports(engine())
                .find(|(name, _)| *name == "wire")
                .unwrap()
                .1;
            assert_eq!(imported.external_id, Some("urn:suss:mixed:wire"));
            assert_eq!(
                imported.implements,
                Some("test:mixed-imports/operations@1.0.0")
            );
            let wasmtime::component::types::ComponentItem::ComponentInstance(instance) =
                imported.ty
            else {
                panic!("selected mixed interface")
            };
            let members = instance
                .exports(engine())
                .map(|(name, item)| {
                    assert!(matches!(
                        item.ty,
                        wasmtime::component::types::ComponentItem::ComponentFunc(_)
                    ));
                    (name.to_owned(), item.external_id.map(str::to_owned))
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(
                members,
                [
                    (
                        "decorate".to_owned(),
                        Some("urn:suss:mixed:decorate".to_owned())
                    ),
                    ("step".to_owned(), Some("urn:suss:mixed:step".to_owned())),
                    ("label".to_owned(), Some("urn:suss:mixed:label".to_owned()))
                ]
                .into_iter()
                .collect()
            );
            assert_eq!(
                component_type
                    .exports(engine())
                    .find(|(name, _)| *name == "run")
                    .unwrap()
                    .1
                    .external_id,
                Some("urn:suss:mixed:run")
            );
        }
        let order = Arc::new(Order::default());
        let expected = Arc::new(Mutex::new(None::<(u64, String)>));
        let sync_calls = Arc::new(AtomicUsize::new(0));
        let sync_collections = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let (input, calls, collections) = (
            expected.clone(),
            sync_calls.clone(),
            sync_collections.clone(),
        );
        provider(&mut linker, paths[0])
            .func_new(member(paths[0]), move |mut context, _, params, results| {
                let call = calls.fetch_add(1, Ordering::SeqCst);
                let (number, text) = if let Some((number, text)) = input.lock().unwrap().clone() {
                    if (call - 1) % 2 == 0 {
                        (number, text)
                    } else {
                        (number + 3, format!("{text}|sync|async"))
                    }
                } else {
                    assert_eq!(call, 0, "Runtime initializer executes once");
                    (0, "startup".into())
                };
                assert_eq!(params, &[Val::U64(number), Val::String(text.clone())]);
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = Val::Tuple(vec![
                    Val::U64(number + 2),
                    Val::String(format!("{text}|sync")),
                ]);
                Ok(())
            })
            .unwrap();
        let (state, input) = (order.clone(), expected.clone());
        provider(&mut linker, paths[1])
            .func_new_concurrent(member(paths[1]), move |accessor, _, params, results| {
                let (number, _) = input.lock().unwrap().clone().unwrap();
                let number = number + 2;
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
            })
            .unwrap();
        let (state, input) = (order.clone(), expected.clone());
        provider(&mut linker, paths[2])
            .func_new_concurrent(member(paths[2]), move |accessor, _, params, results| {
                let (_, text) = input.lock().unwrap().clone().unwrap();
                let text = format!("{text}|sync");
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
                    results[0] = Val::String(format!("{text}|async"));
                    finish(&state, true);
                    Ok(())
                })
            })
            .unwrap();
        for path in unused {
            if member(path) == "decorate" {
                provider(&mut linker, path)
                    .func_new(member(path), |_, _, _, _| {
                        Err(wasmtime::Error::msg("unused sync provider called"))
                    })
                    .unwrap();
            } else {
                provider(&mut linker, path)
                    .func_new_concurrent(member(path), |_, _, _, _| {
                        Box::pin(async {
                            Err(wasmtime::Error::msg("unused async provider called"))
                        })
                    })
                    .unwrap();
            }
        }
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(sync_calls.load(Ordering::SeqCst), 1);
        let function = if let Some((interface, name)) = export_path.split_once('#') {
            let (_, parent) = instance.get_export(&mut store, None, interface).unwrap();
            instance
                .get_export(&mut store, Some(&parent), name)
                .unwrap()
                .1
        } else {
            instance
                .get_export(&mut store, None, export_path)
                .unwrap()
                .1
        };
        let run = instance
            .get_typed_func::<(u64, String), ((u64, String),)>(&mut store, function)
            .unwrap();
        for index in 0..6 {
            let number = [9007199254740993, u64::MAX - 5, 0][index % 3];
            let text = format!("mixed{index}λ\0𝄞");
            let preferred = index % 2 == 1;
            *expected.lock().unwrap() = Some((number, text.clone()));
            order.starts.store(0, Ordering::SeqCst);
            order.label_first.store(preferred, Ordering::SeqCst);
            order.preferred_done.store(false, Ordering::SeqCst);
            order.finished.lock().unwrap().clear();
            store.set_fuel(10_000_000).unwrap();
            let output = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (number, text.clone())).await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(output, (number + 5, format!("{text}|sync|async|sync")));
            assert_eq!(*order.finished.lock().unwrap(), [preferred, !preferred]);
            assert_eq!(order.drops.load(Ordering::SeqCst), 2 * (index + 1));
            assert_eq!(sync_calls.load(Ordering::SeqCst), 2 * (index + 1) + 1);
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
                    capacity << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(order.collections.load(Ordering::SeqCst), 12);
        assert_eq!(sync_collections.load(Ordering::SeqCst), 13);
    }
}

#[test]
fn sync_values_and_async_futures_keep_native_data_initialization_and_both_orders() {
    execute_pair(
        "mixed-basic",
        WIT,
        ["decorate", "step", "label"],
        "run",
        &[],
    );
}
const OPERATIONS: &str = "interface operations { decorate:func(value:u64,text:string)->tuple<u64,string>; step:async func(value:u64)->u64; label:async func(value:string)->string; }";
const PUBLIC: &str = "export run:async func(value:u64,text:string)->tuple<u64,string>;";
#[test]
fn mixed_members_of_one_interface_keep_sync_values_and_pending_futures() {
    execute_pair(
        "mixed-interface",
        &format!(
            "package test:mixed-imports@1.0.0; {OPERATIONS} world api {{ import wire:operations; {PUBLIC} }}"
        ),
        ["wire#decorate", "wire#step", "wire#label"],
        "run",
        &[],
    );
}
#[test]
fn mixed_root_and_interface_calls_share_the_same_binding_environment() {
    execute_pair(
        "mixed-root-interface",
        &format!(
            "package test:mixed-imports; interface sync-ops {{ decorate:func(value:u64,text:string)->tuple<u64,string>; }} world api {{ import wire:sync-ops; import step:async func(value:u64)->u64; import label:async func(value:string)->string; {PUBLIC} }}"
        ),
        ["wire#decorate", "step", "label"],
        "run",
        &[],
    );
}
#[test]
fn separate_mixed_providers_keep_canonical_versioned_paths() {
    execute_pair(
        "mixed-canonical",
        &format!(
            "package test:mixed-imports@1.0.0; interface sync-ops {{ decorate:func(value:u64,text:string)->tuple<u64,string>; }} interface async-ops {{ step:async func(value:u64)->u64; label:async func(value:string)->string; }} world api {{ import sync-ops; import async-ops; {PUBLIC} }}"
        ),
        [
            "test:mixed-imports/sync-ops@1.0.0#decorate",
            "test:mixed-imports/async-ops@1.0.0#step",
            "test:mixed-imports/async-ops@1.0.0#label",
        ],
        "run",
        &[],
    );
}
#[test]
fn repeated_mixed_provider_aliases_keep_every_member_and_distinct_cells() {
    let wit = format!(
        "package test:mixed-imports@1.0.0; {OPERATIONS} world api {{ import left:operations; import right:operations; {PUBLIC} }}"
    );
    execute_pair(
        "mixed-alias-left",
        &wit,
        ["left#decorate", "right#step", "left#label"],
        "run",
        &["right#decorate", "left#step", "right#label"],
    );
    execute_pair(
        "mixed-alias-right",
        &wit,
        ["right#decorate", "left#step", "right#label"],
        "run",
        &["left#decorate", "right#step", "left#label"],
    );
}
#[test]
fn mixed_interface_and_member_metadata_preserve_external_ids_and_implements() {
    execute_pair(
        "mixed-external",
        &format!(
            r#"package test:mixed-imports@1.0.0;
    interface operations {{
      @external-id("urn:suss:mixed:decorate") decorate:func(value:u64,text:string)->tuple<u64,string>;
      @external-id("urn:suss:mixed:step") step:async func(value:u64)->u64;
      @external-id("urn:suss:mixed:label") label:async func(value:string)->string;
    }}
    world api {{ @external-id("urn:suss:mixed:wire") import wire:operations;
      @external-id("urn:suss:mixed:run") {PUBLIC} }}"#
        ),
        ["wire#decorate", "wire#step", "wire#label"],
        "run",
        &[],
    );
}
#[test]
fn mixed_root_imports_and_selected_export_interface_preserve_public_names() {
    execute_pair(
        "mixed-export-interface",
        r#"package test:mixed-imports;
    interface public { run:async func(value:u64,text:string)->tuple<u64,string>; }
    world api { import decorate:func(value:u64,text:string)->tuple<u64,string>;
      import step:async func(value:u64)->u64; import label:async func(value:string)->string;
      export service:public; }"#,
        ["decorate", "step", "label"],
        "service#run",
        &[],
    );
}

#[path = "support/mixed_authority.rs"]
mod mixed_authority;
#[test]
fn complete_mixed_schemas_and_mapping_authority_reject_before_user_macros() {
    mixed_authority::schemas_and_mapping_authority_precede_macros();
}
#[test]
fn mixed_runtime_phase_aliases_and_definitions_preserve_import_authority() {
    mixed_authority::runtime_phase_aliases_and_definitions_keep_authority();
}

#[path = "support/mixed_argument_guards.rs"]
mod mixed_argument_guards;
#[test]
fn every_mixed_import_validates_all_arguments_before_actual_transfer_allocation() {
    mixed_argument_guards::run();
}

#[path = "support/mixed_faults.rs"]
mod mixed_faults;
#[test]
fn mixed_native_and_recursive_release_faults_consume_store_without_source_recovery() {
    mixed_faults::run();
}
