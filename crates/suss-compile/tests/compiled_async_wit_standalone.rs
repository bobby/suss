//! Ordinary task futures need the continuation route even without async imports.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::OnceLock,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use wasmtime::{
    AsContextMut, Config, Engine, Store,
    component::{Component, Linker},
};
const WIT: &str = "package test:ordinary-standalone@1.0.0; world api {export run:async func(value:u64)->u64; export signal:func(value:u64)->bool;}";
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
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
fn drive<T, F: Future<Output = wasmtime::Result<T>>>(future: F) -> wasmtime::Result<T> {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if Instant::now() >= deadline {
                    return Err(wasmtime::Error::msg("standalone host driver deadline"));
                }
                std::thread::yield_now();
            }
        }
    }
}
fn artifact(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(path) = std::env::var_os("SUSS_STANDALONE_DATA_ARTIFACT_DIR") {
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            std::path::PathBuf::from(path).join(format!("{name}.wasm")),
            bytes,
        )
        .unwrap();
    }
}
fn execute(name: &str, body: &str, manual: bool) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&wit, WIT).unwrap();
    std::fs::write(&source,format!("(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]])) (def held nil) (def ^:export run (fn [value] {body})) (def ^:export signal (fn [value] (if (nil? held) false (suss.async/resolve! held value))))")).unwrap();
    let options = AotOptions::default();
    assert!(
        options.imports.is_empty()
            && options.async_imports.is_empty()
            && options.exports.is_empty()
    );
    println!(
        "public-file-aot ordinary-standalone case={name} compiler-source-sha256={} selected-async-imports=0 metadata-exports=true",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    artifact(&format!("ordinary-standalone-{name}"), &bytes);
    let component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(component.component_type().imports(engine()).count(), 0);
    assert_eq!(
        component
            .component_type()
            .exports(engine())
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["run", "signal"]
    );
    let mut store = Store::new(engine(), ());
    store.set_fuel(100_000_000).unwrap();
    let instance = match drive(Linker::new(engine()).instantiate_async(&mut store, &component)) {
        Ok(instance) => instance,
        Err(error) => {
            drop(store);
            panic!("{name}: failed Store consumed before Rust-only initialization error={error:#}");
        }
    };
    let run = instance
        .get_typed_func::<(u64,), (u64,)>(&mut store, "run")
        .unwrap();
    let signal = instance
        .get_typed_func::<(u64,), (bool,)>(&mut store, "signal")
        .unwrap();
    let mut signalled = false;
    let result = if manual {
        drive(store.run_concurrent(async |accessor| {
            let mut request = pin!(run.call_concurrent(accessor, (73,)));
            std::future::poll_fn(|context| match request.as_mut().poll(context) {
                Poll::Ready(result) => Poll::Ready(result),
                Poll::Pending => {
                    if !signalled {
                        match accessor.with(|mut access| signal.call(access.as_context_mut(), (4,)))
                        {
                            Ok((done,)) => signalled = done,
                            Err(error) => return Poll::Ready(Err(error)),
                        }
                    }
                    context.waker().wake_by_ref();
                    Poll::Pending
                }
            })
            .await
        }))
        .and_then(|result| result)
    } else {
        drive(run.call_async(&mut store, (73,)))
    };
    drop(store);
    let returned = match result {
        Ok((value,)) => value,
        Err(error) => panic!("{name}: failed Store consumed; Rust-only error={error:#}"),
    };
    assert_eq!(returned, if manual { 77 } else { 73 });
    if manual {
        assert!(signalled, "the pending source completion must be signaled");
    }
    println!(
        "ordinary-standalone case={name} value={returned} source-completion-signaled={signalled} no-host-imports=true"
    );
}
#[test]
fn plain_metadata_export_preserves_existing_non_suspending_body() {
    execute("plain", "value", false);
}
#[test]
fn nested_source_futures_execute_without_async_imports_or_owned_signatures() {
    execute("nested-future", "(future (await (future value)))", false);
}
#[test]
fn manual_source_completion_resumes_through_a_synchronous_export_without_imports() {
    execute(
        "manual-completion",
        "(future (let [gate (suss.async/completion)] (set! held gate) (+ value (await gate))))",
        true,
    );
}
