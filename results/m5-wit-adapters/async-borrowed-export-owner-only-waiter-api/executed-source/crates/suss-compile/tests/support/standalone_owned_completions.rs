//! Passive Source completions must wake the owned export driver without I/O.
use super::{Counter, artifact, async_owned_result_stats, async_ownership_stats, canonical_stats};
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};
#[path = "standalone_owned_wake_stats.rs"]
mod wake_stats;
const PROVIDER: &str = "test:owned-completion/storage@1.0.0";
const WIT: &str = r#"package test:owned-completion@1.0.0;
interface storage { resource counter; }
world api {
 import storage; use storage.{counter};
 export run:async func(owner:own<counter>)->own<counter>;
 export direct:async func(owner:own<counter>)->own<counter>;
 export signal:func(value:u32)->bool;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held nil) (def current nil) (def completed 0)
(defn run [owner]
 (set! held nil) (set! current nil)
 (future (let [gate (suss.async/completion)]
  (set! held gate) (await gate) (set! completed (inc completed)) owner)))
(defn direct [owner]
 (let [gate (suss.async/completion)] (set! held gate) (set! current owner) gate))
(defn signal [ignored]
 (if (= ignored 0)
  (do (set! held nil) (set! current nil) false)
  (if (= ignored 1) (not (nil? held))
   (if (nil? held) false
    (let [before completed done (suss.async/resolve! held current)]
     (assert (= before completed)) (assert (false? (suss.async/resolve! held nil))) done)))))"#;
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&c).unwrap()
    })
}
fn drive<T, F: Future<Output = wasmtime::Result<T>>>(future: F) -> wasmtime::Result<T> {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if Instant::now() >= until {
                    return Err(wasmtime::Error::msg(
                        "owned passive completion driver deadline",
                    ));
                }
                std::thread::yield_now();
            }
        }
    }
}
#[test]
fn passive_source_completions_return_exact_owned_backings_without_async_imports() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["run", "direct", "signal"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "owned-passive-completions compiler-source-sha256={} async-imports=0 source-signal=true",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = wake_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    let mut failures = Vec::new();
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("owned-passive-source-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [PROVIDER]
        );
        for export in ["run", "direct"] {
            let drops = Arc::new(AtomicUsize::new(0));
            let mut store = Store::new(engine(), ResourceTable::new());
            store.set_fuel(100_000_000).unwrap();
            let mut linker = Linker::<ResourceTable>::new(engine());
            linker
                .instance(PROVIDER)
                .unwrap()
                .resource(
                    "counter",
                    ResourceType::host::<Box<Counter>>(),
                    |mut store, rep| {
                        drop(
                            store
                                .data_mut()
                                .delete(Resource::<Box<Counter>>::new_own(rep))?,
                        );
                        Ok(())
                    },
                )
                .unwrap();
            let instance = match drive(linker.instantiate_async(&mut store, &component)) {
                Ok(instance) => instance,
                Err(error) => {
                    drop(store);
                    failures.push(format!(
                        "{observe}/{export}: failed Store consumed; initialization {error:#}"
                    ));
                    continue;
                }
            };
            let call = instance
                .get_typed_func::<(Resource<Box<Counter>>,), (Resource<Box<Counter>>,)>(
                    &mut store, export,
                )
                .unwrap();
            let signal = instance
                .get_typed_func::<(u32,), (bool,)>(&mut store, "signal")
                .unwrap();
            let mut failure = None;
            let mut started = 0usize;
            let mut completed = 0usize;
            let mut peak_rep = 0u32;
            for scope in 0..64usize {
                store.set_fuel(100_000_000).unwrap();
                match signal.call(&mut store, (0,)) {
                    Ok((cleared,)) => assert!(!cleared),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
                let value = [u64::MAX, 9_007_199_254_740_993, 0][scope % 3]
                    .wrapping_sub((scope / 3) as u64);
                let counter = Box::new(Counter {
                    value,
                    drops: drops.clone(),
                });
                let address = (&*counter as *const Counter) as usize;
                let owner = store.data_mut().push(counter).unwrap();
                peak_rep = peak_rep.max(owner.rep());
                started += 1;
                let mut signalled = false;
                let mut pending_gc = false;
                let outcome = drive(store.run_concurrent(async |accessor| {
                    let mut pending = pin!(call.call_concurrent(accessor, (owner,)));
                    std::future::poll_fn(|context| match pending.as_mut().poll(context) {
                        Poll::Ready(result) => Poll::Ready(result),
                        Poll::Pending => {
                            if !signalled {
                                // Probe only publishes availability. Since held was cleared
                                // before entry, true proves this invocation created its gate.
                                let ready = match accessor
                                    .with(|mut access| signal.call(access.as_context_mut(), (1,)))
                                {
                                    Ok((ready,)) => ready,
                                    Err(error) => return Poll::Ready(Err(error)),
                                };
                                if ready {
                                    if !pending_gc {
                                        if let Err(error) = accessor
                                            .with(|mut access| access.as_context_mut().gc(None))
                                        {
                                            return Poll::Ready(Err(error));
                                        }
                                        pending_gc = true;
                                    }
                                    match accessor.with(|mut access| {
                                        signal.call(access.as_context_mut(), (2,))
                                    }) {
                                        Ok((done,)) => signalled = done,
                                        Err(error) => return Poll::Ready(Err(error)),
                                    }
                                }
                            }
                            context.waker().wake_by_ref();
                            Poll::Pending
                        }
                    })
                    .await
                }))
                .and_then(|value| value);
                let returned = match outcome {
                    Ok((value,)) => value,
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                };
                assert!(
                    signalled && pending_gc,
                    "each scope must actually suspend and collect before settlement"
                );
                let counter = store.data_mut().delete(returned).unwrap();
                assert_eq!(counter.value, value);
                assert_eq!((&*counter as *const Counter) as usize, address);
                drop(counter);
                completed += 1;
                if let Err(error) = drive(store.gc_async(None)) {
                    failure = Some(error);
                    break;
                }
                if observe {
                    for name in [
                        "canonical-stats",
                        "async-ownership-stats",
                        "owned-result-stats",
                    ] {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        match f.call(&mut store, ()) {
                            Ok((live,)) => assert_eq!(live, 0, "{name} scope{scope}"),
                            Err(error) => {
                                failure = Some(error);
                                break;
                            }
                        }
                    }
                    if failure.is_some() {
                        break;
                    }
                    for name in [
                        "async-retirement-stats",
                        "async-retirement-stats-1",
                        "wake-stats",
                    ] {
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap();
                        match f.call(&mut store, ()) {
                            Ok((live,)) => assert_eq!(live, 0, "{name} scope{scope}"),
                            Err(error) => {
                                failure = Some(error);
                                break;
                            }
                        }
                    }
                    if failure.is_some() {
                        break;
                    }
                }
                assert!(store.data().is_empty());
                assert_eq!(drops.load(Ordering::SeqCst), started);
            }
            drop(store);
            assert_eq!(
                drops.load(Ordering::SeqCst),
                started,
                "all backing retirement precedes Rust-only trace"
            );
            if let Some(error) = failure {
                failures.push(format!("{observe}/{export}: whole failed Store consumed before Rust-only trace; started={started} completed={completed} backing-drops={} error={error:#}",drops.load(Ordering::SeqCst)));
            } else {
                assert_eq!(completed, 64);
                assert_eq!(peak_rep, 0, "one reused native slot");
                println!(
                    "owned-passive-completion observed={observe} export={export} scopes={completed} checked-Pending-GC={completed} checked-return-GC={completed} exact-address=true exact-u64=true backing-drops={started} native-slots=1 healthy-wake-driver-canonical-lease=0-if-observed"
                );
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
