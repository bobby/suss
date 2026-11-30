//! A selected pending import does not require callers to select an async export.
use super::{artifact, canonical_stats, drive, engine};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store,
    component::{Component, Linker, Val},
};
#[test]
fn synchronous_exports_preserve_unused_pending_imports_and_initialize_once() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&wit,r#"package test:sync-only-exports;world api {import seed:func()->u32;import step:async func(value:u32)->u32;export run:func(value:u32)->u32;export name:func()->string;}"#).unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [sync] [host]))
(defonce initialized 0)
(def boot (do (set! initialized (+ initialized 1)) (sync/seed)))
(defn run [value]
 (if (== initialized 1) nil (throw "initialization replay"))
 (let [input (try (host/step value) 0 (catch :default error value))] (+ boot input)))
(defn label [] (str "ready-λ𝄞-" boot))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![
            ("name".into(), Symbol::namespaced("app", "label")),
            ("run".into(), Symbol::namespaced("app", "run")),
        ],
        imports: vec![("seed".into(), Symbol::namespaced("sync", "seed"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "step".into(),
            source: Symbol::namespaced("host", "step"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = canonical_stats::instrument(&original);
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        artifact(&format!("sync-only-exports-{kind}"), &bytes);
        let component = Component::new(engine(), bytes).unwrap();
        let seeds = Arc::new(AtomicUsize::new(0));
        let calls = seeds.clone();
        let attempts = Arc::new(AtomicUsize::new(0));
        let pending = attempts.clone();
        let mut linker = Linker::new(engine());
        linker
            .root()
            .func_new("seed", move |mut store, _, params, results| {
                assert!(params.is_empty());
                assert_eq!(results.len(), 1);
                calls.fetch_add(1, Ordering::SeqCst);
                store.gc(None)?;
                results[0] = Val::U32(42);
                Ok(())
            })
            .unwrap();
        linker
            .root()
            .func_new_concurrent("step", move |_, _, _, _| {
                pending.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {
                    wasmtime::bail!("sync export must reject pending import before effects")
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(seeds.load(Ordering::SeqCst), 1);
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
        let run = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "run")
            .unwrap();
        let name = instance
            .get_typed_func::<(), (String,)>(&mut store, "name")
            .unwrap();
        let memory = (kind == "observed").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        for value in [0, 1, 7, u32::MAX - 42] {
            assert_eq!(
                drive(run.call_async(&mut store, (value,))).unwrap().0,
                value + 42
            );
            assert_eq!(
                drive(name.call_async(&mut store, ())).unwrap().0,
                "ready-λ𝄞-42"
            );
            store.gc(None).unwrap();
            assert_eq!(seeds.load(Ordering::SeqCst), 1);
            assert_eq!(attempts.load(Ordering::SeqCst), 0);
            if let Some(memory) = memory {
                assert_eq!(drive(memory.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        println!(
            "sync-only-exports kind={kind} selected-async-imports=1 provider-effects=0 initialization-calls=1 source-invocations=8"
        );
    }
}
