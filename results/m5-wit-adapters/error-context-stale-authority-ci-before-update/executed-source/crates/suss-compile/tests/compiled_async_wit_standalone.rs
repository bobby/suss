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
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
#[path = "support/standalone_ordinary_completions.rs"]
mod completions;
#[path = "support/standalone_ordinary_faults.rs"]
mod faults;
#[path = "support/standalone_ordinary_guards.rs"]
mod guards;
#[path = "support/standalone_ordinary_rust.rs"]
mod generated;
#[path = "support/standalone_ordinary_cancel.rs"]
mod manual_cancel;
#[path = "support/standalone_ordinary_shapes.rs"]
mod shapes;
#[path = "support/standalone_wake_stats.rs"]
mod wake_stats;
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
            .wasm_component_model_map(true)
            .wasm_component_model_fixed_length_lists(true)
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
fn canonical_completion_caller(source: &[u8], case: &str) -> Vec<u8> {
    use wasm_encoder::*;
    let template = include_bytes!("fixtures/canonical_standalone_completion.wasm");
    artifact(&format!("ordinary-standalone-{case}-template"), template);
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
    artifact(&format!("ordinary-standalone-{case}-caller"), &bytes);
    bytes
}
fn execute(name: &str, body: &str, manual: bool, expected: u64, native: bool, observed: bool) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&wit, WIT).unwrap();
    std::fs::write(&source,format!("(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]])) (def held nil) (def finished 0) (def ^:export run (fn [value] {body})) (def ^:export signal (fn [value] (if (nil? held) false (let [before finished done (suss.async/resolve! held value)] (assert (= finished before)) (assert (false? (suss.async/resolve! held 999))) done))))")).unwrap();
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
    let bytes = if observed {
        let observed = wake_stats::instrument(&bytes);
        artifact(&format!("ordinary-standalone-{name}-observed"), &observed);
        observed
    } else {
        bytes
    };
    let bytes = if manual && !native {
        canonical_completion_caller(&bytes, name)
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
    let result = if native {
        let signal = instance
            .get_typed_func::<(u64,), (bool,)>(&mut store, "signal")
            .unwrap();
        let stats = if observed {
            ["wake-stats", "driver-stats"]
                .iter()
                .map(|name| {
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut outcome = Ok((0,));
        for round in 0..64u64 {
            // Alternate wide and small independently chosen values. Each scope
            // must actually wait and signal; default fuel is reset per scope.
            let value = if round % 2 == 0 {
                9007199254740993 + round
            } else {
                73 + round
            };
            store.set_fuel(100_000_000).unwrap();
            let mut signalled = false;
            outcome = drive(store.run_concurrent(async |accessor| {
                let mut request = pin!(run.call_concurrent(accessor, (value,)));
                std::future::poll_fn(|context| match request.as_mut().poll(context) {
                    Poll::Ready(result) => Poll::Ready(result),
                    Poll::Pending => {
                        if !signalled {
                            match accessor
                                .with(|mut access| signal.call(access.as_context_mut(), (4,)))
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
            .and_then(|value| value);
            if outcome.is_err() {
                break;
            }
            assert!(signalled, "scope {round} must signal a Pending completion");
            assert_eq!(outcome.as_ref().unwrap().0, value + 4);
            if let Err(error) = drive(store.gc_async(None)) {
                outcome = Err(error);
                break;
            }
            for stats in &stats {
                match stats.call(&mut store, ()) {
                    Ok((live,)) => assert_eq!(
                        live, 0,
                        "healthy scope {round} must retire wake and driver roots"
                    ),
                    Err(error) => {
                        outcome = Err(error);
                        break;
                    }
                }
            }
            if outcome.is_err() {
                break;
            }
        }
        outcome
    } else {
        drive(run.call_async(&mut store, (73,)))
    };
    drop(store);
    let returned = match result {
        Ok((value,)) => value,
        Err(error) => panic!("{name}: failed Store consumed; Rust-only error={error:#}"),
    };
    assert_eq!(returned, expected);
    println!(
        "ordinary-standalone case={name} value={returned} manual-source-signal={manual} native-caller={native} observed={observed} no-host-imports=true"
    );
}
#[test]
fn plain_metadata_export_preserves_existing_non_suspending_body() {
    execute("plain", "value", false, 73, false, false);
}
#[test]
fn nested_source_futures_execute_without_async_imports_or_owned_signatures() {
    execute(
        "nested-future",
        "(future (await (future value)))",
        false,
        73,
        false,
        false,
    );
}
#[test]
fn manual_source_completion_resumes_through_a_synchronous_export_without_imports() {
    execute(
        "manual-completion",
        "(future (let [gate (suss.async/completion)] (set! held gate) (+ value (await gate))))",
        true,
        77,
        false,
        false,
    );
}

#[test]
fn directly_returned_completion_is_woken_without_an_await_registration() {
    execute(
        "direct-completion",
        "(let [gate (suss.async/completion)] (set! held gate) gate)",
        true,
        4,
        false,
        false,
    );
}
#[test]
fn native_caller_signals_pending_source_work_and_retires_wake_endpoints() {
    for observed in [false, true] {
        execute(
            if observed {
                "native-observed"
            } else {
                "native-original"
            },
            "(future (let [gate (suss.async/completion)] (set! held gate) (let [result (+ value (await gate))] (set! finished (inc finished)) result)))",
            true,
            140,
            true,
            observed,
        );
    }
}
