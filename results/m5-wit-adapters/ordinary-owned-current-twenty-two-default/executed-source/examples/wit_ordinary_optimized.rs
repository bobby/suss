//! Executing optional-Binaryen acceptance command; never silently skips a tool.
//! Run with SUSS_WASM_OPT set, then pass an artifact output directory.
use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};
fn drive<T>(future: impl Future<Output = wasmtime::Result<T>>) -> wasmtime::Result<T> {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if Instant::now() >= deadline {
                    return Err(wasmtime::Error::msg("optimized control host deadline"));
                }
                std::thread::yield_now();
            }
        }
    }
}
fn main() {
    use sha2::{Digest, Sha256};
    let output = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("usage: wit_ordinary_optimized ARTIFACT_DIRECTORY"),
    );
    std::fs::create_dir_all(&output).unwrap();
    let binaryen = std::env::var_os("SUSS_WASM_OPT")
        .expect("SUSS_WASM_OPT is required: this acceptance command never skips unavailable tools");
    let version = std::process::Command::new(&binaryen)
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    println!(
        "binaryen={}",
        String::from_utf8_lossy(&version.stdout).trim()
    );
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
    let engine = Engine::new(&config).unwrap();
    let selected = std::env::args().nth(2);
    let mut executed = 0;
    for (case, interface, optimize, future) in [
        ("plain-root-unoptimized", false, false, false),
        ("plain-root-optimized", false, true, false),
        ("plain-interface-optimized", true, true, false),
        ("future-unoptimized", false, false, true),
        ("future-optimized-rejected", false, true, true),
    ] {
        if selected.as_deref().is_some_and(|name| name != case) {
            continue;
        }
        executed += 1;
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("app.sus");
        let wit = temp.path().join("api.wit");
        let body = if future {
            "(future (set! ticks (inc ticks)) (await (future (+ value ticks))))"
        } else {
            "(do (set! ticks (inc ticks)) (+ value ticks))"
        };
        std::fs::write(&source,format!("(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]])) (def initialized 0) (def marker (do (set! initialized (inc initialized)) initialized)) (def ticks 0) (def ^:export run (fn [value] {body})) (def ^:export calls (fn [] ticks)) (def ^:export init-count (fn [] initialized))")).unwrap();
        let functions =
            "run:async func(value:u64)->u64; calls:func()->u32; init-count:func()->u32;";
        std::fs::write(&wit,if interface{format!("package test:ordinary-optimized@1.0.0; interface service {{{functions}}} world api {{export public:service;}}")}
   else{format!("package test:ordinary-optimized@1.0.0; world api {{export run:async func(value:u64)->u64; export calls:func()->u32; export init-count:func()->u32;}}")}).unwrap();
        let options = AotOptions {
            optimize,
            exports: if interface {
                ["run", "calls", "init-count"]
                    .into_iter()
                    .map(|name| (format!("public#{name}"), Symbol::namespaced("app", name)))
                    .collect()
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        println!(
            "ordinary-optimized case={case} compiler-source-sha256={} optimize={optimize} source-future={future}",
            suss_compile::compiler_source_sha256()
        );
        let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        println!(
            "artifact=ordinary-optimized-{case} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        std::fs::write(
            output.join(format!("ordinary-optimized-{case}.wasm")),
            &bytes,
        )
        .unwrap();
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(component.component_type().imports(&engine).count(), 0);
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance =
            match drive(Linker::<()>::new(&engine).instantiate_async(&mut store, &component)) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    panic!("whole Store consumed before initialization trace: {error:#}")
                }
            };
        let parent = interface.then(|| {
            instance
                .get_export_index(&mut store, None, "public")
                .unwrap()
        });
        let index = instance
            .get_export_index(&mut store, parent.as_ref(), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(u64,), (u64,)>(&mut store, index)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, parent.as_ref(), "calls")
            .unwrap();
        let calls = instance
            .get_typed_func::<(), (u32,)>(&mut store, index)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, parent.as_ref(), "init-count")
            .unwrap();
        let init = instance
            .get_typed_func::<(), (u32,)>(&mut store, index)
            .unwrap();
        let result = (|| -> wasmtime::Result<usize> {
            for (step, value) in [73, u64::MAX - 7, 9_007_199_254_740_993]
                .into_iter()
                .enumerate()
            {
                store.set_fuel(100_000_000)?;
                let (actual,) = drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (value,)).await
                }))??;
                assert_eq!(actual, value + step as u64 + 1);
                assert_eq!(calls.call(&mut store, ())?.0, step as u32 + 1);
                assert_eq!(init.call(&mut store, ())?.0, 1);
                drive(store.gc_async(None))?;
            }
            Ok(3)
        })();
        drop(store);
        if future && optimize {
            let error = result
                .expect_err("optimized legacy bridge must not claim source-future scheduling");
            println!(
                "ordinary-optimized actual-trap={:?} diagnostic={error:#}",
                error.downcast_ref::<wasmtime::Trap>()
            );
            assert!(matches!(
                error.downcast_ref::<wasmtime::Trap>(),
                Some(wasmtime::Trap::UncaughtException)
            ));
            let diagnostic = format!("{error:?}");
            assert!(
                diagnostic.contains("uncaught exception propagated out of component"),
                "{diagnostic}"
            );
            println!(
                "ordinary-optimized case={case} validated=true actual-legacy-rejection=true whole-store-consumed-before-trace=true no-post-error-guest-reentry=true"
            );
        } else {
            let count = result.unwrap_or_else(|error| {
                panic!("whole Store consumed before Rust-only trace: {error:#}")
            });
            println!(
                "ordinary-optimized case={case} actual-calls={count} exact-wide-values=true once-only-init=true live-effects=true checked-return-GC={count} imports=0"
            );
        }
    }
    assert!(executed > 0, "unknown selected optimized case");
}
