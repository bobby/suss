//! Original Source error-context construction/alias/close runtime regression.
use super::*;
use std::sync::OnceLock;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker, Val},
};
#[path = "canonical_stats.rs"]
pub(super) mod canonical_stats;
const SOURCE: &str = r#"(ns app (:require [suss.error-context]))
(def owners (atom {}))
(def saved (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn make [ticket label]
 (when-let [previous (get @saved ticket)]
  (when-not (rejected (fn [] (suss.error-context/debug-message previous))) (throw "closed context alias revived")))
 (let [value (suss.error-context/new label)]
  (swap! owners assoc ticket value) (swap! saved assoc ticket value) value))
(defn duplicate [ticket] (get @owners ticket))
(defn debug [ticket] (suss.error-context/debug-message (get @owners ticket)))
(defn close [ticket]
 (let [value (get @owners ticket)]
  (suss.error-context/close! value) (suss.error-context/close! value)
  (swap! owners dissoc ticket) true))
(defn expired [ticket] (rejected (fn [] (suss.error-context/debug-message (get @saved ticket)))))
(defn invalid [kind]
 (rejected (fn [] (case kind
  0 (suss.error-context/new 7)
  1 (suss.error-context/debug-message {})
  2 (suss.error-context/close! [])))))"#;
const WIT: &str = "package test:error-context-source@1.0.0;world api {export make:func(ticket:u32,label:string)->error-context;export duplicate:func(ticket:u32)->error-context;export debug:func(ticket:u32)->string;export close:func(ticket:u32)->bool;export expired:func(ticket:u32)->bool;export invalid:func(kind:u32)->bool;}";
pub(super) fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_error_context(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_more_async_builtins(true)
            .wasm_component_model_async_stackful(false)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&c).unwrap()
    })
}
pub(super) fn observe(bytes: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    use wasmparser::{Instance, Parser, Payload};
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
    let (mut carrier_module, mut carrier_instance) = (None, None);
    let stats = "\0suss.error-context.stats";
    let drops = "\0suss.error-context.drops";
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::Version { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ModuleSection {
                unchecked_range, ..
            } if depth == 1 => {
                let mut found = false;
                for p in Parser::new(0)
                    .parse_all(&bytes[unchecked_range.start as usize..unchecked_range.end as usize])
                {
                    if let Payload::ExportSection(section) = p.unwrap() {
                        let names = section
                            .into_iter()
                            .map(|r| r.unwrap().name)
                            .collect::<Vec<_>>();
                        if names.contains(&stats) {
                            assert!(names.contains(&drops));
                            found = true;
                        }
                    }
                }
                if found {
                    assert!(carrier_module.replace(modules).is_none());
                }
                modules += 1;
            }
            Payload::InstanceSection(section) if depth == 1 => {
                for instance in section {
                    if let Instance::Instantiate { module_index, .. } = instance.unwrap() {
                        if Some(module_index) == carrier_module {
                            assert!(carrier_instance.replace(instances).is_none());
                        }
                    }
                    instances += 1;
                }
            }
            _ => (),
        }
    }
    assert_eq!(
        (modules, instances),
        (counts.module_count(), counts.core_instance_count())
    );
    let mut result = bytes.to_vec();
    let mut aliases = ComponentAliasSection::new();
    for name in [stats, drops] {
        aliases.alias(Alias::CoreInstanceExport {
            instance: carrier_instance.expect("opaque carrier instance"),
            kind: ExportKind::Func,
            name,
        });
    }
    aliases.append_to_component(&mut result);
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::U64.into()));
    types.append_to_component(&mut result);
    let mut canonical = CanonicalFunctionSection::new();
    for n in 0..2 {
        canonical.lift(
            counts.function_count() + n,
            counts.component_type_count(),
            [],
        );
    }
    canonical.append_to_component(&mut result);
    let mut exports = ComponentExportSection::new();
    for (n, name) in ["error-context-stats", "error-context-drops"]
        .into_iter()
        .enumerate()
    {
        exports.export(
            name,
            ComponentExportKind::Func,
            counts.component_function_count() + n as u32,
            None,
        );
    }
    exports.append_to_component(&mut result);
    assert!(result.starts_with(bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    result
}
#[test]
fn source_contexts_preserve_real_identity_aliases_and_explicit_local_reference_close() {
    let scopes = super::context_scopes();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let output_guard = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| output_guard.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-Source.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-Source.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-Source pure=true complete-exports=6 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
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
            exports: ["make", "duplicate", "debug", "close", "expired", "invalid"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let observed = observe(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        let name = format!("error-context-Source-observed-{observe}");
        std::fs::write(output.join(format!("{name}.wasm")), &bytes).unwrap();
        println!(
            "error-context-Source artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($v:expr)=>{match $v {Ok(v)=>v,Err(error)=>{drop(store);panic!("error-context Source entire failed Store consumed before Native-only error: {error:#}")}}};}
        let instance = healthy!(Linker::<()>::new(engine()).instantiate(&mut store, &component));
        let make = instance.get_func(&mut store, "make").unwrap();
        let duplicate = instance.get_func(&mut store, "duplicate").unwrap();
        let debug = healthy!(instance.get_typed_func::<(u32,), (String,)>(&mut store, "debug"));
        let close = healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, "close"));
        let expired = healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, "expired"));
        let invalid = healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, "invalid"));
        let counters = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "error-context-stats")
                .unwrap()
        });
        let dropped = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "error-context-drops")
                .unwrap()
        });
        let memory = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        for scope in 0..scopes {
            if scope != 0 && scope % 1_000 == 0 {
                println!(
                    "error-context-stress profile=error_context_source_runtime.rs observed={observe} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            store.set_fuel(100_000_000).unwrap();
            let label = match scope % 3 {
                0 => String::new(),
                1 => format!("same:{scope}:λ🦀\0é"),
                _ => format!("雪\0{scope}"),
            };
            let mut first = [Val::Bool(false)];
            healthy!(make.call(
                &mut store,
                &[Val::U32(10), Val::String(label.clone())],
                &mut first
            ));
            let mut again = [Val::Bool(false)];
            healthy!(duplicate.call(&mut store, &[Val::U32(10)], &mut again));
            assert!(matches!(first[0], Val::ErrorContext(_)));
            assert_eq!(
                first, again,
                "Native global identity while Source still owns the actual reference"
            );
            let mut second = [Val::Bool(false)];
            healthy!(make.call(
                &mut store,
                &[Val::U32(20), Val::String(label.clone())],
                &mut second
            ));
            assert_ne!(
                first, second,
                "equal messages must not stand in for actual context identity"
            );
            drop(first);
            drop(again);
            drop(second);
            assert_eq!(healthy!(debug.call(&mut store, (10,))).0, label);
            assert_eq!(healthy!(debug.call(&mut store, (20,))).0, label);
            if let Some(f) = counters {
                let n = healthy!(f.call(&mut store, ())).0;
                assert_eq!((n >> 32, n & 0xffff_ffff), (u64::from(scope + 1) * 2, 2));
            }
            for kind in 0..3 {
                assert!(healthy!(invalid.call(&mut store, (kind,))).0);
            }
            let (a, b) = if scope % 2 == 0 { (10, 20) } else { (20, 10) };
            assert!(healthy!(close.call(&mut store, (a,))).0);
            healthy!(store.gc(None));
            assert!(healthy!(expired.call(&mut store, (a,))).0);
            assert_eq!(healthy!(debug.call(&mut store, (b,))).0, label);
            if let Some(f) = counters {
                assert_eq!(healthy!(f.call(&mut store, ())).0 & 0xffff_ffff, 1);
            }
            assert!(healthy!(close.call(&mut store, (b,))).0);
            healthy!(store.gc(None));
            assert!(healthy!(expired.call(&mut store, (b,))).0);
            if let Some(f) = counters {
                assert_eq!(healthy!(f.call(&mut store, ())).0 & 0xffff_ffff, 0);
            }
            if let Some(f) = dropped {
                assert_eq!(healthy!(f.call(&mut store, ())).0, u64::from(scope + 1) * 2);
            }
            if let Some(f) = memory {
                assert_eq!(healthy!(f.call(&mut store, ())).0, 0);
            }
        }
        let refs = u64::from(scopes) * 2;
        let invalid = u64::from(scopes) * 3;
        println!(
            "error-context-Source observed={observe} scopes={scopes} created-local-references={refs} actual-canonical-drop-calls={refs} invalid-cases={invalid} incoming-or-debug-buffers-live=0 Native-identity-while-Source-reference-live=true equal-message-distinct-contexts=true forwarding-does-not-move=true duplicate-close-noop=true independent-guest-retention-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
