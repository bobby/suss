//! Original Suss context lifetime through genuine canonical event6/ACK.
//! Reuses the exact Source-only manual-cancellation caller. MIT OR Apache-2.0.
use super::source_sdk::{drive, engine};
use super::*;
use wasmtime::{
    Store, StoreContextMut,
    component::{Component, Linker},
};
const SOURCE: &str = r#"(ns app (:require [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def gates {}) (def stages {}) (def held {}) (def classes {}) (def reports {}) (def finished 0)
(def config [0 0 0 ""])
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn message [ticket] (str (get config 3) "/" ticket))
(defn prepare [scope wide signed label]
 (when-not (and (empty? gates) (or (empty? held) (= finished 2))) (throw "previous context tasks did not retire"))
 (set! config [scope wide signed label]) (set! finished 0) (set! stages {}) (set! held {}) (set! classes {}) (set! reports {}))
(defn work [ticket offset]
 (future
  (let [value (suss.error-context/new (message ticket)) klass (type value) gate (suss.async/completion)]
   (set! held (assoc held ticket value)) (set! classes (assoc classes ticket klass))
   (set! gates (assoc gates [ticket 0] gate)) (set! stages (assoc stages ticket 1))
   (try (+ offset ticket (await gate))
    (finally
     (let [cleanup (suss.async/completion)]
      (set! gates (assoc gates [ticket 1] cleanup)) (set! stages (assoc stages ticket 2))
      (await cleanup)
      (when-not (and (= (message ticket) (suss.error-context/debug-message value)) (identical? klass (type value)))
       (throw "context changed across canonical cancellation cleanup"))
      (set! reports (assoc reports ticket (suss.error-context/debug-message value)))
      (suss.error-context/close! value) (suss.error-context/close! value)
      (when-not (and (identical? klass (type value)) (rejected (fn [] (suss.error-context/debug-message value))))
       (throw "canonical cleanup did not close exactly its local context"))
      (set! gates (dissoc gates [ticket 0] [ticket 1]))
      (set! stages (assoc stages ticket 3)) (set! finished (inc finished))))))))
(defn run [ticket] (work ticket 100))
(defn run-alt [ticket] (work ticket 200))
(defn status [ticket]
 (let [stage (get stages ticket 0) value (get held ticket)]
  (when (> stage 0)
   (when-not (identical? (get classes ticket) (type value)) (throw "canonical pending context class changed"))
   (if (= stage 3)
    (when-not (rejected (fn [] (suss.error-context/debug-message value))) (throw "closed canonical context alias revived"))
    (when-not (= (message ticket) (suss.error-context/debug-message value)) (throw "pending canonical context changed"))))
  stage))
(defn signal [ticket phase value]
 (if-let [gate (get gates [ticket phase])]
  (let [before [(get stages ticket 0) finished] done (suss.async/resolve! gate value)]
   (when-not (= before [(get stages ticket 0) finished]) (throw "canonical signal ran inline"))
   (when (suss.async/resolve! gate 999) (throw "duplicate signal changed first outcome")) done) false))
(defn report []
 (when-not (and (= finished 2) (empty? gates) (= 3 (status 1)) (= 3 (status 2))) (throw "canonical context tasks did not drain"))
 [(get config 0) (get config 1) (get config 2) (get reports 1) (get reports 2) true])"#;
