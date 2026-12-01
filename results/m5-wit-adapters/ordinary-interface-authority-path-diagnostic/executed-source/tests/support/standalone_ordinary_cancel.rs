//! Real canonical event6 while Source-only completion and finally gates wait.
use super::{artifact, canonical_stats, core_modules, drive, engine, wake_stats};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store, StoreContextMut,
    component::{Component, Linker},
};
const WIT: &str = r#"package test:standalone-manual-cancel@1.0.0;
world api {
 export run:async func(ticket:u32)->u32;
 export run-alt:async func(ticket:u32)->u32;
 export status:func(ticket:u32)->u32;
 export signal:func(ticket:u32,phase:u32,value:u32)->bool;
 export cleanup-count:func()->u32;
 export gate-count:func()->u32;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gates {}) (def stages {}) (def finished 0)
(defn work [ticket offset]
 (future (let [gate (suss.async/completion)]
  (set! gates (assoc gates [ticket 0] gate)) (set! stages (assoc stages ticket 1))
  (try (+ offset ticket (await gate))
   (finally (let [cleanup (suss.async/completion)]
    (set! gates (assoc gates [ticket 1] cleanup)) (set! stages (assoc stages ticket 2))
    (await cleanup)
    (set! gates (dissoc gates [ticket 0] [ticket 1]))
    (set! stages (assoc stages ticket 3)) (set! finished (inc finished))))))))
(defn run [ticket] (work ticket 100))
(defn run-alt [ticket] (work ticket 200))
(defn status [ticket] (get stages ticket 0))
(defn signal [ticket phase value]
 (if-let [gate (get gates [ticket phase])]
  (let [before [(get stages ticket 0) finished] done (suss.async/resolve! gate value)]
   (assert (= before [(get stages ticket 0) finished]))
   (assert (false? (suss.async/resolve! gate 999))) done) false))
(defn cleanup-count [] finished)
(defn gate-count [] (count gates))"#;
fn compose(source: &[u8], case: &str) -> Vec<u8> {
    use wasm_encoder::*;
    let template = include_bytes!("../fixtures/canonical_standalone_manual_cancel.wasm");
    artifact("ordinary-manual-cancel-template", template);
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut inserted) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    result.section(&RawSection { id, data: source });
                    inserted += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    let result = result.finish();
    assert_eq!(inserted, 1);
    assert_eq!(core_modules(template).len(), 2);
    assert_eq!(core_modules(&result), core_modules(template));
    assert_eq!(
        result
            .windows(source.len())
            .filter(|bytes| *bytes == source)
            .count(),
        1
    );
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    artifact(&format!("ordinary-manual-cancel-{case}-caller"), &result);
    result
}
#[test]
fn canonical_cancel_waits_for_source_cleanup_before_ack_with_pending_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: [
            "run",
            "run-alt",
            "status",
            "signal",
            "cleanup-count",
            "gate-count",
        ]
        .into_iter()
        .map(|name| (name.into(), Symbol::namespaced("app", name)))
        .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "ordinary-manual-cancel compiler-source-sha256={} selected-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let source_component = Component::new(engine(), &original).unwrap();
    assert_eq!(
        source_component.component_type().imports(engine()).count(),
        0
    );
    let observed = wake_stats::instrument_drivers(&canonical_stats::instrument(&original), 2);
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        let case = if observe { "observed" } else { "original" };
        artifact(&format!("ordinary-manual-cancel-{case}-source"), &bytes);
        let caller = compose(&bytes, case);
        let component = Component::new(engine(), &caller).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["gc"]
        );
        for distinct in [false, true] {
            let mut linker = Linker::<u32>::new(engine());
            linker
                .root()
                .func_wrap(
                    "gc",
                    |mut store: StoreContextMut<'_, u32>, (): ()| -> wasmtime::Result<()> {
                        store.gc(None)?;
                        *store.data_mut() += 1;
                        Ok(())
                    },
                )
                .unwrap();
            let mut store = Store::new(engine(), 0u32);
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(linker.instantiate_async(&mut store, &component)) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    panic!("failed whole Store consumed before initialization trace {error:#}")
                }
            };
            let call = instance
                .get_typed_func::<(), (u32,)>(
                    &mut store,
                    if distinct {
                        "cancel-different"
                    } else {
                        "cancel-same"
                    },
                )
                .unwrap();
            let source = instance
                .get_export_index(&mut store, None, "source-view")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&source), "cleanup-count")
                .unwrap();
            let cleanups = instance
                .get_typed_func::<(), (u32,)>(&mut store, index)
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&source), "gate-count")
                .unwrap();
            let gates = instance
                .get_typed_func::<(), (u32,)>(&mut store, index)
                .unwrap();
            let counters = if observe {
                ["wake-stats", "driver-stats", "driver-stats-1"]
                    .into_iter()
                    .map(|name| {
                        let index = instance
                            .get_export_index(&mut store, Some(&source), name)
                            .unwrap();
                        instance
                            .get_typed_func::<(), (u32,)>(&mut store, index)
                            .unwrap()
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let memory = if observe {
                let index = instance
                    .get_export_index(&mut store, Some(&source), "canonical-stats")
                    .unwrap();
                Some(
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, index)
                        .unwrap(),
                )
            } else {
                None
            };
            let mut failure = None;
            let mut completed = 0;
            for scope in 0..16u32 {
                store.set_fuel(100_000_000).unwrap();
                match drive(call.call_async(&mut store, ())) {
                    Ok((value,)) => assert_eq!(value, if distinct { 209 } else { 109 }),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
                assert_eq!(
                    *store.data(),
                    3 * (scope + 1),
                    "all three pending GC callbacks must succeed"
                );
                match cleanups.call(&mut store, ()) {
                    Ok((count,)) => assert_eq!(count, 2 * (scope + 1)),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
                match gates.call(&mut store, ()) {
                    Ok((count,)) => assert_eq!(count, 0),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
                if let Err(error) = drive(store.gc_async(None)) {
                    failure = Some(error);
                    break;
                }
                for counter in &counters {
                    match counter.call(&mut store, ()) {
                        Ok((live,)) => assert_eq!(live, 0, "wake/driver retirement scope{scope}"),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                if failure.is_some() {
                    break;
                }
                if let Some(memory) = memory {
                    match memory.call(&mut store, ()) {
                        Ok((live,)) => assert_eq!(live, 0),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                if failure.is_some() {
                    break;
                }
                completed += 1;
            }
            drop(store);
            if let Some(error) = failure {
                panic!(
                    "whole failed Store consumed before Rust-only cancellation trace observed={observe} distinct={distinct} completed={completed}: {error:#}"
                );
            }
            assert_eq!(completed, 16);
            println!(
                "ordinary-manual-cancel observed={observe} distinct={distinct} scopes={completed} actual-event6=true cleanup-Pending=true cleanup-before-ACK=true sibling-Pending-at-ACK=true exact-sibling-result=true checked-pending-GC={} source-gates=0 wake-driver-canonical=0-if-observed",
                3 * completed
            );
        }
    }
}
