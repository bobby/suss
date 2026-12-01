//! Original Suss fixture derived from the adjacent imported-static regression.
//! Execute unchanged upstream AsyncStatic kinds through selected export instances.
use super::super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn make [value ticket] (future (await (host/make value ticket))))
(defn relay [value ticket] (future (await (host/relay value ticket))))
(defn consume [value ticket] (future (await (host/consume value ticket))))"#;

fn compile(canonical: bool) -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    let mut schema = super::WIT.replace(
        " export run:async func(value:u64,close:bool)->u64;",
        " export service:factory; export mirror:factory;",
    );
    assert!(schema.contains("export service:factory; export mirror:factory;"));
    if canonical { schema = schema.replace(" import maker:factory;", " import factory;"); }
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: ["service", "mirror"].into_iter().flat_map(|instance| {
            ["make", "relay", "consume"].into_iter().map(move |name| (
                format!("{instance}#[static]marker.{name}"), Symbol::namespaced("app", name),
            ))
        }).collect(),
        async_imports: ["make", "relay", "consume"].into_iter().map(|name| AsyncImportMapping {
            wit_name: format!("{}#[static]marker.{name}", super::provider(canonical)),
            source: Symbol::namespaced("host", name),
        }).collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [(true, &resolve.worlds[world].imports), (false, &resolve.worlds[world].exports)] {
        let mut actual = Vec::new();
        for (key, item) in items {
            if let wit_parser::WorldItem::Interface { id, .. } = item {
                for (name, function) in &resolve.interfaces[*id].functions {
                    assert!(matches!(function.kind, wit_parser::FunctionKind::AsyncStatic(_)));
                    actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
        }
        let mut mapped = if importing { options.async_imports.iter().map(|m| m.wit_name.clone()).collect::<Vec<_>>() }
            else { options.exports.iter().map(|m| m.0.clone()).collect::<Vec<_>>() };
        actual.sort(); mapped.sort(); assert_eq!(actual, mapped);
        println!("upstream-async-static-exports importing={importing} paths={actual:?}");
    }
    println!("public-file-aot async-resource-static-exports canonical-provider={canonical} zero-sync-mappings=true compiler-source-sha256={}", suss_compile::compiler_source_sha256());
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all()).validate_all(&bytes).unwrap();
    bytes
}
#[test]
fn async_resource_static_exports_preserve_imported_owner_identity() {
    for canonical in [false, true] {
        let bytes = compile(canonical);
        artifact(&format!("async-resource-static-exports-canonical-{canonical}-observed-false"), &bytes);
    }
}