const WIT: &str = "package test:context-canonical-cancel;world api {type context=error-context;export run:async func(ticket:u32)->u32;export run-alt:async func(ticket:u32)->u32;export status:func(ticket:u32)->u32;export signal:func(ticket:u32,phase:u32,value:u32)->bool;export prepare:func(scope:u32,wide:u64,signed:s64,label:string);export report:func()->tuple<u32,u64,s64,string,string,bool>;}";
fn artifact(output: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
    println!(
        "error-context-canonical-cancel artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
}
fn compose(source: &[u8], template: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let (mut depth, mut replaced) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let p = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = p.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    outer.section(&RawSection { id, data: source });
                    replaced += 1;
                } else {
                    outer.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match p {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(replaced, 1);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    println!(
        "error-context-canonical-cancel composition exact-source=true exact-other-template-sections=true bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}
#[test]
fn canonical_cancellation_closes_context_after_awaited_cleanup_before_ack_with_pending_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-canonical-cancel.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-canonical-cancel.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-canonical-cancel selected-imports=0 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: ["run", "run-alt", "status", "signal", "prepare", "report"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let source_component = Component::new(engine(), &original).unwrap();
    assert_eq!(
        source_component.component_type().imports(engine()).count(),
        0
    );
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    let template = include_bytes!("../fixtures/canonical_standalone_manual_cancel.wasm").as_slice();
    assert_eq!(
        wat::parse_str(include_str!(
            "../fixtures/canonical_standalone_manual_cancel.wat"
        ))
        .unwrap(),
        template
    );
    artifact(&output, "error-context-canonical-cancel-template", template);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &output,
            &format!("error-context-canonical-cancel-source-observed-{observe}"),
            &bytes,
        );
        let caller = compose(&bytes, template);
        artifact(
            &output,
            &format!("error-context-canonical-cancel-composed-observed-{observe}"),
            &caller,
        );
        let component = Component::new(engine(), &caller).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(n, _)| n)
                .collect::<Vec<_>>(),
            ["gc"]
        );
        for distinct in [false, true] {
            let mut linker = Linker::<u32>::new(engine());
            linker
                .root()
                .func_wrap("gc", |mut cx: StoreContextMut<'_, u32>, (): ()| {
                    cx.gc(None)?;
                    *cx.data_mut() += 1;
                    Ok(())
                })
                .unwrap();
            let mut store = Store::new(engine(), 0u32);
            store.set_fuel(200_000_000).unwrap();
            macro_rules! healthy {($v:expr)=>{match $v{Ok(v)=>v,Err(e)=>{drop(store);panic!("context canonical cancellation entire failed Store consumed before Native-only error: {e:#}")}}};}
            let instance = healthy!(drive(linker.instantiate_async(&mut store, &component)));
            let call = healthy!(instance.get_typed_func::<(), (u32,)>(
                &mut store,
                if distinct {
                    "cancel-different"
                } else {
                    "cancel-same"
                }
            ));
            let view = instance
                .get_export_index(&mut store, None, "source-view")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&view), "prepare")
                .unwrap();
            let prepare =
                healthy!(instance.get_typed_func::<(u32, u64, i64, String), ()>(&mut store, index));
            let index = instance
                .get_export_index(&mut store, Some(&view), "report")
                .unwrap();
            let report = healthy!(
                instance.get_typed_func::<(), ((u32, u64, i64, String, String, bool),)>(
                    &mut store, index
                )
            );
            let mut counters = vec![];
            if observe {
                for name in [
                    "error-context-stats",
                    "error-context-drops",
                    "canonical-stats",
                ] {
                    let index = instance
                        .get_export_index(&mut store, Some(&view), name)
                        .unwrap();
                    counters.push(healthy!(
                        instance.get_typed_func::<(), (u64,)>(&mut store, index)
                    ));
                }
            }
            for scope in 0..16u32 {
                store.set_fuel(200_000_000).unwrap();
                let wide = u64::MAX - u64::from(scope) * 19;
                let signed = i64::MIN + i64::from(scope) * 37;
                let label = match scope % 3 {
                    0 => String::new(),
                    1 => format!("canonical:{scope}:λ🦀\0é"),
                    _ => format!("雪\0{scope}"),
                };
                healthy!(drive(
                    prepare.call_async(&mut store, (scope, wide, signed, label.clone()))
                ));
                assert_eq!(
                    healthy!(drive(call.call_async(&mut store, ()))).0,
                    if distinct { 209 } else { 109 }
                );
                assert_eq!(*store.data(), 3 * (scope + 1));
                assert_eq!(
                    healthy!(drive(report.call_async(&mut store, ()))).0,
                    (
                        scope,
                        wide,
                        signed,
                        format!("{label}/1"),
                        format!("{label}/2"),
                        true
                    )
                );
                healthy!(store.gc(None));
                if observe {
                    let n = healthy!(drive(counters[0].call_async(&mut store, ()))).0;
                    assert_eq!((n >> 32, n & 0xffffffff), (u64::from(scope + 1) * 2, 0));
                    assert_eq!(
                        healthy!(drive(counters[1].call_async(&mut store, ()))).0,
                        u64::from(scope + 1) * 2
                    );
                    assert_eq!(healthy!(drive(counters[2].call_async(&mut store, ()))).0, 0);
                }
            }
            drop(store);
            println!(
                "error-context-canonical-cancel observed={observe} distinct={distinct} overlapping-pairs=16 Source-contexts=32 actual-local-canonical-drop-calls=32 canonical-event6=true awaited-cleanup-before-ACK=true closed-target-alias-before-ACK=true unrelated-Pending-sibling-at-ACK=true no-inline=true duplicate-signal-noop=true GC-callbacks=48 exact-wide-signed-Unicode-NUL-Native-decode=true local-live-end=0 buffer-end=0 global-refcounts-unassessed=true"
            );
        }
    }
}
