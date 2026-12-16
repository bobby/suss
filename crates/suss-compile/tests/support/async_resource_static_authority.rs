//! Original Suss pre-Macro authority/schema controls for imported async statics.
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;

const EFFECT: &str = r#"(ns app)
(defmacro effect [] (throw "static-macro-witness"))
(defn run [value close] (effect))"#;

fn options(canonical: bool, static_exports: bool) -> AotOptions {
    AotOptions {
        exports: if static_exports {
            ["service", "mirror"].into_iter().flat_map(|instance| ["make", "relay", "consume"].into_iter().map(move |name| (
                format!("{instance}#[static]marker.{name}"), Symbol::namespaced("app", "run"),
            ))).collect()
        } else { vec![("run".into(), Symbol::namespaced("app", "run"))] },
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
    check_authority(false);
}
pub(super) fn check_authority(static_exports: bool) {
    let profile = if static_exports { "static-export-authority" } else { "static-authority" };
    let schema = if static_exports {
        super::WIT.replace(" export run:async func(value:u64,close:bool)->u64;", " export service:factory; export mirror:factory;")
    } else { super::WIT.to_owned() };
    let schema = schema.as_str();
    for canonical in [false, true] {
        let wit = if canonical {
            schema.replace("import maker:factory;", "import factory;")
        } else {
            schema.into()
        };
        let error = reject(&wit, &options(canonical, static_exports), EFFECT, false);
        assert!(
            error.contains("Compiled macro expansion failed"),
            "supported static Macro witness: {error}"
        );
        println!(
            "{profile} positive-Macro-witness canonical={canonical} diagnostic={error}"
        );
    }
    if static_exports {
        for canonical in [false, true] {
            let wit = if canonical { schema.replace("import maker:factory;", "import factory;") } else { schema.into() };
            let borrowed = wit.replace("relay: static async func(value:own<marker>", "relay: static async func(value:borrow<marker>");
            let error = reject(&borrowed, &options(canonical, true), EFFECT, false);
            assert!(error.contains("Compiled macro expansion failed"), "supported borrowed export Macro witness: {error}");
            println!("{profile} supported-Macro-witness=borrowed static export parameter canonical={canonical} runtime-execution=false");
        }
    }
    if !static_exports {
        for canonical in [false, true] {
            let wit = if canonical { schema.replace("import maker:factory;", "import factory;") } else { schema.into() };
            for (label, wit, mapped) in [
                ("borrowed static parameter", wit.replace("relay: static async func(value:own<marker>", "relay: static async func(value:borrow<marker>"), options(canonical, false)),
                ("async receiver method", wit.replace("make: static async func", "make: async func"), {
                    let mut mapped = options(canonical, false);
                    mapped.async_imports[0].wit_name = mapped.async_imports[0].wit_name.replace("[static]", "[method]");
                    mapped
                }),
            ] {
                let witness = reject(&wit, &mapped, EFFECT, false);
                assert!(witness.contains("Compiled macro expansion failed"),
                    "{label} canonical={canonical}: selected import must reach the Macro witness: {witness}");
                println!("{profile} supported-Macro-witness={label} canonical={canonical} runtime-execution=false");
            }
        }
    }
    let mut cases: Vec<(&str, String, AotOptions, bool, &str)> = Vec::new();
    let mut o = options(false, static_exports);
    o.async_imports.pop();
    cases.push((
        "missing selected member",
        schema.into(),
        o,
        false,
        "must name every selected callable",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[1].wit_name = o.async_imports[0].wit_name.clone();
    cases.push((
        "duplicate selected member",
        schema.into(),
        o,
        false,
        "does not name the selected callable",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[0].wit_name = "maker#[static]marker.absent".into();
    cases.push((
        "unknown selected member",
        schema.into(),
        o,
        false,
        "does not name the selected callable",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[0].source = Symbol::new("make");
    cases.push((
        "unqualified source",
        schema.into(),
        o,
        false,
        "namespace-qualified",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[1].source = o.async_imports[0].source.clone();
    cases.push((
        "duplicate source",
        schema.into(),
        o,
        false,
        "distinct qualified source vars",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[0].source = Symbol::namespaced("app", "run");
    cases.push((
        "export source collision",
        schema.into(),
        o,
        false,
        "distinct qualified source vars",
    ));
    let mut o = options(false, static_exports);
    o.async_imports[0].source = Symbol::namespaced("suss.core", "make");
    cases.push((
        "core namespace",
        schema.into(),
        o,
        false,
        "outside core imports",
    ));
    let mut o = options(false, static_exports);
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
        options(false, static_exports),
        true,
        "owned by a source module",
    ));
    cases.push((
        "sync static mapped async",
        schema.replace("make: static async func", "make: static func"),
        options(false, static_exports),
        false,
        "requires an asynchronous freestanding function",
    ));
    cases.push((
        "async receiver method with former static mapping",
        schema.replace("make: static async func", "make: async func"),
        options(false, static_exports), false,
        "does not name the selected callable path",
    ));
    cases.push((
        "unused future declaration",
        schema.replace(
            "interface factory {",
            "interface factory { type unused = future<u64>;",
        ),
        options(false, static_exports),
        false,
        "Portable AOT future boundary adapters remain unimplemented",
    ));
    cases.push((
        "unused stream declaration",
        schema.replace(
            "interface factory {",
            "interface factory { type unused = stream<u64>;",
        ),
        options(false, static_exports),
        false,
        "Portable AOT stream boundary adapters remain unimplemented",
    ));
    let contexts = schema.replace("interface factory {", "interface factory { type unused = error-context;");
    let witness = reject(&contexts, &options(false, static_exports), EFFECT, false);
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported static context declaration must reach Macro: {witness}");
    if static_exports {
        let mut o = options(false, true); o.exports.pop();
        cases.push(("missing export static", schema.into(), o, false, "must name every selected callable"));
        let mut o = options(false, true); o.exports[1].0 = o.exports[0].0.clone();
        cases.push(("duplicate export static", schema.into(), o, false, "does not name the selected callable"));
        let mut o = options(false, true); o.exports[0].0 = "service#[static]marker.absent".into();
        cases.push(("unknown export static", schema.into(), o, false, "does not name the selected callable"));
        let mut o = options(false, true); o.exports[0].1 = Symbol::new("run");
        cases.push(("unqualified export source", schema.into(), o, false, "require qualified source vars"));
        let mut o = options(false, true); o.exports[0].1 = Symbol::namespaced("suss.resource", "close!");
        cases.push(("export resource lifetime collision", schema.into(), o, false, "cannot replace resource lifetime bindings"));
    }
    for (name, wit, options, shadow, expected) in &cases {
        let error = reject(wit, options, EFFECT, *shadow);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{name}: premature Macro effects: {error}"
        );
        println!("{profile} invalid={name} diagnostic={error}");
    }
    println!(
        "{profile} invalid-cases={} positive-Macro-witnesses={} before-user-effects=true compiler-source-sha256={}",
        cases.len(),
        if static_exports { 5 } else { 7 },
        suss_compile::compiler_source_sha256()
    );
}
