//! Public selected-world AOT baseline for opaque error-context values.
//! Original Suss fixture, MIT OR Apache-2.0. AOT coverage; runtime evidence is separate.
#![cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
// Explicit override is for focused runs; acceptance defaults remain 10,000.
fn context_scopes() -> u32 {
    let scopes = std::env::var("SUSS_ERROR_CONTEXT_SCOPES").map_or(10_000, |v| {
        v.parse::<u32>().expect("invalid context scope override")
    });
    assert!(
        (1..(1 << 24)).contains(&scopes),
        "context scopes must fit the SDK profile field"
    );
    scopes
}
fn contains(resolve: &wit_parser::Resolve, ty: wit_parser::Type, kind: &str) -> bool {
    use wit_parser::{Type, TypeDefKind};
    match ty {
        Type::ErrorContext => kind == "error-context",
        Type::Id(id) => match &resolve.types[id].kind {
            TypeDefKind::Future(_) => kind == "future",
            TypeDefKind::Stream(_) => kind == "stream",
            TypeDefKind::Type(t) | TypeDefKind::List(t) | TypeDefKind::Option(t) => {
                contains(resolve, *t, kind)
            }
            TypeDefKind::Record(record) => {
                record.fields.iter().any(|f| contains(resolve, f.ty, kind))
            }
            TypeDefKind::Tuple(tuple) => tuple.types.iter().any(|t| contains(resolve, *t, kind)),
            TypeDefKind::Result(result) => result
                .ok
                .iter()
                .chain(result.err.iter())
                .any(|t| contains(resolve, *t, kind)),
            _ => false,
        },
        _ => false,
    }
}
#[test]
fn public_error_context_validates_complete_selected_world_aot_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let mut refusals = vec![];
    let mut successes = 0;
    for (kind, leaf) in [("error-context", "error-context")] {
        for context in ["root", "named", "canonical"] {
            for shape in [
                "direct", "alias", "record", "tuple", "list", "option", "result",
            ] {
                for asynchronous in [false, true] {
                    let (declarations, value) = match shape {
                        "direct" => (String::new(), leaf.to_owned()),
                        "alias" => (
                            format!("type inner = {leaf};type payload = inner;"),
                            "payload".into(),
                        ),
                        "record" => (
                            format!(
                                "record payload {{ ticket:u64, value:option<{leaf}>, label:string }}"
                            ),
                            "payload".into(),
                        ),
                        "tuple" => (
                            format!("type payload = tuple<u64,{leaf},string>;"),
                            "payload".into(),
                        ),
                        "list" => (String::new(), format!("list<option<{leaf}>>")),
                        "option" => (String::new(), format!("option<{leaf}>")),
                        "result" => (String::new(), format!("result<{leaf},string>")),
                        _ => unreachable!(),
                    };
                    let callable = if asynchronous { "async func" } else { "func" };
                    let (schema, path) = if context == "root" {
                        (
                            format!(
                                "package test:typed-values@1.0.0;world api {{{declarations}export run:{callable}(value:{value})->{value};}}"
                            ),
                            "run".to_owned(),
                        )
                    } else {
                        let export = if context == "named" {
                            "public:values"
                        } else {
                            "values"
                        };
                        (
                            format!(
                                "package test:typed-values@1.0.0;interface values {{{declarations}run:{callable}(value:{value})->{value};}}world api {{export {export};}}"
                            ),
                            format!(
                                "{}#run",
                                if context == "named" {
                                    "public"
                                } else {
                                    "test:typed-values/values@1.0.0"
                                }
                            ),
                        )
                    };
                    let program = if asynchronous {
                        "(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future]])) (defn run [value] (future value))"
                    } else {
                        "(ns app) (defn run [value] value)"
                    };
                    std::fs::write(&source, program).unwrap();
                    std::fs::write(&wit, &schema).unwrap();
                    let label = format!("{kind}-{context}-{shape}-async-{asynchronous}");
                    let artifact_dir = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
                        .map(std::path::PathBuf::from);
                    if let Some(output) = &artifact_dir {
                        std::fs::create_dir_all(output).unwrap();
                        std::fs::write(output.join(format!("{label}.sus")), program).unwrap();
                        std::fs::write(output.join(format!("{label}.wit")), &schema).unwrap();
                    }
                    let mut resolve = wit_parser::Resolve::default();
                    let package = resolve.push_str("api.wit", &schema).unwrap();
                    let world = resolve.select_world(&[package], Some("api")).unwrap();
                    assert!(
                        resolve.worlds[world]
                            .imports
                            .values()
                            .all(|item| matches!(item, wit_parser::WorldItem::Type { .. })),
                        "unexpected external interface or callable schema import"
                    );
                    let mut actual = vec![];
                    for (key, item) in &resolve.worlds[world].exports {
                        let (function, selected) = match item {
                            wit_parser::WorldItem::Function(function) => {
                                (function, resolve.name_world_key(key))
                            }
                            wit_parser::WorldItem::Interface { id, .. } => {
                                let i = &resolve.interfaces[*id];
                                assert_eq!(i.functions.len(), 1);
                                (
                                    &i.functions["run"],
                                    format!("{}#run", resolve.name_world_key(key)),
                                )
                            }
                            wit_parser::WorldItem::Type { .. } => continue,
                            _ => panic!("unexpected selected export"),
                        };
                        assert_eq!(
                            function.kind,
                            if asynchronous {
                                wit_parser::FunctionKind::AsyncFreestanding
                            } else {
                                wit_parser::FunctionKind::Freestanding
                            }
                        );
                        assert!(contains(&resolve, function.params[0].ty, kind));
                        assert!(contains(&resolve, function.result.unwrap(), kind));
                        actual.push(selected);
                    }
                    assert_eq!(actual, [path.clone()]);
                    println!(
                        "public-typed-value kind={kind} context={context} shape={shape} async={asynchronous} selected-path={path} upstream-payload-graph=true complete-mappings=true no-external-interface-or-callable-imports=true compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
                        suss_compile::compiler_source_sha256(),
                        Sha256::digest(program),
                        Sha256::digest(&schema)
                    );
                    match compile_file_with_options(
                        &source,
                        &wit,
                        Some("api"),
                        &[],
                        &AotOptions {
                            exports: vec![(path, Symbol::namespaced("app", "run"))],
                            ..Default::default()
                        },
                    ) {
                        Ok(bytes) => {
                            wasmparser::Validator::new_with_features(
                                wasmparser::WasmFeatures::all(),
                            )
                            .validate_all(&bytes)
                            .unwrap();
                            if let Some(output) = &artifact_dir {
                                std::fs::write(output.join(format!("{label}.wasm")), &bytes)
                                    .unwrap();
                            }
                            successes += 1;
                            println!(
                                "public-typed-value artifact-validated=true runtime-unassessed=true bytes={} sha256={:x}",
                                bytes.len(),
                                Sha256::digest(&bytes)
                            );
                        }
                        Err(error) => {
                            assert!(
                                error.contains("Portable AOT error-context boundary adapters remain unimplemented")
                                    || error.contains("Unsupported WIT value ErrorContext"),
                                "unqualified failure instead of {kind} adapter refusal: {error}"
                            );
                            println!("public-typed-value actual-adapter-refusal={error}");
                            refusals.push((kind, context, shape, asynchronous));
                        }
                    }
                }
            }
        }
    }
    println!(
        "public-typed-value profiles=42 validated-artifacts={successes} adapter-refusals={} program-runtime-cases=0",
        refusals.len()
    );
    assert!(
        refusals.is_empty(),
        "public error-context adapters unavailable: {refusals:?}"
    );
    // This baseline establishes only AOT support. Runtime semantics require separate fixtures.
}

#[path = "support/error_context_sdk_control.rs"]
mod sdk_control;

#[path = "support/error_context_source_runtime.rs"]
mod source_runtime;

#[path = "support/error_context_source_sdk.rs"]
mod source_sdk;

#[path = "support/error_context_authority.rs"]
mod authority;

#[path = "support/error_context_composites.rs"]
mod composites;

#[path = "support/error_context_sdk_inputs.rs"]
mod sdk_inputs;

#[path = "support/error_context_source_composites.rs"]
mod source_composites;

#[path = "support/error_context_sdk_profile_inputs.rs"]
mod sdk_profile_inputs;

#[path = "support/error_context_type_value.rs"]
mod type_value;

#[path = "support/error_context_pending.rs"]
mod pending;

#[path = "support/error_context_canonical_cancel.rs"]
mod canonical_cancel;

#[path = "support/error_context_native_fault.rs"]
mod native_fault;

#[path = "support/error_context_arguments.rs"]
mod arguments;

#[path = "support/error_context_returned.rs"]
mod returned;

#[path = "support/error_context_result_graph.rs"]
mod result_graph;

#[path = "support/error_context_retained_input_controls.rs"]
mod retained_input_controls;

#[path = "support/error_context_retained_composites.rs"]
mod retained_composites;
