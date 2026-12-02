//! Compatibility and pre-Macro checks on the ordinary export-only route.
use super::{artifact, canonical_stats, drive, engine, wake_stats};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
#[test]
fn ordinary_standalone_selection_rejects_before_effectful_source_macros() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source,"(ns app) (defmacro explode [] (throw \"ordinary-macro-must-not-run\")) (explode) (defn run [] (suss.async/future* 73))").unwrap();
    let root = "package test:standalone-guard; world api { export run:async func()->u32; }";
    let named = "package test:standalone-guard; interface service {run:async func()->u32;} world api {export public:service;}";
    let mapping = |path: &str| vec![(path.to_owned(), Symbol::namespaced("app", "run"))];
    // Correct explicit and retained-shorthand selections reach the throwing Macro.
    for exports in [mapping("run"), Vec::new()] {
        std::fs::write(&wit, root).unwrap();
        let error = compile_file_with_options(
            &source,
            &wit,
            Some("api"),
            &[],
            &AotOptions {
                exports,
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("Compiled macro expansion failed"),
            "valid selection must reach user Macro: {error}"
        );
    }
    let borrowed = "package test:standalone-guard; interface storage {resource counter;} world api {import storage; use storage.{counter}; export run:async func(value:borrow<counter>)->u32;}";
    // Incoming async borrows now have their own adapters. A complete selection
    // must reach the same throwing Macro as the ordinary positive witnesses.
    std::fs::write(&wit, borrowed).unwrap();
    let error = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: mapping("run"),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        error.contains("Compiled macro expansion failed"),
        "supported borrowed selection did not reach Macro: {error}"
    );
    println!(
        "ordinary-selection label=borrowed-resource supported=true reached-Macro=true diagnostic={error}"
    );
    std::fs::write(&wit, root.replace("->u32", "->error-context")).unwrap();
    let witness = compile_file_with_options(&source, &wit, Some("api"), &[], &AotOptions {
        exports: mapping("run"), ..Default::default()
    }).unwrap_err();
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported error-context result must reach Macro: {witness}");
    println!("ordinary-selection label=error-context-value supported=true reached-Macro=true runtime-execution=false");
    let cases = vec![
        (
            "wrong-root-path",
            root.to_owned(),
            mapping("missing"),
            "export mapping does not name the selected callable path",
        ),
        (
            "duplicate-root-mapping",
            root.to_owned(),
            [mapping("run"), mapping("run")].concat(),
            "export mappings must name every selected callable exactly once",
        ),
        (
            "unqualified-source",
            root.to_owned(),
            vec![("run".to_owned(), Symbol::new("run"))],
            "qualified source vars",
        ),
        (
            "missing-interface-mapping",
            named.to_owned(),
            Vec::new(),
            "export mapping does not name the selected callable path",
        ),
        (
            "unqualified-interface-path",
            named.to_owned(),
            mapping("run"),
            "export mapping does not name the selected callable path",
        ),
        (
            "future-value",
            root.replace("->u32", "->future<u32>"),
            mapping("run"),
            "future boundary adapters remain unimplemented",
        ),
        (
            "stream-value",
            root.replace("->u32", "->stream<u32>"),
            mapping("run"),
            "stream boundary adapters remain unimplemented",
        ),
        (
            "future-error-context-value",
            root.replace("->u32", "->future<error-context>"),
            mapping("run"),
            "future boundary adapters remain unimplemented",
        ),
        (
            "unused-future",
            named.replace(
                "interface service {",
                "interface service {type unused = future<u32>;",
            ),
            mapping("public#run"),
            "future boundary adapters remain unimplemented",
        ),
    ];
    for (label, selected, exports, expected) in cases {
        std::fs::write(&wit, selected).unwrap();
        let error = compile_file_with_options(
            &source,
            &wit,
            Some("api"),
            &[],
            &AotOptions {
                exports,
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(expected),
            "{label}: expected {expected}: {error}"
        );
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: premature Macro effect: {error}"
        );
        println!("ordinary-selection label={label} rejected-before-Macro=true diagnostic={error}");
    }
}
#[test]
fn retained_export_metadata_reads_mutable_vars_and_runs_initializers_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&wit,"package test:standalone-mutable; world api {export run:async func(value:u32)->u32; export install:func(mode:u32); export snapshot:func()->tuple<u32,u32>;}").unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def initialized 0) (def marker (do (set! initialized (inc initialized)) initialized))
(def ticks 0)
(def ^:export run (fn [value] (set! ticks (inc ticks)) (+ value marker)))
(def ^:export install (fn [mode]
 (set! run (if (= mode 0)
  (fn [value] (set! ticks (inc ticks)) (+ value marker))
  (fn [value] (future (set! ticks (inc ticks)) (await (future (+ value 10))))))) nil))
(def ^:export snapshot (fn [] [initialized ticks]))"#,
    )
    .unwrap();
    let options = AotOptions::default();
    assert!(
        options.exports.is_empty()
            && options.imports.is_empty()
            && options.async_imports.is_empty()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = wake_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("ordinary-mutable-observed-{observe}"), &bytes);
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(component.component_type().imports(engine()).count(), 0);
        let mut exports = component
            .component_type()
            .exports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        exports.sort();
        assert_eq!(
            exports,
            if observe {
                vec![
                    "canonical-stats",
                    "driver-stats",
                    "install",
                    "run",
                    "snapshot",
                    "wake-stats",
                ]
            } else {
                vec!["install", "run", "snapshot"]
            }
        );
        for independent_store in 0..2 {
            let mut store = Store::new(engine(), ());
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(
                Linker::<()>::new(engine()).instantiate_async(&mut store, &component),
            ) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    panic!("whole Store consumed before Rust initialization trace: {error:#}")
                }
            };
            let run = instance
                .get_typed_func::<(u32,), (u32,)>(&mut store, "run")
                .unwrap();
            let install = instance
                .get_typed_func::<(u32,), ()>(&mut store, "install")
                .unwrap();
            let snapshot = instance
                .get_typed_func::<(), ((u32, u32),)>(&mut store, "snapshot")
                .unwrap();
            let counters = if observe {
                ["wake-stats", "driver-stats"]
                    .into_iter()
                    .map(|name| {
                        instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap()
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let memory = observe.then(|| {
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap()
            });
            let outcome = (|| -> wasmtime::Result<()> {
                assert_eq!(snapshot.call(&mut store, ())?.0, (1, 0));
                for (step, wanted) in [5, 14, 5].into_iter().enumerate() {
                    if step > 0 {
                        install.call(&mut store, (if step == 1 { 1 } else { 0 },))?;
                    }
                    let (value,) = drive(store.run_concurrent(async |accessor| {
                        run.call_concurrent(accessor, (4,)).await
                    }))??;
                    assert_eq!(value, wanted);
                    drive(store.gc_async(None))?;
                    assert_eq!(snapshot.call(&mut store, ())?.0, (1, step as u32 + 1));
                    for counter in &counters {
                        assert_eq!(counter.call(&mut store, ())?.0, 0);
                    }
                    if let Some(memory) = memory {
                        assert_eq!(memory.call(&mut store, ())?.0, 0);
                    }
                }
                Ok(())
            })();
            drop(store);
            if let Err(error) = outcome {
                panic!(
                    "whole failed Store consumed before Rust-only mutable export trace: {error:#}"
                );
            }
            println!(
                "ordinary-mutable observed={observe} store={independent_store} metadata=true exact-values=5,14,5 plain-future-plain=true initialization=1 effects=3 checked-GC=3 roots=0-if-observed"
            );
        }
    }
}
