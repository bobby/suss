//! Public AOT must finish mixed-resource validation before user Macro effects.
//! The throwing Macro witness follows the repository's export_mapping_checks
//! fixture; it is not evidence that any generated resource artifact executes.
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;

fn options() -> AotOptions {
    AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("storage#[constructor]counter", "open"),
            ("storage#[method]counter.read", "read"),
            ("storage#[method]counter.identity", "identity"),
            ("storage#[static]counter.echo", "echo"),
        ]
        .into_iter()
        .map(|(path, name)| (path.into(), Symbol::namespaced("host", name)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        ..Default::default()
    }
}
fn reject(wit: &str, options: &AotOptions, owned_namespace: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let api = dir.path().join("api.wit");
    std::fs::write(&api, wit).unwrap();
    // Assert every negative remains valid WIT, rather than passing on syntax.
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&api).unwrap();
    resolve.select_world(&[package], Some("api")).unwrap();
    std::fs::write(
        &source,
        "(ns app) (defmacro explode [] (throw \"mixed-resource-macro-ran\")) (explode) (defn run [x] x)",
    )
    .unwrap();
    if owned_namespace {
        std::fs::write(
            dir.path().join("owned.sus"),
            "(ns owned) (def open identity)",
        )
        .unwrap();
    }
    compile_file_with_options(
        &source,
        &api,
        Some("api"),
        &[dir.path().to_owned()],
        options,
    )
    .unwrap_err()
}

#[test]
fn mixed_resource_mapping_and_schema_checks_precede_effectful_macros() {
    let baseline = options();
    let witness = reject(super::WIT, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "the supported complete resource profile must reach the Macro witness: {witness}"
    );
    let mut cases = Vec::new();
    let mut value = baseline.clone();
    value.imports.pop();
    cases.push((
        "missing resource member",
        super::WIT.to_owned(),
        value,
        false,
    ));
    let mut value = baseline.clone();
    value.imports[1].0 = value.imports[0].0.clone();
    cases.push((
        "duplicate resource path",
        super::WIT.to_owned(),
        value,
        false,
    ));
    let mut value = baseline.clone();
    value.imports[0].1 = Symbol::namespaced("suss.resource", "close!");
    cases.push((
        "resource API replacement",
        super::WIT.to_owned(),
        value,
        false,
    ));
    let mut value = baseline.clone();
    value.async_imports[0].source = Symbol::namespaced("suss.resource", "unrelated");
    cases.push((
        "resource API namespace",
        super::WIT.to_owned(),
        value,
        false,
    ));
    let mut value = baseline.clone();
    value.imports[0].1 = Symbol::namespaced("owned", "open");
    cases.push(("source-owned provider", super::WIT.to_owned(), value, true));
    for (label, original, replacement) in [
        ("async resource method", "read:func()", "read:async func()"),
        (
            "async nested borrowed transport",
            "wait:async func(value:u64)",
            "wait:async func(value:list<borrow<counter>>)",
        ),
        (
            "async borrowed transport",
            "wait:async func(value:u64)",
            "wait:async func(value:borrow<counter>)",
        ),
    ] {
        let mut wit = super::WIT.replace(original, replacement);
        if label != "async resource method" {
            // Bring the existing nominal resource into the root function scope.
            wit = wit.replace("import wait:", "use storage.{counter}; import wait:");
        }
        cases.push((label, wit.clone(), baseline.clone(), false));
        if label == "async resource method" {
            let mut mapped = baseline.clone();
            let (path, source) = mapped.imports.remove(1);
            mapped.async_imports.push(AsyncImportMapping { wit_name: path, source });
            let witness = reject(&wit, &mapped, false);
            assert!(witness.contains("Compiled macro expansion failed"),
                "correctly selected async receiver must reach the Macro witness: {witness}");
            println!("mixed-resource-supported-Macro-witness={label} runtime-execution=false");
        }
    }
    // Adding a world `use` above also selects another provider path. Those
    // incomplete mappings remain negative controls. Test valid borrowed inputs
    // through a fully mapped function in the existing provider independently.
    for signature in ["borrow<counter>", "list<borrow<counter>>"] {
        let wit = super::WIT.replace("interface storage {", &format!("interface storage {{ read-borrowed:async func(value:{signature})->u64;"));
        let mut mapped = baseline.clone();
        mapped.async_imports.push(AsyncImportMapping {
            wit_name: "storage#read-borrowed".into(),
            source: Symbol::namespaced("host", "read-borrowed"),
        });
        let witness = reject(&wit, &mapped, false);
        assert!(witness.contains("Compiled macro expansion failed"),
            "fully selected {signature} import must reach the Macro witness: {witness}");
        println!("mixed-resource-supported-Macro-witness={signature} runtime-execution=false");
    }

    let local_declaration = super::WIT.replace(
        "export run:",
        "export local:interface { resource item; } export run:",
    );
    let witness = reject(&local_declaration, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported local resource declaration must reach the Macro witness: {witness}"
    );
    println!("mixed-resource-supported-Macro-witness=local-resource-declaration runtime-execution=false");
    cases.push((
        "unmapped local constructor",
        super::WIT.replace(
            "export run:",
            "export local:interface { resource item { constructor(); } } export run:",
        ),
        baseline.clone(),
        false,
    ));
    for (label, wit, options, owned) in &cases {
        let error = reject(wit, options, *owned);
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: user Macro ran before the invalid profile was rejected: {error}"
        );
        assert!(
            error.contains("resource")
                || error.contains("mapping")
                || error.contains("source module"),
            "{label}: expected a qualified resource/mapping diagnostic: {error}"
        );
        println!("mixed-resource-pre-macro={label} diagnostic={error}");
    }
    println!(
        "mixed-resource-pre-macro-negative-cases={} positive-witnesses=5 no-native-artifacts=true",
        cases.len()
    );
}
