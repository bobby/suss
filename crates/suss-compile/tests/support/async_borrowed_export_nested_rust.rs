//! Actual independent Rust callers of exported borrowed methods/static packets.
use super::*;
const PROVIDER: &str = "test:incoming-borrow-nested-rust/storage@1.0.0";
const FIXTURE: &str = "../../tests/fixtures/wit-incoming-borrow-nested-rust";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn view-owners [view]
 (let [base (into [(:first view) (nth (:pair view) 0)] (:rest view))
       base (if (some? (:maybe view)) (conj base (:maybe view)) base)]
  (if (suss.result/ok? (:outcome view)) (conj base (suss.result/value (:outcome view))) base)))
(defn owners [packet]
 (reduce (fn [acc view] (into acc (view-owners view))) [(:anchor packet)]
  (or (:payload packet) [])))
(defn retained [ticket leaf]
 (try (suss.result/ok (host/read (nth (get @held ticket) leaf))) (catch :default error (suss.result/err "expired"))))
(defn open [value] (host/open value)) (defn read [owner] (host/read owner))
(defn identity [owner] (host/identity owner)) (defn address [owner] (host/address owner))
(defn statistics [] (host/statistics))
(defn verify [views value id address]
 (doseq [owner views]
  (when-not (and (== value (host/read owner)) (== id (host/identity owner)) (== address (host/address owner)))
   (throw "independent recursive physical identity changed"))))
(defn work [receiver packet ticket fail source-error static]
 (future
  (let [views (if static (owners packet) (into [receiver] (owners packet)))
        value (:value packet) label (:label packet) id (host/identity (:anchor packet)) address (host/address (:anchor packet))]
   (swap! held assoc ticket views)
   (verify views value id address)
   (doseq [owner views]
    (when-not (and (rejected (fn [] (suss.resource/close! owner))) (rejected (fn [] (suss.resource/await-borrows owner))))
     (throw "independent incoming view acquired owner authority")))
   (try
    (let [reply (await (if static (host/gather packet ticket fail source-error) (host/inspect receiver packet ticket fail source-error)))]
     (if (suss.result/err? reply) reply
      (do (when source-error (throw [:source ticket]))
       (suss.result/ok (-> (suss.result/value reply) (assoc :label (str label "✓")) (update :items conj (list value (str "tail-" label))))))))
    (catch :default error (if (= error [:source ticket]) (suss.result/err (str "caught-source-" ticket)) (throw error)))
    (finally (verify views value id address))))))
