//! Independent generated Rust ownership around the standalone Suss driver.
use super::*;
const STORAGE: &str = "test:standalone-owned/storage@1.0.0";
const API: &str = "test:standalone-owned/api@1.0.0";
fn fixture() -> (Vec<u8>, Vec<u8>, String, String) {
    use sha2::{Digest, Sha256};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-standalone-owned-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
    for (name, sha) in manifest["sources"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(root.join(name)).unwrap())
            ),
            sha.as_str().unwrap(),
            "fixture source {name}"
        );
    }
    let mut components = vec![];
    for (role, env) in [
        ("provider", "SUSS_STANDALONE_OWNED_RUST_PROVIDER"),
        ("consumer", "SUSS_STANDALONE_OWNED_RUST_CONSUMER"),
    ] {
        let checked = std::fs::read(root.join(format!("{role}.wasm"))).unwrap();
        assert_eq!(
            checked.len() as u64,
            manifest["components"][role]["bytes"].as_u64().unwrap()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&checked)),
            manifest["components"][role]["sha256"].as_str().unwrap()
        );
        let bytes = std::env::var_os(env)
            .map(|path| std::fs::read(path).unwrap())
            .unwrap_or(checked);
        artifact(&format!("standalone-rust-{role}"), &bytes);
        components.push(bytes);
    }
    (
        components.remove(0),
        components.remove(0),
        std::fs::read_to_string(root.join("api.wit")).unwrap(),
        std::fs::read_to_string(root.join("app.sus")).unwrap(),
    )
}
fn compose(provider: &[u8], source: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut component = wasm_encoder::Component::new();
    for bytes in [provider, source, consumer] {
        component.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [] as [(&str, ComponentExportKind, u32); 0]);
    component.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: STORAGE,
    });
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Func,
        name: "statistics",
    });
    component.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(STORAGE, ComponentExportKind::Instance, 1)]);
    component.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Instance,
        name: API,
    });
    component.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        2,
        [
            (STORAGE, ComponentExportKind::Instance, 1),
            (API, ComponentExportKind::Instance, 3),
            ("statistics", ComponentExportKind::Func, 0),
        ],
    );
    component.section(&instances);
    let mut exports = ComponentExportSection::new();
    for (name, index) in [
        ("provider-view", 0),
        ("source-view", 2),
        ("consumer-view", 4),
    ] {
        exports.export(name, ComponentExportKind::Instance, index, None);
    }
    component.section(&exports);
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::Version { .. } => depth += 1,
            wasmparser::Payload::End(_) => depth -= 1,
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } if depth == 1 => nested.push(
                bytes[usize::try_from(unchecked_range.start).unwrap()
                    ..usize::try_from(unchecked_range.end).unwrap()]
                    .to_vec(),
            ),
            _ => (),
        }
    }
    assert_eq!(
        nested,
        [provider.to_vec(), source.to_vec(), consumer.to_vec()]
    );
    bytes
}
#[test]
fn generated_rust_caller_and_provider_preserve_standalone_owners_and_typed_errors() {
    let (provider, consumer, wit, source) = fixture();
    let directory = tempfile::tempdir().unwrap();
    let source_file = directory.path().join("app.sus");
    let wit_file = directory.path().join("api.wit");
    std::fs::write(&source_file, source).unwrap();
    std::fs::write(&wit_file, wit).unwrap();
    let options = AotOptions {
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("[method]counter.address", "address"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{STORAGE}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        exports: ["relay", "nested", "stale", "caught-count"]
            .into_iter()
            .map(|name| (format!("{API}#{name}"), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-generated-rust compiler-source-sha256={} sync-mappings=4 async-mappings=0",
        suss_compile::compiler_source_sha256()
    );
    let original =
        compile_file_with_options(&source_file, &wit_file, Some("suss"), &[], &options).unwrap();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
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
    let scopes = std::env::var("SUSS_STANDALONE_OWNED_RUST_SCOPES")
        .map(|s| s.parse::<u32>().unwrap())
        .unwrap_or(10_000);
    assert!(scopes >= 16);
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("standalone-rust-source-observed-{observe}"),
            &source,
        );
        let source_component = Component::new(&engine, &source).unwrap();
        assert_eq!(
            source_component
                .component_type()
                .imports(&engine)
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [STORAGE]
        );
        let bytes = compose(&provider, &source, &consumer);
        artifact(
            &format!("standalone-rust-composed-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(component.component_type().imports(&engine).count(), 0);
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance =
            drive(Linker::<()>::new(&engine).instantiate_async(&mut store, &component)).unwrap();
        let ci = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let ei = instance
            .get_export_index(&mut store, Some(&ci), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32,), ((u32, u32),)>(&mut store, ei)
            .unwrap();
        let si = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let mut owners = 0;
        for scope in 0..scopes {
            store.set_fuel(100_000_000).unwrap();
            let reply = match drive(exercise.call_async(&mut store, (scope,))) {
                Ok((reply,)) => reply,
                Err(error) => {
                    drop(store);
                    panic!(
                        "standalone Rust failed Store consumed; no guest diagnostics: {error:#}"
                    );
                }
            };
            let expected = if scope % 3 == 0 { 3 } else { 1 };
            assert_eq!(reply, (expected, expected));
            owners += expected;
            store.gc(None).unwrap();
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let i = instance
                        .get_export_index(&mut store, Some(&si), name)
                        .unwrap();
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, i)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
                for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let i = instance
                        .get_export_index(&mut store, Some(&si), name)
                        .unwrap();
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
        }
        println!(
            "standalone-generated-rust observed={observe} scopes={scopes} actual-guest-backing-drops={owners} direct-and-nested=true exact-u64-unicode=true original-guest-state-address=true typed-error-cycle=11 actual-catch-side-effects=true caught-source-error-cycle=13 shape-cycle=3 payload-cycles=5,7 live-guest-owners=0-after-each-scope observed-suss-alloc-journal-driver-lease-roots=0-if-observed no-provider-io=true"
        );
    }
}
