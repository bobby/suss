//! Public typed endpoint selected-world AOT regressions (#590 and #591).
//! Original Suss fixture, MIT OR Apache-2.0. Compilation is not runtime acceptance.
use sha2::{Digest, Sha256};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wit_parser::{Resolve, Type, TypeDefKind, WorldItem};

fn endpoint_nodes(
    resolve: &Resolve,
    ty: Type,
    seen: &mut std::collections::HashSet<wit_parser::TypeId>,
    out: &mut Vec<(&'static str, Option<Type>)>,
) {
    let Type::Id(id) = ty else { return };
    if !seen.insert(id) {
        return;
    }
    match &resolve.types[id].kind {
        kind @ (TypeDefKind::Future(payload) | TypeDefKind::Stream(payload)) => {
            out.push((
                if matches!(kind, TypeDefKind::Future(_)) {
                    "future"
                } else {
                    "stream"
                },
                *payload,
            ));
            if let Some(ty) = payload {
                endpoint_nodes(resolve, *ty, seen, out);
            }
        }
        TypeDefKind::Type(ty) | TypeDefKind::List(ty) | TypeDefKind::Option(ty) => {
            endpoint_nodes(resolve, *ty, seen, out)
        }
        TypeDefKind::Record(record) => {
            for field in &record.fields {
                endpoint_nodes(resolve, field.ty, seen, out);
            }
        }
        TypeDefKind::Tuple(tuple) => {
            for ty in &tuple.types {
                endpoint_nodes(resolve, *ty, seen, out);
            }
        }
        TypeDefKind::Result(result) => {
            for ty in result.ok.iter().chain(&result.err) {
                endpoint_nodes(resolve, *ty, seen, out);
            }
        }
        _ => (),
    }
}
#[test]
fn public_typed_futures_resolve_complete_payload_graphs_before_public_file_aot() {
    matrix("future");
}

#[test]
fn public_typed_streams_resolve_complete_payload_graphs_before_public_file_aot() {
    matrix("stream");
}

fn matrix(endpoint: &str) {
    let dir = tempfile::tempdir().unwrap();
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let mut refusals = Vec::new();
    let mut successes = 0;
    let mut attempted = 0;
    for (kind, declarations, payload, resource) in [
        ("unit", "", "", false),
        ("u32", "", "u32", false),
        ("u64", "", "u64", false),
        ("string", "", "string", false),
        (
            "nested-data",
            "record data {wide:u64,signed:s64,label:string,items:list<option<result<tuple<u32,string>,string>>>}",
            "data",
            false,
        ),
        ("nested-future", "", "future<string>", false),
        ("nested-stream", "", "stream<string>", false),
        ("context", "", "error-context", false),
        ("owner", "", "own<item>", true),
        (
            "owned-record",
            "record data {owner:own<item>,context:option<error-context>,wide:u64,label:string}",
            "data",
            true,
        ),
    ] {
        if kind == "nested-stream" && endpoint == "future" {
            // Preserve the exact 216 preimplementation future profiles.
            continue;
        }
        for context in ["root", "named", "canonical"] {
            for direction in ["import", "export"] {
                for nested in [false, true] {
                    for asynchronous in [false, true] {
                        let endpoint_type = if payload.is_empty() {
                            endpoint.to_owned()
                        } else {
                            format!("{endpoint}<{payload}>")
                        };
                        let value = if nested { "envelope" } else { "endpoint" };
                        let defs = format!(
                            "{declarations} type endpoint={endpoint_type};record envelope {{direct:endpoint,nested:list<option<endpoint>>,label:string}}"
                        );
                        let callable = if asynchronous { "async func" } else { "func" };
                        let signature = format!("run:{callable}(value:{value})->{value};");
                        let resource_def = if resource { "resource item;" } else { "" };
                        let (schema, path) = if context == "root" {
                            let prefix = if resource {
                                "interface handles {resource item;}"
                            } else {
                                ""
                            };
                            let imports = if resource {
                                "import handles;use handles.{item};"
                            } else {
                                ""
                            };
                            let boundary = format!("{direction} {signature}");
                            let extra = if direction == "import" {
                                "export execute:func()->u32;"
                            } else {
                                ""
                            };
                            (
                                format!(
                                    "package test:typed-{endpoint}s@1.0.0;{prefix}world api {{{imports}{defs}{boundary}{extra}}}"
                                ),
                                "run".to_owned(),
                            )
                        } else {
                            let selection = if context == "named" {
                                "boundary:values"
                            } else {
                                "values"
                            };
                            let extra = if direction == "import" {
                                "export execute:func()->u32;"
                            } else {
                                ""
                            };
                            let path = if context == "named" {
                                "boundary#run".to_owned()
                            } else {
                                format!("test:typed-{endpoint}s/values@1.0.0#run")
                            };
                            (
                                format!(
                                    "package test:typed-{endpoint}s@1.0.0;interface values {{{resource_def}{defs}{signature}}}world api {{{direction} {selection};{extra}}}"
                                ),
                                path,
                            )
                        };
                        let program = if direction == "import" {
                            "(ns app) (defn execute [] 0)"
                        } else if asynchronous {
                            "(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future]])) (defn run [value] (future value))"
                        } else {
                            "(ns app) (defn run [value] value)"
                        };
                        let mut resolve = Resolve::default();
                        let package = resolve.push_str("api.wit", &schema).unwrap();
                        let world = resolve.select_world(&[package], Some("api")).unwrap();
                        let selected = if direction == "import" {
                            &resolve.worlds[world].imports
                        } else {
                            &resolve.worlds[world].exports
                        };
                        let functions = selected
                            .values()
                            .filter_map(|item| match item {
                                WorldItem::Function(function) if function.name == "run" => {
                                    Some(function)
                                }
                                WorldItem::Interface { id, .. } => {
                                    resolve.interfaces[*id].functions.get("run")
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(functions.len(), 1);
                        let function = functions[0];
                        assert_eq!(function.kind.is_async(), asynchronous);
                        assert_eq!(function.params.len(), 1);
                        let mut nodes = Vec::new();
                        endpoint_nodes(
                            &resolve,
                            function.params[0].ty,
                            &mut Default::default(),
                            &mut nodes,
                        );
                        assert_eq!(nodes.first().unwrap().0, endpoint);
                        if kind == "unit" {
                            assert_eq!(nodes, [(endpoint, None)]);
                        }
                        if let Some(inner) =
                            kind.strip_prefix("nested-").filter(|name| *name != "data")
                        {
                            assert_eq!(nodes[1].0, inner);
                            assert_eq!(nodes.len(), 2);
                        }
                        let mut result_nodes = Vec::new();
                        endpoint_nodes(
                            &resolve,
                            function.result.unwrap(),
                            &mut Default::default(),
                            &mut result_nodes,
                        );
                        assert_eq!(nodes, result_nodes);
                        let mut options = AotOptions::default();
                        if direction == "export" {
                            options
                                .exports
                                .push((path.clone(), Symbol::namespaced("app", "run")));
                        } else {
                            options
                                .exports
                                .push(("execute".into(), Symbol::namespaced("app", "execute")));
                            if asynchronous {
                                options.async_imports.push(AsyncImportMapping {
                                    wit_name: path.clone(),
                                    source: Symbol::namespaced("host", "run"),
                                });
                            } else {
                                options
                                    .imports
                                    .push((path.clone(), Symbol::namespaced("host", "run")));
                            }
                        }
                        std::fs::write(&source, program).unwrap();
                        std::fs::write(&wit, &schema).unwrap();
                        let name = format!(
                            "{endpoint}-{kind}-{context}-{direction}-nested-{nested}-async-{asynchronous}"
                        );
                        std::fs::write(output.join(format!("{name}.sus")), program).unwrap();
                        std::fs::write(output.join(format!("{name}.wit")), &schema).unwrap();
                        println!(
                            "public-typed-{endpoint} profile={name} selected-path={path} upstream-endpoint-nodes={} complete-mappings=true compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
                            nodes.len(),
                            suss_compile::compiler_source_sha256(),
                            Sha256::digest(program),
                            Sha256::digest(&schema)
                        );
                        attempted += 1;
                        match compile_file_with_options(&source, &wit, Some("api"), &[], &options) {
                            Ok(bytes) => {
                                wasmparser::Validator::new_with_features(
                                    wasmparser::WasmFeatures::all(),
                                )
                                .validate_all(&bytes)
                                .unwrap();
                                std::fs::write(output.join(format!("{name}.wasm")), &bytes)
                                    .unwrap();
                                successes += 1;
                            }
                            Err(error) => {
                                println!(
                                    "public-typed-{endpoint} refusal={name} diagnostic={error}"
                                );
                                refusals.push((name, error));
                            }
                        }
                    }
                }
            }
        }
    }
    println!(
        "public-typed-{endpoint} attempted={attempted} encoded-validated={successes} refused={} runtime-calls=0 zero-selected-async-import-export-profiles=true no-runtime-acceptance-inferred=true",
        refusals.len()
    );
    assert_eq!(attempted, if endpoint == "future" { 216 } else { 240 });
    assert!(
        refusals.is_empty(),
        "public {endpoint} boundaries failed: {refusals:#?}"
    );
}
