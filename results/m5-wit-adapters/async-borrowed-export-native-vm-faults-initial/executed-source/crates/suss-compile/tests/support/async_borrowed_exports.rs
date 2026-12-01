//! Public file-AOT regression for incoming asynchronous borrowed resources.
//! Compilation/validation here is separate from executing lifetime acceptance.
use super::*;
const CANONICAL: &str = "test:async-borrowed-exports/storage@1.0.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn open [value] (host/open value))
(defn read [owner] (host/read owner))
(defn identity [owner] (host/identity owner))
(defn run [owner ticket]
 (future (await (host/wait ticket)) (host/read owner)))
(defn nested [packet ticket]
 (future
  (await (host/wait ticket))
  (if (and (= (nth packet 0) :some) (seq (nth packet 1)))
   (host/read (:owner (first (nth packet 1)))) 0)))"#;
fn schema(profile: &str, canonical: bool) -> String {
    let member = match profile {
        "method" => "inspect:async func(ticket:u32)->u64;",
        "static" => "inspect:static async func(packet:option<list<parcel>>,ticket:u32)->u64;",
        "scalar" | "nested" => "",
        _ => panic!("unknown probe profile"),
    };
    let nested = matches!(profile, "nested" | "static");
    let record = if nested {
        "record parcel {owner:borrow<counter>,note:tuple<u64,string>,}"
    } else {
        ""
    };
    let provider = if canonical {
        "import storage;"
    } else {
        "import maker:storage;"
    };
    let exports = if matches!(profile, "method" | "static") {
        "export service:storage; export mirror:storage;".to_owned()
    } else {
        let (use_type, parameter) = if nested {
            ("parcel", "packet:option<list<parcel>>")
        } else {
            ("counter", "owner:borrow<counter>")
        };
        format!("use storage.{{{use_type}}}; export run:async func({parameter},ticket:u32)->u64;")
    };
    format!(
        "package test:async-borrowed-exports@1.0.0;\ninterface storage {{resource counter {{constructor(value:u64); read:func()->u64; identity:func()->u32; {member}}} {record}}}\nworld api {{{provider} import wait:async func(ticket:u32)->bool; {exports}}}"
    )
}
fn options(profile: &str, canonical: bool) -> AotOptions {
    let provider = if canonical { CANONICAL } else { "maker" };
    let mut value = AotOptions {
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{provider}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        ..Default::default()
    };
    if !canonical && matches!(profile, "scalar" | "nested") {
        // A world-level use of storage's type adds its canonical provider.
        // Preserve both actual providers and give every selected callable a
        // distinct explicit binding. The root argument belongs to storage.
        for (_, source) in &mut value.imports {
            *source = Symbol::namespaced("host", format!("alias-{}", source.name));
        }
        value.imports.extend(
            [
                ("[constructor]counter", "open"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
            ]
            .into_iter()
            .map(|(path, name)| {
                (
                    format!("{CANONICAL}#{path}"),
                    Symbol::namespaced("host", name),
                )
            }),
        );
    }
    if matches!(profile, "method" | "static") {
        let member = if profile == "method" {
            "[method]counter.inspect"
        } else {
            "[static]counter.inspect"
        };
        value.async_imports.push(AsyncImportMapping {
            wit_name: format!("{provider}#{member}"),
            source: Symbol::namespaced("host", "remote-inspect"),
        });
        for instance in ["service", "mirror"] {
            for (path, name) in [
                ("[constructor]counter", "open"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
                (member, if profile == "method" { "run" } else { "nested" }),
            ] {
                value.exports.push((
                    format!("{instance}#{path}"),
                    Symbol::namespaced("app", name),
                ));
            }
        }
    } else {
        value.exports.push((
            "run".into(),
            Symbol::namespaced("app", if profile == "nested" { "nested" } else { "run" }),
        ));
    }
    value
}
#[test]
fn public_aot_accepts_incoming_borrows_for_pending_functions_methods_and_statics() {
    let mut failures = vec![];
    let mut cases = 0;
    for profile in ["scalar", "nested", "method", "static"] {
        for canonical in [false, true] {
            let schema = schema(profile, canonical);
            let options = options(profile, canonical);
            let mut resolve = wit_parser::Resolve::default();
            let package = resolve.push_str("api.wit", &schema).unwrap();
            let world = resolve.select_world(&[package], Some("api")).unwrap();
            let mut exported_async = 0;
            for (importing, items) in [
                (true, &resolve.worlds[world].imports),
                (false, &resolve.worlds[world].exports),
            ] {
                let mut paths = vec![];
                for (key, item) in items {
                    let name = resolve.name_world_key(key);
                    let functions = match item {
                        wit_parser::WorldItem::Interface { id, .. } => resolve.interfaces[*id]
                            .functions
                            .iter()
                            .map(|(member, f)| (format!("{name}#{member}"), f))
                            .collect::<Vec<_>>(),
                        wit_parser::WorldItem::Function(f) => vec![(name, f)],
                        wit_parser::WorldItem::Type { .. } => vec![],
                    };
                    for (path, f) in functions {
                        paths.push(path);
                        if !importing && f.kind.is_async() {
                            exported_async += 1;
                            match profile {
                                "method" => {
                                    let wit_parser::FunctionKind::AsyncMethod(resource) = f.kind
                                    else {
                                        panic!("not an upstream AsyncMethod")
                                    };
                                    let wit_parser::Type::Id(receiver) = f.params[0].ty else {
                                        panic!("implicit receiver absent")
                                    };
                                    assert!(
                                        matches!(resolve.types[receiver].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(id))if id==resource)
                                    );
                                }
                                "static" => assert!(matches!(
                                    f.kind,
                                    wit_parser::FunctionKind::AsyncStatic(_)
                                )),
                                _ => {
                                    assert_eq!(f.kind, wit_parser::FunctionKind::AsyncFreestanding)
                                }
                            }
                            let mut live = wit_parser::LiveTypes::default();
                            live.add_func(&resolve, f);
                            assert!(live.iter().any(|id| matches!(
                                resolve.types[id].kind,
                                wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))
                            )));
                        }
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
                println!(
                    "borrowed-export-probe profile={profile} canonical={canonical} importing={importing} complete-selected-paths={paths:?}"
                );
            }
            assert_eq!(
                exported_async,
                if matches!(profile, "method" | "static") {
                    2
                } else {
                    1
                }
            );
            println!(
                "public-file-aot incoming-borrow profile={profile} canonical={canonical} compiler-source-sha256={}",
                suss_compile::compiler_source_sha256()
            );
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("app.sus");
            let wit = dir.path().join("api.wit");
            std::fs::write(&source, SOURCE).unwrap();
            std::fs::write(&wit, schema).unwrap();
            match compile_file_with_options(&source, &wit, Some("api"), &[], &options) {
                Ok(bytes) => {
                    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                        .validate_all(&bytes)
                        .unwrap();
                    artifact(
                        &format!("incoming-borrow-probe-{profile}-canonical-{canonical}"),
                        &bytes,
                    );
                    println!(
                        "borrowed-export-probe profile={profile} canonical={canonical} validated=true runtime-cases=0"
                    );
                }
                Err(error) => {
                    println!(
                        "borrowed-export-probe profile={profile} canonical={canonical} public-AOT-error={error:?} runtime-cases=0"
                    );
                    failures.push((profile, canonical, error));
                }
            }
            cases += 1;
        }
    }
    assert_eq!(cases, 8);
    assert!(
        failures.is_empty(),
        "incoming asynchronous borrowed exports still reject: {failures:?}"
    );
}

#[path = "async_borrowed_export_lifetimes.rs"]
mod lifetimes;

#[path = "async_borrowed_export_rust.rs"]
mod generated_rust;

fn driver_exports(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(section) if depth == 0 => {
                for export in section {
                    let export = export.unwrap();
                    if export.name.name.starts_with("async-retirement-stats") {
                        names.push(export.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert!(!names.is_empty());
    names
}

#[path = "async_borrowed_export_authority.rs"]
mod authority;

#[path = "async_borrowed_export_arguments.rs"]
mod arguments;

#[path = "async_borrowed_export_faults.rs"]
mod faults;
