//! Typed endpoint payload validation precedes user Macro effects.
//! Original Suss regression, MIT OR Apache-2.0.
use sha2::{Digest, Sha256};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
const SOURCE: &str = "(ns app) (defmacro effect [] (throw \"future-payload-authority-effect\")) (effect) (defn run [value] 0)";
fn schema(context: &str, payload: &str, unused: bool) -> (String, String) {
    let declarations = if unused {
        format!("type unused=future<{payload}>;")
    } else {
        String::new()
    };
    let parameter = if unused {
        "u32".into()
    } else {
        format!("future<{payload}>")
    };
    if context == "root" {
        (
            format!(
                "package test:future-authority@1.0.0;interface handles {{resource item;}}world api {{import handles;use handles.{{item}};{declarations}export run:func(value:{parameter})->u32;}}"
            ),
            "run".into(),
        )
    } else {
        let selection = if context == "named" {
            "boundary:values"
        } else {
            "values"
        };
        (
            format!(
                "package test:future-authority@1.0.0;interface values {{resource item;{declarations}run:func(value:{parameter})->u32;}}world api {{export {selection};}}"
            ),
            if context == "named" {
                "boundary#run"
            } else {
                "test:future-authority/values@1.0.0#run"
            }
            .into(),
        )
    }
}
fn attempt(label: &str, schema: &str, path: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut live = wit_parser::LiveTypes::default();
    live.add_world(&resolve, world);
    assert!(live.iter().any(|id| matches!(
        resolve.types[id].kind,
        wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))
    )));
    if let Some(out) = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR") {
        let out = Path::new(&out);
        std::fs::create_dir_all(out).unwrap();
        std::fs::write(out.join(format!("{label}.sus")), SOURCE).unwrap();
        std::fs::write(out.join(format!("{label}.wit")), schema).unwrap();
    }
    println!(
        "future-payload-authority-input profile={label} upstream-resolved-borrow=true complete-mappings=true compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(schema)
    );
    compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![(path.into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .unwrap_err()
}
use std::path::Path;
#[test]
fn retained_borrowed_future_payloads_reject_before_macros_including_unused_declarations() {
    let (mut invalid, mut positive) = (0, 0);
    for context in ["root", "named", "canonical"] {
        let (base, path) = schema(context, "borrow<item>", false);
        let direct = base.replace("future<borrow<item>>", "borrow<item>");
        let error = attempt(
            &format!("future-authority-{context}-ordinary-borrow-positive"),
            &direct,
            &path,
        );
        assert!(
            error.contains("Compiled macro expansion failed during compiled macro invocation: Uncaught language exception")
                && error.contains(&format!("at bytes {}..{}", SOURCE.find("(effect)").unwrap(), SOURCE.find("(effect)").unwrap() + "(effect)".len())),
            "ordinary borrowed parameter must reach the actual Macro witness: {error}"
        );
        println!(
            "future-payload-authority positive-context={context} actual-Macro-exception=true diagnostic={error}"
        );
        positive += 1;
        for (unused, usage) in [(false, "parameter"), (true, "unused")] {
            for (kind, payload) in [
                ("direct", "borrow<item>"),
                ("nested", "list<option<borrow<item>>>"),
                ("nested-future", "future<borrow<item>>"),
            ] {
                let (schema, path) = schema(context, payload, unused);
                let label = format!("future-authority-{context}-{usage}-{kind}");
                let error = attempt(&label, &schema, &path);
                assert!(
                    error.contains("WIT future payloads cannot retain borrowed resource views"),
                    "{label}: {error}"
                );
                assert!(
                    !error.contains("future-payload-authority-effect")
                        && !error.contains("Compiled macro expansion failed"),
                    "Macro ran for invalid retained borrow {label}: {error}"
                );
                println!(
                    "future-payload-authority profile={label} rejected-before-Macro=true diagnostic={error}"
                );
                invalid += 1;
            }
        }
    }
    assert_eq!((invalid, positive), (18, 3));
    println!(
        "future-payload-authority invalid-profiles={invalid} ordinary-borrow-Macro-positive-witnesses={positive} public-future-support-claimed=false runtime-artifacts=0"
    );
}

#[test]
fn typed_operation_authority_precedes_user_macros_with_complete_mappings() {
    for protocol in ["future", "stream"] {
        check_mappings(protocol);
    }
}

fn check_mappings(protocol: &str) {
    let dir = tempfile::tempdir().unwrap();
    let wit = dir.path().join("api.wit");
    let source = dir.path().join("app.sus");
    let api = format!(
        "package test:future-authority@1.0.0;world api {{export run:async func(value:{protocol}<u64>)->u64;}}"
    );
    let ns = format!("suss.wit.{protocol}");
    std::fs::write(&wit, &api).unwrap();
    std::fs::write(&source, SOURCE).unwrap();
    crate::typed_endpoints::save(
        &format!("typed-{protocol}-authority.sus"),
        SOURCE.as_bytes(),
    );
    crate::typed_endpoints::save(&format!("typed-{protocol}-authority.wit"), api.as_bytes());
    for (namespace, name) in [
        (ns.as_str(), "read"),
        (ns.as_str(), "write"),
        ("app", "run"),
    ] {
        let err = compile_file_with_options(
            &source,
            &wit,
            Some("api"),
            &[],
            &AotOptions {
                exports: vec![("run".into(), Symbol::namespaced(namespace, name))],
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        if namespace == "app" {
            assert!(err.contains("Compiled macro expansion failed during compiled macro invocation: Uncaught language exception"),"{err}");
        } else {
            assert!(
                err.contains(&format!(
                    "WIT mappings cannot replace typed {protocol} operations"
                )),
                "{err}"
            );
            assert!(!err.contains("macro invocation"), "{err}");
        }
    }
}
