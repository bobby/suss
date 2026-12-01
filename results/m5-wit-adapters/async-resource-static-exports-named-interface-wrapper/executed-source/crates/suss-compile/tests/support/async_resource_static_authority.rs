//! Original Suss pre-Macro authority/schema controls for imported async statics.
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;

const EFFECT: &str = r#"(ns app)
(defmacro effect [] (throw "static-macro-witness"))
(defn run [value close] (effect))"#;

fn options(canonical: bool) -> AotOptions {
    AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: ["make", "relay", "consume"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!("{}#[static]marker.{name}", super::provider(canonical)),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    }
}
fn reject(schema: &str, options: &AotOptions, source: &str, shadow: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&input, source).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let paths = if shadow {
        std::fs::write(dir.path().join("host.sus"), "(ns host) (def make identity)").unwrap();
        vec![dir.path().to_owned()]
    } else {
        Vec::new()
    };
    compile_file_with_options(&input, &wit, Some("api"), &paths, options).unwrap_err()
}

#[test]
fn selected_static_schemas_mappings_and_authority_validate_before_user_macro_effects() {
    let schema = super::WIT;
    for canonical in [false, true] {
        let wit = if canonical {
            schema.replace("import maker:factory;", "import factory;")
        } else {
            schema.into()
        };
        let error = reject(&wit, &options(canonical), EFFECT, false);
        assert!(
            error.contains("Compiled macro expansion failed"),
            "supported static Macro witness: {error}"
        );
        println!(
            "static-authority positive-Macro-witness canonical={canonical} diagnostic={error}"
        );
    }
    let mut cases: Vec<(&str, String, AotOptions, bool, &str)> = Vec::new();
    let mut o = options(false);
    o.async_imports.pop();
    cases.push((
        "missing selected member",
        schema.into(),
        o,
        false,
        "must name every selected callable",
    ));
    let mut o = options(false);
    o.async_imports[1].wit_name = o.async_imports[0].wit_name.clone();
    cases.push((
        "duplicate selected member",
        schema.into(),
        o,
        false,
        "does not name the selected callable",
    ));
    let mut o = options(false);
    o.async_imports[0].wit_name = "maker#[static]marker.absent".into();
    cases.push((
        "unknown selected member",
        schema.into(),
        o,
        false,
        "does not name the selected callable",
    ));
    let mut o = options(false);
    o.async_imports[0].source = Symbol::new("make");
    cases.push((
        "unqualified source",
        schema.into(),
        o,
        false,
        "namespace-qualified",
    ));
    let mut o = options(false);
    o.async_imports[1].source = o.async_imports[0].source.clone();
    cases.push((
        "duplicate source",
        schema.into(),
        o,
        false,
        "distinct qualified source vars",
    ));
    let mut o = options(false);
    o.async_imports[0].source = Symbol::namespaced("app", "run");
    cases.push((
        "export source collision",
        schema.into(),
        o,
        false,
        "distinct qualified source vars",
    ));
    let mut o = options(false);
    o.async_imports[0].source = Symbol::namespaced("suss.core", "make");
    cases.push((
        "core namespace",
        schema.into(),
        o,
        false,
        "outside core imports",
    ));
    let mut o = options(false);
    o.async_imports[0].source = Symbol::namespaced("suss.resource", "make");
    cases.push((
        "resource API namespace",
        schema.into(),
        o,
        false,
        "resource lifetime bindings",
    ));
    cases.push((
        "source-owned provider namespace",
        schema.into(),
        options(false),
        true,
        "owned by a source module",
    ));
    cases.push((
        "sync static mapped async",
        schema.replace("make: static async func", "make: static func"),
        options(false),
        false,
        "requires an asynchronous freestanding function",
    ));
    cases.push((
        "borrowed static parameter",
        schema.replace(
            "relay: static async func(value:own<marker>",
            "relay: static async func(value:borrow<marker>",
        ),
        options(false),
        false,
        "Asynchronous resource function lifetimes remain unimplemented",
    ));
    cases.push((
        "async receiver method",
        schema.replace("make: static async func", "make: async func"),
        options(false),
        false,
        "Asynchronous resource function lifetimes remain unimplemented",
    ));
    cases.push((
        "unused future declaration",
        schema.replace(
            "interface factory {",
            "interface factory { type unused = future<u64>;",
        ),
        options(false),
        false,
        "Portable AOT future boundary adapters remain unimplemented",
    ));
    cases.push((
        "unused stream declaration",
        schema.replace(
            "interface factory {",
            "interface factory { type unused = stream<u64>;",
        ),
        options(false),
        false,
        "Portable AOT stream boundary adapters remain unimplemented",
    ));
    cases.push((
        "unused error context declaration",
        schema.replace(
            "interface factory {",
            "interface factory { type unused = error-context;",
        ),
        options(false),
        false,
        "Unsupported WIT value ErrorContext",
    ));
    for (name, wit, options, shadow, expected) in &cases {
        let error = reject(wit, options, EFFECT, *shadow);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{name}: premature Macro effects: {error}"
        );
        println!("static-authority invalid={name} diagnostic={error}");
    }
    println!(
        "static-authority invalid-cases={} positive-Macro-witnesses=2 before-user-effects=true compiler-source-sha256={}",
        cases.len(),
        suss_compile::compiler_source_sha256()
    );
}
