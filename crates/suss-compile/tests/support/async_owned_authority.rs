//! Schema/mapping errors must precede an effectful Macro witness.
//! This is compiler phase evidence, not execution of resource components.
use super::*;
const PROVIDER: &str = "test:owned-authority/storage@1.0.0";
const WIT: &str = r#"package test:owned-authority@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;}
 relay:async func(value:own<counter>,ticket:u32)->own<counter>;
 consume:async func(value:own<counter>,ticket:u32,fail:bool)->result<u64,string>;
}
world api {
 import storage;use storage.{counter};
 export run:async func(value:own<counter>,ticket:u32)->own<counter>;
}"#;
fn options() -> AotOptions {
    AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{PROVIDER}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: ["relay", "consume"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{name}"),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    }
}
fn reject(wit: &str, options: &AotOptions, owned_namespace: bool) -> String {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let api = temp.path().join("api.wit");
    std::fs::write(&api, wit).unwrap();
    std::fs::write(&source,"(ns app) (defmacro explode [] (throw \"owned-schema-macro-ran\")) (explode) (defn run [a b] a)").unwrap();
    if owned_namespace {
        std::fs::write(
            temp.path().join("owned.sus"),
            "(ns owned) (def relay identity)",
        )
        .unwrap();
    }
    compile_file_with_options(
        &source,
        &api,
        Some("api"),
        &[temp.path().to_owned()],
        options,
    )
    .unwrap_err()
}
#[test]
fn owned_async_schema_mapping_and_namespace_checks_precede_user_macro_effects() {
    println!(
        "public-file-aot async-owned-authority compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let baseline = options();
    let witness = reject(WIT, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported owned profile must reach effectful Macro witness: {witness}"
    );
    let mut selected_method = baseline.clone();
    let (path, source) = selected_method.imports.remove(1);
    selected_method.async_imports.push(AsyncImportMapping {
        wit_name: path,
        source,
    });
    let witness = reject(
        &WIT.replace("read:func()", "read:async func()"),
        &selected_method,
        false,
    );
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "correctly selected imported async method must reach the Macro witness: {witness}"
    );
    println!("async-owned-supported-Macro-witness=async-method runtime-execution=false");
    let mut cases: Vec<(&str, String, AotOptions, bool, &str)> = vec![];
    let mut value = baseline.clone();
    value.async_imports.pop();
    cases.push(("missing async mapping", WIT.into(), value, false, "mapping"));
    let mut value = baseline.clone();
    value.async_imports[1].wit_name = value.async_imports[0].wit_name.clone();
    cases.push((
        "duplicate selected path",
        WIT.into(),
        value,
        false,
        "mapping",
    ));
    let mut value = baseline.clone();
    value.async_imports[1].source = value.async_imports[0].source.clone();
    cases.push((
        "duplicate source binding",
        WIT.into(),
        value,
        false,
        "distinct qualified source vars",
    ));
    let mut value = baseline.clone();
    value.async_imports[0].source = Symbol::namespaced("suss.resource", "close!");
    cases.push((
        "trusted resource API replacement",
        WIT.into(),
        value,
        false,
        "resource lifetime bindings",
    ));
    let mut value = baseline.clone();
    value.async_imports[0].source = Symbol::namespaced("suss.resource", "await-borrows");
    cases.push((
        "trusted resource retirement API replacement",
        WIT.into(),
        value,
        false,
        "resource lifetime bindings",
    ));
    let mut value = baseline.clone();
    value.exports[0].1 = Symbol::namespaced("suss.resource", "unrelated");
    cases.push((
        "trusted resource API export namespace",
        WIT.into(),
        value,
        false,
        "resource lifetime bindings",
    ));
    for namespace in ["suss.core", "cljs.core", "clojure.core"] {
        let mut value = baseline.clone();
        value.async_imports[0].source = Symbol::namespaced(namespace, "relay");
        cases.push((namespace, WIT.into(), value, false, "outside core imports"));
    }
    let mut value = baseline.clone();
    value.async_imports[0].source = Symbol::namespaced("owned", "relay");
    cases.push((
        "source-owned namespace",
        WIT.into(),
        value,
        true,
        "owned by a source module",
    ));
    for (label, from, to, expected) in [
        (
            "async resource member",
            "read:func()",
            "read:async func()",
            "Synchronous mapping requires a synchronous freestanding function or selected resource member",
        ),
        (
            "async borrowed parameter",
            "relay:async func(value:own<counter>",
            "relay:async func(value:borrow<counter>",
            "resource",
        ),
        (
            "nested async borrowed parameter",
            "relay:async func(value:own<counter>",
            "relay:async func(value:option<list<borrow<counter>>>",
            "resource",
        ),
        (
            "borrowed result",
            "->own<counter>;",
            "->borrow<counter>;",
            "borrow<T>",
        ),
        (
            "resource-bearing map",
            "relay:async func(value:own<counter>",
            "relay:async func(value:map<string,own<counter>>",
            "map",
        ),
        (
            "typed future endpoint",
            "relay:async func(value:own<counter>",
            "relay:async func(value:future<own<counter>>",
            "boundary adapters",
        ),
        (
            "typed stream endpoint",
            "relay:async func(value:own<counter>",
            "relay:async func(value:stream<own<counter>>",
            "boundary adapters",
        ),
    ] {
        assert!(WIT.contains(from));
        let wit = WIT.replace(from, to);
        if matches!(label, "async borrowed parameter" | "nested async borrowed parameter" | "typed future endpoint" | "typed stream endpoint") {
            let witness = reject(&wit, &baseline, false);
            assert!(
                witness.contains("Compiled macro expansion failed"),
                "{label}: supported import must reach the Macro witness: {witness}"
            );
            println!("async-owned-supported-Macro-witness={label} runtime-execution=false");
        } else {
            cases.push((label, wit, baseline.clone(), false, expected));
        }
    }
    let local = WIT.replace(
        " export run:",
        " export local:interface {resource item;} export run:",
    );
    let witness = reject(&local, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported local resource declaration must reach Macro: {witness}"
    );
    println!("async-owned-supported-Macro-witness=local-exported-resource runtime-execution=false");
    cases.push((
        "unmapped local resource constructor",
        WIT.replace(
            " export run:",
            " export local:interface {resource item {constructor();}} export run:",
        ),
        baseline.clone(),
        false,
        "export mappings must name every selected callable exactly once",
    ));
    for (label, wit, options, owned, expected) in &cases {
        let error = reject(wit, options, *owned);
        println!("async-owned-pre-macro={label} diagnostic={error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: user Macro effects were reached: {error}"
        );
        assert!(
            error.to_lowercase().contains(&expected.to_lowercase()),
            "{label}: expected a qualified {expected:?} diagnostic: {error}"
        );
    }
    println!(
        "async-owned-pre-macro cases={} supported-effect-witnesses=7 resource-component-execution=false",
        cases.len()
    );
}