(defn inspect [owner packet ticket fail source-error] (work owner packet ticket fail source-error false))
(defn gather [packet ticket fail source-error] (work nil packet ticket fail source-error true))"#;
fn compile() -> Vec<u8> {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let api = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let schema = api[..api.find("world rust-provider").unwrap()].to_owned()
        + "world api {import storage;export service:storage;export retained:func(ticket:u32,leaf:u32)->result<u64,string>;}";
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let members = [
        ("[constructor]counter", "open"),
        ("[method]counter.read", "read"),
        ("[method]counter.identity", "identity"),
        ("[method]counter.address", "address"),
        ("[method]counter.inspect", "inspect"),
        ("[static]counter.gather", "gather"),
        ("statistics", "statistics"),
    ];
    let options = AotOptions {
        exports: members
            .iter()
            .map(|(path, name)| (format!("service#{path}"), Symbol::namespaced("app", *name)))
            .chain([("retained".into(), Symbol::namespaced("app", "retained"))])
            .collect(),
        imports: members
            .iter()
            .filter(|(path, _)| !path.ends_with("inspect") && !path.ends_with("gather"))
            .map(|(path, name)| {
                (
                    format!("{PROVIDER}#{path}"),
                    Symbol::namespaced("host", *name),
                )
            })
            .collect(),
        async_imports: members
            .iter()
            .filter(|(path, _)| path.ends_with("inspect") || path.ends_with("gather"))
            .map(|(path, name)| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{path}"),
                source: Symbol::namespaced("host", *name),
            })
            .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        let mut paths = vec![];
        let mut kinds = vec![];
        for (key, item) in items {
            let name = resolve.name_world_key(key);
            match item {
                wit_parser::WorldItem::Interface { id, .. } => {
                    for (member, f) in &resolve.interfaces[*id].functions {
                        paths.push(format!("{name}#{member}"));
                        if f.kind.is_async() {
                            kinds.push(
                                if matches!(f.kind, wit_parser::FunctionKind::AsyncMethod(_)) {
                                    "method"
                                } else {
                                    assert!(matches!(
                                        f.kind,
                                        wit_parser::FunctionKind::AsyncStatic(_)
                                    ));
                                    "static"
                                },
                            );
                        }
                    }
                }
                wit_parser::WorldItem::Function(_) => paths.push(name),
                wit_parser::WorldItem::Type { .. } => (),
            }
        }
        let mut mapped = if importing {
            options
                .imports
                .iter()
                .map(|m| m.0.clone())
                .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
                .collect::<Vec<_>>()
        } else {
            options
                .exports
                .iter()
                .map(|m| m.0.clone())
                .collect::<Vec<_>>()
        };
        paths.sort();
        mapped.sort();
        assert_eq!(paths, mapped);
        kinds.sort();
        assert_eq!(kinds, ["method", "static"]);
        println!(
            "incoming-nested-Rust importing={importing} complete-paths={paths:?} upstream-method-and-static=true"
        );
    }
    println!(
        "public-file-aot incoming-nested-Rust compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn generated_compose(provider: &[u8], source: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .async_(true)
        .params([("ticket", PrimitiveValType::U32)])
        .result(Some(PrimitiveValType::Bool.into()));
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::Bool.into()));
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("wait", ComponentTypeRef::Func(0));
    imports.import("gate", ComponentTypeRef::Func(1));
    outer.section(&imports);
    for bytes in [provider, source, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [("wait", ComponentExportKind::Func, 0)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: PROVIDER,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(PROVIDER, ComponentExportKind::Instance, 1)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Instance,
        name: "service",
    });
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Func,
        name: "retained",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        2,
        [
            ("service", ComponentExportKind::Instance, 3),
            ("retained", ComponentExportKind::Func, 2),
            ("gate", ComponentExportKind::Func, 1),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("provider-view", ComponentExportKind::Instance, 0, None);
    exports.export("source-view", ComponentExportKind::Instance, 2, None);
    exports.export("consumer-view", ComponentExportKind::Instance, 4, None);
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
    assert_eq!(nested, vec![provider, source, consumer]);
    bytes
}
fn generated_fixtures() -> (Vec<u8>, Vec<u8>) {
    use sha2::{Digest, Sha256};
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let hashes = manifest["source_hashes"].as_object().unwrap();
    assert_eq!(hashes.len(), 9);
    for (name, expected) in hashes {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            expected.as_str().unwrap(),
            "unrecorded fixture source {name}"
        );
    }
    let mut components = vec![];
    for name in ["provider", "consumer"] {
        let bytes = std::fs::read(fixture.join(format!("{name}.wasm"))).unwrap();
        assert_eq!(
            bytes.len() as u64,
            manifest[name]["component_bytes"].as_u64().unwrap()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            manifest[name]["component_sha256"].as_str().unwrap()
        );
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        artifact(&format!("incoming-nested-rust-{name}"), &bytes);
        components.push(bytes);
    }
    let consumer = components.pop().unwrap();
    (components.pop().unwrap(), consumer)
}
#[test]
fn generated_rust_calls_exported_methods_and_statics_with_recursive_borrowed_packets() {
    let (provider, consumer) = generated_fixtures();
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_NESTED_RUST_SCOPES")
        .map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-nested-rust-source-observed-{observe}"),
            &source,
        );
        let drivers = if observe {
            super::super::driver_exports(&source)
        } else {
            vec![]
        };
        let bytes = generated_compose(&provider, &source, &consumer);
        artifact(
            &format!("incoming-nested-rust-composed-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(RustGate::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {
            ($value:expr) => {
                match $value {
                    Ok(v) => v,
                    Err(error) => {
                        drop(store);
                        eprintln!(
                            "incoming-nested-rust-failed-store-consumed native={:?}",
                            trace
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                        );
                        panic!("generated borrowed interop: {error:#}")
                    }
                }
            };
        }
        let instance = healthy!(drive(
            generated_linker().instantiate_async(&mut store, &component)
        ));
        let ci = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let ei = instance
            .get_export_index(&mut store, Some(&ci), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32, u32), ((u32, u32),)>(&mut store, ei)
            .unwrap();
        let si = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        for mode in 0..2 {
            for scope in 0..scopes {
                *trace.lock().unwrap() = RustGate {
                    first: if scope % 2 == 0 { 10 } else { 20 },
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let ((backings, operations),) =
                    healthy!(drive(exercise.call_async(&mut store, (scope, mode))));
                assert_eq!((backings, operations), (2, 2));
                healthy!(store.gc(None));
                {
                    let state = trace.lock().unwrap();
                    assert_eq!(state.acknowledgments, 2);
                    assert_eq!(state.returned, vec![state.first, 30 - state.first]);
                    assert_eq!(state.dropped, state.returned);
                    assert_eq!(state.started.len(), 2);
                    assert_eq!(state.pending_gc, 2);
                    assert_eq!(state.suspended_gc, 2);
                }
                if observe {
                    for (name, bound) in [
                        ("canonical-stats", 0),
                        ("async-ownership-stats", 128),
                        ("owned-result-stats", 2),
                    ] {
                        let i = instance
                            .get_export_index(&mut store, Some(&si), name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, i)
                            .unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= bound);
                    }
                    for name in &drivers {
                        let i = instance
                            .get_export_index(&mut store, Some(&si), name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, i)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                if scope < 4 || (scope + 1) % 1000 == 0 {
                    println!(
                        "incoming-nested-rust observed={observe} mode={mode} scope={scope} physical-backing=2 native-io=2 pending-sibling-isolated=true caller-owns=true incoming-borrow-forwarded=true expired-view-rejected=true normal-typed-caught-Source-errors=true live=0"
                    );
                }
            }
            println!(
                "incoming-nested-rust observed={observe} mode={mode} scopes={scopes} scope-pairs={scopes} recursive-shapes=4 inner-shapes=4 actual-method-and-static=true physical-backing-drops={} native-io={} callback-entry-GC={} checked-post-Pending-gate-GC={} checked-return-GC={scopes} both-generated-Rust-components=true owner-only-waiter-API-rejected=true both-directions=true healthy-roots-empty=true drivers={} live=0",
                2 * scopes,
                2 * scopes,
                2 * scopes,
                2 * scopes,
                drivers.len()
            );
        }
    }
}
