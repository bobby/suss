//! Original selected-world error-context authority regression, MIT OR Apache-2.0.
use super::*;
use suss_compile::portable_aot::AsyncImportMapping;
const SOURCE: &str = "(ns app) (defmacro effect [] (throw \"context-authority-effect\")) (effect) (defn run [value] value)";
fn attempt(schema: &str, options: &AotOptions, owned_namespace: bool) -> String {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut functions = 0;
    for item in resolve.worlds[world]
        .imports
        .values()
        .chain(resolve.worlds[world].exports.values())
    {
        let selected = match item {
            wit_parser::WorldItem::Function(function) => vec![function],
            wit_parser::WorldItem::Interface { id, .. } => {
                resolve.interfaces[*id].functions.values().collect()
            }
            wit_parser::WorldItem::Type { .. } => vec![],
        };
        for function in selected {
            assert_eq!(function.result, Some(wit_parser::Type::ErrorContext));
            functions += 1;
        }
    }
    assert_eq!(functions, 2);
    let schema_hash = format!("{:x}", Sha256::digest(schema));
    if let Some(output) = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR") {
        let output = std::path::PathBuf::from(output);
        std::fs::create_dir_all(&output).unwrap();
        let name = format!("error-context-authority-{schema_hash}-owned-{owned_namespace}");
        std::fs::write(output.join(format!("{name}.sus")), SOURCE).unwrap();
        std::fs::write(output.join(format!("{name}.wit")), schema).unwrap();
        if owned_namespace {
            std::fs::write(
                output.join(format!("{name}-owned.sus")),
                "(ns suss.error-context) (def new identity)",
            )
            .unwrap();
        }
    }
    println!(
        "error-context-authority-input Source-sha256={:x} WIT-sha256={schema_hash} owned-API-namespace={owned_namespace} upstream-selected-callables=2",
        Sha256::digest(SOURCE)
    );
    if owned_namespace {
        std::fs::create_dir_all(directory.path().join("suss")).unwrap();
        std::fs::write(
            directory.path().join("suss/error_context.sus"),
            "(ns suss.error-context) (def new identity)",
        )
        .unwrap();
    }
    compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[directory.path().to_owned()],
        options,
    )
    .unwrap_err()
}
#[test]
fn selected_context_declarations_mappings_and_api_authority_precede_user_macros() {
    let (mut positive, mut negative) = (0, 0);
    for asynchronous in [false, true] {
        for canonical in [false, true] {
            let callable = if asynchronous { "async func" } else { "func" };
            let selection = if canonical {
                "operations"
            } else {
                "api:operations"
            };
            let path = if canonical {
                "test:context-authority/operations@1.0.0#make"
            } else {
                "api#make"
            };
            let schema = format!(
                "package test:context-authority@1.0.0; interface operations {{make:{callable}()->error-context;}} world api {{import {selection};export run:{callable}(value:error-context)->error-context;}}"
            );
            let mut baseline = AotOptions {
                exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
                ..Default::default()
            };
            if asynchronous {
                baseline.async_imports.push(AsyncImportMapping {
                    wit_name: path.into(),
                    source: Symbol::namespaced("host", "make"),
                });
            } else {
                baseline
                    .imports
                    .push((path.into(), Symbol::namespaced("host", "make")));
            }
            let witness = attempt(&schema, &baseline, false);
            assert!(
                witness.contains("Compiled macro expansion failed"),
                "supported {asynchronous}/{canonical}: {witness}"
            );
            positive += 1;
            let mut cases = vec![];
            let mut missing = baseline.clone();
            missing.imports.clear();
            missing.async_imports.clear();
            cases.push((
                "missing import",
                schema.clone(),
                missing,
                false,
                if asynchronous {
                    "mapping"
                } else {
                    "imported WIT adapters"
                },
            ));
            let mut duplicate = baseline.clone();
            if asynchronous {
                duplicate
                    .async_imports
                    .push(duplicate.async_imports[0].clone());
            } else {
                duplicate.imports.push(duplicate.imports[0].clone());
            }
            cases.push((
                "duplicate import",
                schema.clone(),
                duplicate,
                false,
                if asynchronous { "mapping" } else { "distinct" },
            ));
            let mut unknown = baseline.clone();
            if asynchronous {
                unknown.async_imports[0].wit_name = "absent".into();
            } else {
                unknown.imports[0].0 = "absent".into();
            }
            cases.push(("unknown import", schema.clone(), unknown, false, "mapping"));
            let mut unknown = baseline.clone();
            unknown.exports[0].0 = "absent".into();
            cases.push(("unknown export", schema.clone(), unknown, false, "mapping"));
            for name in ["new", "debug-message", "close!", "unrelated"] {
                let mut mapped = baseline.clone();
                let replacement = Symbol::namespaced("suss.error-context", name);
                if asynchronous {
                    mapped.async_imports[0].source = replacement;
                } else {
                    mapped.imports[0].1 = replacement;
                }
                cases.push((
                    name,
                    schema.clone(),
                    mapped,
                    false,
                    "error-context lifetime bindings",
                ));
            }
            let mut mapped = baseline.clone();
            mapped.exports[0].1 = Symbol::namespaced("suss.error-context", "unrelated");
            cases.push((
                "protected export namespace",
                schema.clone(),
                mapped,
                false,
                "error-context lifetime bindings",
            ));
            cases.push((
                "source-owned API namespace",
                schema.clone(),
                baseline.clone(),
                true,
                "owned by a source module",
            ));
            let typed = schema.replace("world api {", "world api {type nested = future<error-context>;");
            assert_ne!(typed, schema);
            let witness = attempt(&typed, &baseline, false);
            assert!(witness.contains("Compiled macro expansion failed"), "{witness}");
            positive += 1;
            let stream = schema.replace("world api {", "world api {type nested = stream<error-context>;");
            assert_ne!(stream, schema);
            let witness = attempt(&stream, &baseline, false);
            assert!(witness.contains("Compiled macro expansion failed"), "{witness}");
            positive += 1;
            for (name, schema, options, owned, expected) in cases {
                let error = attempt(&schema, &options, owned);
                assert!(
                    !error.contains("Compiled macro expansion failed"),
                    "premature Macro {asynchronous}/{canonical}/{name}: {error}"
                );
                assert!(
                    error.contains(expected),
                    "{asynchronous}/{canonical}/{name}: {error}"
                );
                println!(
                    "error-context-authority async={asynchronous} canonical={canonical} negative={name} before-Macro=true diagnostic={error}"
                );
                negative += 1;
            }
        }
    }
    assert_eq!((positive, negative), (12, 40));
    println!(
        "error-context-authority positive-Macro-witnesses=12 invalid-cases=40 complete-selected-callables=2 runtime-execution=false compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
}

#[test]
fn missing_sync_interface_export_rejects_before_context_macro_effects() {
    for (selection, path) in [
        ("service:operations", "service#make"),
        ("operations", "test:ctx/operations@1.0.0#make"),
    ] {
        let schema = format!(
            "package test:ctx@1.0.0; interface operations {{make:func()->error-context;}}
             world api {{export {selection};export run:func(value:error-context)->error-context;}}"
        );
        let mut options = AotOptions {
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        };
        let missing = attempt(&schema, &options, false);
        assert!(
            missing.contains(&format!(
                "WIT export {path} needs exactly one explicit Suss var mapping"
            )),
            "{missing}"
        );
        assert!(!missing.contains("macro expansion"), "{missing}");
        options
            .exports
            .push((path.into(), Symbol::namespaced("app", "make")));
        let witness = attempt(&schema, &options, false);
        assert!(
            witness.contains("Compiled macro expansion failed"),
            "{witness}"
        );
    }
}
