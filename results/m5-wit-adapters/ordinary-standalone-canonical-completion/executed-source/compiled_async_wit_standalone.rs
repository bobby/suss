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
    Config, Engine, Store,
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
fn core_modules(bytes: &[u8]) -> Vec<&[u8]> {
    let (mut depth, mut result) = (0, Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    result
                        .push(&bytes[unchecked_range.start as usize..unchecked_range.end as usize]);
                }
                depth += 1;
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    result
}
fn canonical_completion_caller(source: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let template = include_bytes!("fixtures/canonical_standalone_completion.wasm");
    artifact("ordinary-standalone-completion-template", template);
    let (mut component, mut depth, mut inserted) = (wasm_encoder::Component::new(), 0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    component.section(&RawSection { id, data: source });
                    inserted += 1;
                } else {
                    component.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    let bytes = component.finish();
    assert_eq!(inserted, 1);
    assert_eq!(core_modules(template).len(), 2);
    assert_eq!(core_modules(&bytes), core_modules(template));
    assert_eq!(
        bytes
            .windows(source.len())
            .filter(|candidate| *candidate == source)
            .count(),
        1
    );
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    artifact("ordinary-standalone-completion-caller", &bytes);
    bytes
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
    let source_component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(
        source_component.component_type().imports(engine()).count(),
        0
    );
    assert_eq!(
        source_component
            .component_type()
            .exports(engine())
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["run", "signal"]
    );
    let bytes = if manual {
        canonical_completion_caller(&bytes)
    } else {
        bytes
    };
    let component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(component.component_type().imports(engine()).count(), 0);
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
    // The actual canonical guest caller starts the pending source subtask,
    // signals through the selected synchronous export and awaits its receipt.
    // No self-waking native polling loop competes with guest scheduling.
    let result = drive(run.call_async(&mut store, (73,)));
    drop(store);
    let returned = match result {
        Ok((value,)) => value,
        Err(error) => panic!("{name}: failed Store consumed; Rust-only error={error:#}"),
    };
    assert_eq!(returned, if manual { 77 } else { 73 });
    println!(
        "ordinary-standalone case={name} value={returned} canonical-source-signal={manual} no-host-imports=true"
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
