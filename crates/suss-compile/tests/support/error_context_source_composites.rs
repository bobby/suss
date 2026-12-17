//! Source-to-Source composite lifetime controls, original Suss test, MIT OR Apache-2.0.
use super::source_sdk::{drive, engine};
use super::*;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
fn client_source() -> String {
    r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(defn check [value] (when-not value (throw "Source composite check")))
(defn expired [value] (try (do (suss.error-context/debug-message value) false) (catch :default error true)))
(defn maybe-context [value] (if (= :some (first value)) [(second value)] []))
(defn leaves [shape value]
 (case shape
  :direct [value] :alias [value]
  :record (into [(:context value)] (maybe-context (:repeated value)))
  :tuple (into [(get value 1)] (maybe-context (get value 3)))
  :list (reduce (fn [acc value] (into acc (maybe-context value))) [] value)
  :option (maybe-context value)
  :result (if (= :ok (first value)) [(second value)] [])))
(defn payload-and-owners [shape even wide signed label]
 (case shape
  :direct (let [a (suss.error-context/new label)] [a [a]])
  :alias (let [a (suss.error-context/new label)] [a [a]])
  :record (let [a (suss.error-context/new label) b (suss.error-context/new label)] [{:wide wide :signed signed :context a :repeated [:some b] :label label} [a b]])
  :tuple (let [a (suss.error-context/new label) b (suss.error-context/new label)] [[wide a label [:some b]] [a b]])
  :list (let [a (suss.error-context/new label) b (suss.error-context/new label)] [[[:some a] [:none] [:some b]] [a b]])
  :option (if even (let [a (suss.error-context/new label)] [[:some a] [a]]) [[:none] []])
  :result (if even (let [a (suss.error-context/new label)] [[:ok a] [a]]) [[:err label] []])))
(defn exercise-one [shape ticket scope asynchronous wide signed label]
 (future
  (let [pair (payload-and-owners shape (= (mod scope 2) 0) wide signed label)
        value (get pair 0) owners (get pair 1)
        output (case shape
         :direct (if asynchronous (await (host/echo-direct-async ticket value)) (host/echo-direct ticket value))
         :alias (if asynchronous (await (host/echo-alias-async ticket value)) (host/echo-alias ticket value))
         :record (if asynchronous (await (host/echo-record-async ticket value)) (host/echo-record ticket value))
         :tuple (if asynchronous (await (host/echo-tuple-async ticket value)) (host/echo-tuple ticket value))
         :list (if asynchronous (await (host/echo-list-async ticket value)) (host/echo-list ticket value))
         :option (if asynchronous (await (host/echo-option-async ticket value)) (host/echo-option ticket value))
         :result (if asynchronous (await (host/echo-result-async ticket value)) (host/echo-result ticket value))
        ) returned (:payload output) returned-owners (leaves shape returned)]
   (check (= ticket (:scope output))) (check (= 1 (host/live)))
   (check (host/close ticket)) (check (not (host/close ticket))) (check (= 0 (host/live)))
   (doseq [owner owners] (suss.error-context/close! owner) (suss.error-context/close! owner) (check (expired owner)))
   (let [texts (mapv suss.error-context/debug-message returned-owners)
         observed-wide (case shape :record (:wide returned) :tuple (get returned 0) wide)
         observed-signed (if (= shape :record) (:signed returned) signed)
         text (if (seq texts) (first texts) (if (= shape :result) (second returned) label))]
    (check (= wide observed-wide)) (check (= signed observed-signed)) (check (= label text))
    (when (= shape :record) (check (= label (:label returned))))
    (when (= shape :tuple) (check (= label (get returned 2))))
    (doseq [message texts] (check (= label message)))
    (doseq [owner returned-owners] (suss.error-context/close! owner) (suss.error-context/close! owner) (check (expired owner)))
    [observed-wide observed-signed text]))))
(defn exercise [scope asynchronous wide signed label]
 (future
  (check (= 0 (host/live)))
  (loop [shapes [:direct :alias :record :tuple :list :option :result] index 0 observed-wide wide observed-signed signed observed-text label]
   (if (seq shapes)
    (let [shape (first shapes) value (await (exercise-one shape (+ (* scope 16) index) scope asynchronous wide signed label))]
     (recur (next shapes) (inc index)
      (if (= shape :record) (get value 0) observed-wide)
      (if (= shape :record) (get value 1) observed-signed)
      (get value 2)))
    (do (check (= 0 (host/live))) [scope observed-wide observed-signed observed-text])))))
"#.to_owned()
}
#[test]
fn source_composites_preserve_independent_contexts_through_all_sync_async_shapes() {
    let scopes = super::context_scopes();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-composites");
    let provider_wit = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let caller_wit = format!(
        "{provider_wit}\nworld source-client {{import api:contexts;export exercise:async func(scope:u32,asynchronous:bool,wide:u64,signed:s64,label:string)->tuple<u32,u64,s64,string>;}}"
    );
    let provider_program = super::composites::source();
    let caller_program = client_source();
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let provider_file = dir.path().join("provider.sus");
    let caller_file = dir.path().join("caller.sus");
    let provider_api = dir.path().join("provider.wit");
    let caller_api = dir.path().join("caller.wit");
    for (role, program, wit, path, api) in [
        (
            "provider",
            &provider_program,
            &provider_wit,
            &provider_file,
            &provider_api,
        ),
        (
            "caller",
            &caller_program,
            &caller_wit,
            &caller_file,
            &caller_api,
        ),
    ] {
        std::fs::write(path, program).unwrap();
        std::fs::write(api, wit).unwrap();
        std::fs::write(
            output.join(format!("error-context-Source-composite-{role}.sus")),
            program,
        )
        .unwrap();
        std::fs::write(
            output.join(format!("error-context-Source-composite-{role}.wit")),
            wit,
        )
        .unwrap();
        println!(
            "public-file-aot error-context-Source-composite role={role} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
            suss_compile::compiler_source_sha256(),
            Sha256::digest(program),
            Sha256::digest(wit)
        );
    }
    let mut provider_exports = vec![];
    let mut imports = vec![];
    let mut async_imports = vec![];
    for shape in [
        "direct", "alias", "record", "tuple", "list", "option", "result",
    ] {
        for suffix in ["", "-async"] {
            let name = format!("echo-{shape}{suffix}");
            provider_exports.push((format!("api#{name}"), Symbol::namespaced("app", &name)));
            if suffix.is_empty() {
                imports.push((format!("api#{name}"), Symbol::namespaced("host", &name)));
            } else {
                async_imports.push(suss_compile::portable_aot::AsyncImportMapping {
                    wit_name: format!("api#{name}"),
                    source: Symbol::namespaced("host", &name),
                });
            }
        }
    }
    for name in ["close", "live"] {
        provider_exports.push((format!("api#{name}"), Symbol::namespaced("app", name)));
        imports.push((format!("api#{name}"), Symbol::namespaced("host", name)));
    }
    let provider = compile_file_with_options(
        &provider_file,
        &provider_api,
        Some("source-provider"),
        &[],
        &AotOptions {
            exports: provider_exports,
            ..Default::default()
        },
    )
    .unwrap();
    let caller = compile_file_with_options(
        &caller_file,
        &caller_api,
        Some("source-client"),
        &[],
        &AotOptions {
            exports: vec![("exercise".into(), Symbol::namespaced("app", "exercise"))],
            imports,
            async_imports,
            ..Default::default()
        },
    )
    .unwrap();
    let provider_observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&provider),
    );
    let caller_observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&caller),
    );
    assert!(provider_observed.starts_with(&provider) && caller_observed.starts_with(&caller));
    for (observed, provider, caller) in [
        (false, provider, caller),
        (true, provider_observed, caller_observed),
    ] {
        let composed = super::composites::compose(&provider, &caller, 2);
        for (role, bytes) in [
            ("provider", &provider),
            ("caller", &caller),
            ("composed", &composed),
        ] {
            let name = format!("error-context-Source-composite-{role}-observed-{observed}");
            std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
            println!(
                "error-context-Source-composite artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(bytes)
            );
        }
        let component = Component::new(engine(), &composed).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(200_000_000).unwrap();
        macro_rules! healthy {($v:expr)=>{match $v{Ok(v)=>v,Err(error)=>{drop(store);panic!("Source composite entire failed Store consumed before Native-only error: {error:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let caller_view = instance
            .get_export_index(&mut store, None, "caller-view")
            .unwrap();
        let provider_view = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&caller_view), "exercise")
            .unwrap();
        let exercise = healthy!(
            instance.get_typed_func::<(u32, bool, u64, i64, String), ((u32, u64, i64, String),)>(
                &mut store, index
            )
        );
        let mut observers = vec![];
        if observed {
            for view in [&provider_view, &caller_view] {
                for name in [
                    "error-context-stats",
                    "error-context-drops",
                    "canonical-stats",
                ] {
                    let index = instance
                        .get_export_index(&mut store, Some(view), name)
                        .unwrap();
                    observers.push(healthy!(
                        instance.get_typed_func::<(), (u64,)>(&mut store, index)
                    ));
                }
            }
        }
        let mut created = 0u64;
        for scope in 0..scopes {
            if scope != 0 && scope % 1_000 == 0 {
                println!(
                    "error-context-stress profile=error_context_source_composites.rs observed={observed} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            for asynchronous in [false, true] {
                let wide = u64::MAX - u64::from(scope) * 19;
                let signed = i64::MIN + i64::from(scope) * 37;
                let label = match scope % 3 {
                    0 => String::new(),
                    1 => format!("scope:{scope}:λ🦀\0é"),
                    _ => format!("雪\0{scope}"),
                };
                store.set_fuel(200_000_000).unwrap();
                assert_eq!(
                    healthy!(drive(exercise.call_async(
                        &mut store,
                        (scope, asynchronous, wide, signed, label.clone())
                    ))),
                    ((scope, wide, signed, label),)
                );
                created += if scope % 2 == 0 { 10 } else { 8 };
                healthy!(store.gc(None));
                if observed {
                    for (role, multiplier) in [(0, 1u64), (1, 2u64)] {
                        let stats =
                            healthy!(drive(observers[role * 3].call_async(&mut store, ()))).0;
                        assert_eq!(
                            (stats >> 32, stats & 0xffff_ffff),
                            (created * multiplier, 0)
                        );
                        assert_eq!(
                            healthy!(drive(observers[role * 3 + 1].call_async(&mut store, ()))).0,
                            created * multiplier
                        );
                        assert_eq!(
                            healthy!(drive(observers[role * 3 + 2].call_async(&mut store, ()))).0,
                            0
                        );
                    }
                }
            }
        }
        assert_eq!(created, u64::from(scopes) * 18 + u64::from(scopes % 2) * 2);
        let caller_refs = created * 2;
        let total_drops = created * 3;
        let transports = u64::from(scopes) * 14;
        println!(
            "error-context-Source-composite observed={observed} scopes-per-mode={scopes} shapes=7 modes=2 payload-transports={transports} provider-local-refs={created} caller-local-refs={caller_refs} actual-canonical-drop-calls={total_drops} both-local-live-end=0 both-buffer-end=0 independent-returned-copies-survive-all-other-closes=true wide-signed-Unicode-NUL-empty-Native-decode=true externally-pending-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
