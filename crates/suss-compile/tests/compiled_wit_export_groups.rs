//! Multiple pending exports must share initialization and keep call state separate.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex, OnceLock},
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
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_map(true)
            .wasm_component_model_fixed_length_lists(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&c).unwrap()
    })
}
struct ThreadWake(std::thread::Thread);
impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let w = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut cx = Context::from_waker(&w);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < end,
                    "concurrent exports stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(1));
            }
        }
    }
}
#[derive(Default)]
struct Trace {
    starts: Vec<u32>,
    done: Vec<u32>,
    drops: Vec<u32>,
    wakers: Vec<Waker>,
    order: [u32; 4],
    allow: bool,
}
fn artifact(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(path) = std::env::var_os("SUSS_EXPORT_GROUP_ARTIFACT_DIR") {
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            std::path::PathBuf::from(path).join(format!("{name}.wasm")),
            bytes,
        )
        .unwrap();
    }
}
fn exercise(bytes: &[u8], source: bool, observed: bool) {
    let component = Component::new(engine(), bytes).unwrap();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let state = trace.clone();
    let mut linker = Linker::new(engine());
    linker
        .root()
        .func_new_concurrent("increment", move |accessor, _, params, results| {
            let [Val::U32(value)] = params else {
                panic!("native u32 argument")
            };
            let value = *value;
            let mut s = state.lock().unwrap();
            s.starts.push(value);
            for w in s.wakers.drain(..) {
                w.wake();
            }
            drop(s);
            let state = state.clone();
            Box::pin(async move {
                struct Op(u32, Arc<Mutex<Trace>>);
                impl Drop for Op {
                    fn drop(&mut self) {
                        self.1.lock().unwrap().drops.push(self.0);
                    }
                }
                let _op = Op(value, state.clone());
                let mut first = true;
                std::future::poll_fn(|cx| {
                    let mut s = state.lock().unwrap();
                    if first {
                        first = false;
                        s.wakers.push(cx.waker().clone());
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                    if s.starts.len() == 4 && s.allow && s.order[s.done.len()] == value {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                accessor
                    .with(|mut access| access.as_context_mut().gc(None))
                    .unwrap();
                results[0] = Val::U32(value + 100);
                let mut s = state.lock().unwrap();
                s.done.push(value);
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                Ok(())
            })
        })
        .unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(100_000_000).unwrap();
    let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
    let run = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "run")
        .unwrap();
    let alt = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "run-alt")
        .or_else(|_| instance.get_typed_func::<(u32,), (u32,)>(&mut store, "run"))
        .unwrap();
    let count = source.then(|| {
        instance
            .get_typed_func::<(), (u32,)>(&mut store, "count")
            .unwrap()
    });
    let memory = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
            .unwrap()
    });
    let operations = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
            .unwrap()
    });
    let drivers = if observed {
        (0..if source { 2 } else { 1 })
            .map(|i| {
                let name = if i == 0 {
                    "async-retirement-stats".to_owned()
                } else {
                    format!("async-retirement-stats-{i}")
                };
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, &name)
                    .unwrap()
            })
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    for (round, order) in [[4u32, 3, 2, 1], [1, 3, 2, 4]].into_iter().enumerate() {
        {
            let mut s = trace.lock().unwrap();
            *s = Trace {
                order,
                allow: !(source || observed),
                ..Default::default()
            };
        }
        store.set_fuel(100_000_000).unwrap();
        let values = drive(store.run_concurrent(async |accessor| {
            let mut a = pin!(run.call_concurrent(accessor, (1,)));
            let mut b = pin!(run.call_concurrent(accessor, (2,)));
            let mut c = pin!(run.call_concurrent(accessor, (3,)));
            let mut d = pin!(alt.call_concurrent(accessor, (4,)));
            let mut control = pin!(async {
                let value = if let Some(count) = &count {
                    Some(count.call_concurrent(accessor, ()).await.unwrap().0)
                } else {
                    None
                };
                if observed {
                    assert_ne!(
                        memory
                            .as_ref()
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        0,
                        "pending canonical frames remain live"
                    );
                    assert_eq!(
                        operations
                            .as_ref()
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (64u64 << 32) | 4,
                        "four live native operations share one bounded journal"
                    );
                    for (i, driver) in drivers.iter().enumerate() {
                        assert_eq!(
                            driver.call_concurrent(accessor, ()).await.unwrap().0,
                            if source {
                                if i == 0 { 3 } else { 1 }
                            } else {
                                4
                            },
                            "each driver's pending roots remain live"
                        );
                    }
                }
                value
            });
            let mut control_done = !(source || observed);
            let mut values = [None; 4];
            std::future::poll_fn(|cx| {
                for (i, f) in [&mut a, &mut b, &mut c, &mut d].into_iter().enumerate() {
                    if values[i].is_none() {
                        if let Poll::Ready(v) = f.as_mut().poll(cx) {
                            values[i] = Some(v.unwrap().0);
                        }
                    }
                }
                if !control_done && trace.lock().unwrap().starts.len() == 4 {
                    if let Poll::Ready(value) = control.as_mut().poll(cx) {
                        assert_eq!(
                            value,
                            source.then_some(4 * (round as u32 + 1)),
                            "sync export sees shared state while four async exports remain pending"
                        );
                        control_done = true;
                        let mut s = trace.lock().unwrap();
                        assert!(s.done.is_empty());
                        s.allow = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                }
                if values.iter().all(Option::is_some) {
                    assert!(control_done);
                    Poll::Ready(values.map(Option::unwrap))
                } else {
                    Poll::Pending
                }
            })
            .await
        }))
        .unwrap();
        assert_eq!(
            values,
            if source {
                [111, 112, 113, 124]
            } else {
                [101, 102, 103, 104]
            }
        );
        let s = trace.lock().unwrap();
        assert_eq!(s.done, order);
        let mut drops = s.drops.clone();
        drops.sort();
        assert_eq!(drops, [1, 2, 3, 4]);
        println!(
            "export-context source={source} round={round} order={order:?} results={values:?} actual-drops={drops:?}"
        );
        drop(s);
        store.gc(None).unwrap();
        if observed {
            assert_eq!(
                drive(memory.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0,
                0,
                "retired canonical memory"
            );
            assert_eq!(
                drive(operations.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0,
                64u64 << 32,
                "zero operation roots in bounded slots"
            );
            for driver in &drivers {
                assert_eq!(
                    drive(driver.call_async(&mut store, ())).unwrap().0,
                    0,
                    "retired driver state"
                );
            }
            println!(
                "export-context retired-memory=0 operations=0 driver-roots=0 drivers={} slots=64",
                drivers.len()
            );
        }
    }
}
#[test]
fn canonical_context_zero_keeps_same_and_distinct_export_calls_separate() {
    // Executing low-level ABI reference only: this component contains no Suss code.
    let bytes = include_bytes!("fixtures/concurrent_context_zero.wasm");
    artifact("context-zero-reference", bytes);
    exercise(bytes, false, false);
}
#[test]
fn public_context_one_is_reserved_in_the_pinned_runtime() {
    let bytes = include_bytes!("fixtures/concurrent_context_one_reserved.wasm");
    artifact("context-one-rejected", bytes);
    let error = Component::new(engine(), bytes)
        .err()
        .expect("reserved immediate must reject before native execution");
    assert!(
        format!("{error:#}").contains("context.get` immediate must be zero"),
        "{error:#}"
    );
    println!("context-one diagnostic={error:#}");
}
#[test]
fn public_aot_mixed_exports_overlap_and_share_one_source_environment() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&wit,r#"package test:export-groups;world api {import increment:async func(value:u32)->u32;export run:async func(value:u32)->u32;export run-alt:async func(value:u32)->u32;export count:func()->u32;}"#).unwrap();
    std::fs::write(&source,r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized)) (def calls 0)
(defn count-calls [] calls)
(defn run [value] (future (if (== marker 1) nil (throw "initialization replay")) (set! calls (+ calls 1)) (+ (await (host/increment value)) 10)))
(defn run-alt [value] (future (if (== marker 1) nil (throw "initialization replay")) (set! calls (+ calls 1)) (+ (await (host/increment value)) 20)))"#).unwrap();
    let options = AotOptions {
        exports: vec![
            ("run".into(), Symbol::namespaced("app", "run")),
            ("run-alt".into(), Symbol::namespaced("app", "run-alt")),
            ("count".into(), Symbol::namespaced("app", "count-calls")),
        ],
        async_imports: vec![AsyncImportMapping {
            wit_name: "increment".into(),
            source: Symbol::namespaced("host", "increment"),
        }],
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact("export-groups-public-original", &bytes);
    exercise(&bytes, true, false);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&bytes));
    artifact("export-groups-public-observed", &observed);
    exercise(&observed, true, true);
}

