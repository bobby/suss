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
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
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
(defn run [value text]
 (future
  (if (and (== initialized 1) (= marker [2 "startup|sync"])) nil (throw "initializer replay or sync binding unavailable"))
  (if (and sync-guarded async-guarded) nil (throw "mapped initializer replacement accepted"))
  (with-redefs [host/decorate nil host/step nil host/label nil]
    (if (and (nil? host/decorate) (nil? host/step) (nil? host/label)) nil (throw "invocation rebinding failed")))
  (let [input (host/decorate value text)
        number (host/step (nth input 0))
        label (host/label (nth input 1))]
    (host/decorate (await number) (await label)))))"#;
#[test]
fn sync_values_and_async_futures_keep_native_data_initialization_and_both_orders() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![("decorate".into(), Symbol::namespaced("host", "decorate"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "label".into(),
                source: Symbol::namespaced("host", "label"),
            },
            AsyncImportMapping {
                wit_name: "step".into(),
                source: Symbol::namespaced("host", "step"),
            },
        ],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("mixed-basic-{kind}");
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
        assert_eq!(names, ["decorate", "label", "step"]);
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
        linker
            .root()
            .func_new("decorate", move |mut context, _, params, results| {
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
        linker
            .root()
            .func_new_concurrent("step", move |accessor, _, params, results| {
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
        linker
            .root()
            .func_new_concurrent("label", move |accessor, _, params, results| {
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
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(sync_calls.load(Ordering::SeqCst), 1);
        let run = instance
            .get_typed_func::<(u64, String), ((u64, String),)>(&mut store, "run")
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
                    128u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(order.collections.load(Ordering::SeqCst), 12);
        assert_eq!(sync_collections.load(Ordering::SeqCst), 13);
    }
}
