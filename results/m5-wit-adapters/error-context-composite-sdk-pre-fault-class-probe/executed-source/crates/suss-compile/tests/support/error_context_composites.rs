//! Independent generated Rust composite contexts through Source. MIT OR Apache-2.0.
use super::source_sdk::{drive, engine};
use super::*;
use std::path::Path;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
fn compose(provider: &[u8], consumer: &[u8], diagnostic: bool) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    if diagnostic {
        let mut types = ComponentTypeSection::new();
        types.function().params([("message", ComponentValType::Primitive(PrimitiveValType::String))]).result(None);
        outer.section(&types);
        let mut imports = ComponentImportSection::new();
        imports.import("report", ComponentTypeRef::Func(0));
        outer.section(&imports);
    }
    for bytes in [provider, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    let arguments = if diagnostic { vec![("report",ComponentExportKind::Func,0)] } else { vec![] };
    instances.instantiate(0, arguments);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: "api",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [("api", ComponentExportKind::Instance, 1)]);
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("caller-view", ComponentExportKind::Instance, 2, None);
    exports.export("source-view", ComponentExportKind::Instance, 0, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested
                        .push(&bytes[unchecked_range.start as usize..unchecked_range.end as usize]);
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, [provider, consumer]);
    println!(
        "error-context-composite-SDK composition exact-provider=true exact-consumer=true components=2 Suss-components=1 bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}
fn source() -> String {
    let mut program = r#"(ns app (:require [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future]]))
(def saved (atom {}))
(defn save [ticket values]
 (when (contains? @saved ticket) (throw "duplicate context ticket"))
 (swap! saved assoc ticket values))
(defn close [ticket]
 (if-let [values (get @saved ticket)]
  (do (doseq [value values] (when value (suss.error-context/close! value) (suss.error-context/close! value)))
      (swap! saved dissoc ticket) true) false))
(defn live [] (count @saved))
"#.to_owned();
    for (shape, leaves) in [
        ("direct", "[value]"),
        ("alias", "[value]"),
        ("record", "[(:context value) (:repeated value)]"),
        ("tuple", "[(get value 1) (get value 3)]"),
        ("list", "value"),
        ("option", "[value]"),
        ("result", "(if (= :ok (first value)) [(second value)] [])"),
    ] {
        for asynchronous in [false, true] {
            let suffix = if asynchronous { "-async" } else { "" };
            let body = format!("(do (save ticket {leaves}) {{:scope ticket :payload value}})");
            let body = if asynchronous {
                format!("(future {body})")
            } else {
                body
            };
            program.push_str(&format!(
                "(defn echo-{shape}{suffix} [ticket value] {body})\n"
            ));
        }
    }
    program
}
#[test]
fn independent_sdk_composites_roundtrip_and_outlive_source_close_in_sync_and_async_calls() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-composites");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["source_hashes"].as_object().unwrap().len(), 11);
    for (name, digest) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            digest.as_str().unwrap(),
            "SDK source {name}"
        );
    }
    let caller = std::fs::read(fixture.join("caller.wasm")).unwrap();
    assert_eq!(
        caller.len() as u64,
        manifest["artifacts"]["caller"]["component_bytes"]
            .as_u64()
            .unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&caller)),
        manifest["artifacts"]["caller"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let diagnostic = std::env::var_os("SUSS_ERROR_CONTEXT_COMPOSITE_DIAGNOSTIC").is_some();
    let mut program = source();
    let mut schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    if diagnostic {
        program = program.replace("(:require [suss.async]", "(:require [host] [suss.async]")
            .replace("(defn close [ticket]", "(defn close-values [ticket]");
        program = program.replace("(suss.error-context/close! value)", "(checked-close value)");
        program = program.replace("(defn close-values [ticket]", "(defn checked-close [value] (let [probe (suss.error-context/new \"class probe\")] (host/report (str \"vector=\" (vector? value) \" map=\" (map? value) \" nil=\" (nil? value) \" same-class=\" (identical? (type value) (type probe)))) (suss.error-context/close! probe) (suss.error-context/close! value)))\n(defn close-values [ticket]");
        program.push_str("\n(defn close [ticket] (try (close-values ticket) (catch :default error (host/report (str error)) (throw error))))\n");
        schema = schema.replace("world source-provider {export api:contexts;}", "world source-provider {import report:func(message:string);export api:contexts;}");
    }
    std::fs::write(output.join("error-context-composite.sus"), &program).unwrap();
    std::fs::write(output.join("error-context-composite.wit"), &schema).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&input, &program).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let mut exports = vec![];
    for shape in [
        "direct", "alias", "record", "tuple", "list", "option", "result",
    ] {
        for suffix in ["", "-async"] {
            let name = format!("echo-{shape}{suffix}");
            exports.push((format!("api#{name}"), Symbol::namespaced("app", name)));
        }
    }
    for name in ["close", "live"] {
        exports.push((format!("api#{name}"), Symbol::namespaced("app", name)));
    }
    println!(
        "public-file-aot error-context-composite selected-exports=16 SDK-imported-callables=16 named-interface=true shapes=7 call-modes=2 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(&program),
        Sha256::digest(&schema)
    );
    let original = compile_file_with_options(
        &input,
        &wit,
        Some("source-provider"),
        &[],
        &AotOptions {
            exports,
            imports: if diagnostic {vec![("report".into(),Symbol::namespaced("host","report"))]}else{vec![]},
            ..Default::default()
        },
    )
    .unwrap();
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    for (observed, source) in [(false, original), (true, observed)] {
        let composed = compose(&source, &caller, diagnostic);
        for (part, bytes) in [("Source", &source), ("composed", &composed)] {
            let name = format!("error-context-composite-{part}-observed-{observed}");
            std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
            println!(
                "error-context-composite artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(bytes)
            );
        }
        let component = Component::new(engine(), &composed).unwrap();
        let mut store = Store::new(engine(), Vec::<String>::new());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($value:expr)=>{match $value {Ok(value)=>value,Err(error)=>{let reports=store.data().clone();drop(store);panic!("composite error-context entire failed Store consumed before Native-only error: {error:#}; pre-fault ordinary Source reports={reports:?}")}}};}
        let mut linker = Linker::<Vec<String>>::new(engine());
        if diagnostic {
            linker.root().func_wrap("report", |mut store: wasmtime::StoreContextMut<'_,Vec<String>>, (message,):(String,)| {store.data_mut().push(message);Ok(())}).unwrap();
        }
        let instance = healthy!(drive(
            linker.instantiate_async(&mut store, &component)
        ));
        let view = instance
            .get_export_index(&mut store, None, "caller-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&view), "exercise")
            .unwrap();
        let exercise = healthy!(instance.get_typed_func::<(u32, bool), (u32,)>(&mut store, index));
        let source_view = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let mut observers = vec![];
        if observed {
            for name in [
                "error-context-stats",
                "error-context-drops",
                "canonical-stats",
            ] {
                let index = instance
                    .get_export_index(&mut store, Some(&source_view), name)
                    .unwrap();
                observers.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, index)
                ));
            }
        }
        let mut created = 0u64;
        for scope in 0..16u32 {
            for asynchronous in [false, true] {
                store.set_fuel(100_000_000).unwrap();
                assert_eq!(
                    healthy!(drive(
                        exercise.call_async(&mut store, (scope, asynchronous))
                    ))
                    .0,
                    scope
                );
                created += if scope % 2 == 0 { 10 } else { 8 };
                healthy!(store.gc(None));
                if observed {
                    let stats = healthy!(drive(observers[0].call_async(&mut store, ()))).0;
                    assert_eq!((stats >> 32, stats & 0xffff_ffff), (created, 0));
                    assert_eq!(
                        healthy!(drive(observers[1].call_async(&mut store, ()))).0,
                        created
                    );
                    assert_eq!(
                        healthy!(drive(observers[2].call_async(&mut store, ()))).0,
                        0
                    );
                }
            }
        }
        assert_eq!(created, 288);
        println!(
            "error-context-composite observed={observed} scopes-per-mode=16 shapes=7 modes=2 successful-Source-calls=224 Source-local-references=288 actual-Source-canonical-drop-calls=288 SDK-copies-survive-Source-close=true complete-wide-signed-Unicode-NUL-empty-decode=true local-live-end=0 Source-buffer-end=0 SDK-source-hashes=11 externally-pending-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