#[test]
fn public_aot_same_export_keeps_overlapping_invocations_separate() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&wit, "package test:overlap;world api {import increment:async func(value:u32)->u32;export run:async func(value:u32)->u32;}").unwrap();
    std::fs::write(&source, r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [value] (future (await (host/increment value))))"#).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "increment".into(),
            source: Symbol::namespaced("host", "increment"),
        }],
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact("same-export-public-original", &bytes);
    exercise(&bytes, false, false);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&bytes));
    artifact("same-export-public-observed", &observed);
    exercise(&observed, false, true);
}

#[path = "support/export_values.rs"]
mod export_values;

#[path = "support/export_mapping_checks.rs"]
mod export_mapping_checks;

#[path = "support/export_sync_only.rs"]
mod export_sync_only;

#[path = "support/export_cancellation.rs"]
mod export_cancellation;

#[path = "support/export_source_cancel.rs"]
mod export_source_cancel;

#[path = "support/export_fairness.rs"]
mod export_fairness;

#[path = "support/export_rust_consumer.rs"]
mod export_rust_consumer;

#[path = "support/export_shapes.rs"]
mod export_shapes;

#[path = "support/export_metadata.rs"]
mod export_metadata;

#[path = "support/export_argument_guards.rs"]
mod export_argument_guards;
