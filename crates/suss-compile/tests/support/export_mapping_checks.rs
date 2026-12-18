//! Check complete selected export mappings before an effectful source Macro.
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;

const WIT: &str = r#"package test:export-mapping-checks;
interface provider { step:async func()->u32; seed:func()->u32; }
interface public { run:async func()->u32; second:async func(value:u64)->string; snapshot:func()->u32; }
world api { import wire:provider; export service:public; export alias:public; }"#;
const SOURCE: &str = r#"(ns app)
(defmacro explode [] (throw "macro-must-not-run")) (explode)
(defn run [] (suss.async/future* 0))
(defn second [value] (suss.async/future* "unused"))
(defn snapshot [] 0)"#;
fn options() -> AotOptions {
    let mut exports = Vec::new();
    // Reverse both orders, and deliberately share literal source functions
    // between aliases. Valid aliases must reach the positive Macro witness.
    for interface in ["alias", "service"] {
        for name in ["snapshot", "second", "run"] {
            exports.push((
                format!("{interface}#{name}"),
                Symbol::namespaced("app", name),
            ));
        }
    }
    AotOptions {
        exports,
        imports: vec![("wire#seed".into(), Symbol::namespaced("sync", "seed"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "wire#step".into(),
            source: Symbol::namespaced("host", "step"),
        }],
        ..Default::default()
    }
}
fn reject(wit: &str, options: &AotOptions, owned: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let api = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&api, wit).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&api).unwrap();
    resolve.select_world(&[package], Some("api")).unwrap();
    if owned {
        std::fs::write(
            dir.path().join("owned.sus"),
            "(ns owned) (def step identity)",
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
fn export_mapping_checks_precede_effectful_source_macros() {
    let baseline = options();
    let typed = WIT.replace("interface public {", "interface public { type unused = future<string>;");
    assert_ne!(typed, WIT);
    let witness = reject(&typed, &baseline, false);
    assert!(witness.contains("Compiled macro expansion failed"), "{witness}");
    let witness = reject(WIT, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "valid complete aliases reach Macro: {witness}"
    );
    let mut cases = Vec::new();
    let mut value = baseline.clone();
    value.exports.pop();
    cases.push((
        "missing selected export",
        WIT.to_owned(),
        value,
        false,
        "export mappings must name every selected callable exactly once",
    ));
    let mut value = baseline.clone();
    value
        .exports
        .push(("extra#run".into(), Symbol::namespaced("app", "run")));
    cases.push((
        "extra export",
        WIT.to_owned(),
        value,
        false,
        "export mapping does not name the selected callable path exactly once",
    ));
    let mut value = baseline.clone();
    value.exports.push(value.exports[0].clone());
    cases.push((
        "excess selected export mapping",
        WIT.to_owned(),
        value,
        false,
        "export mappings must name every selected callable exactly once",
    ));
    for (label, path) in [
        ("duplicate export path", "alias#run"),
        ("unknown export path", "service#missing"),
        ("unqualified member path", "snapshot"),
    ] {
        let mut value = baseline.clone();
        value.exports[0].0 = path.into();
        cases.push((
            label,
            WIT.to_owned(),
            value,
            false,
            "export mapping does not name the selected callable path exactly once",
        ));
    }
    for (label, symbol) in [
        ("unqualified source", Symbol::parse("run")),
        ("empty namespace", Symbol::namespaced("", "run")),
        ("empty source name", Symbol::namespaced("app", "")),
    ] {
        let mut value = baseline.clone();
        value.exports[0].1 = symbol;
        cases.push((
            label,
            WIT.to_owned(),
            value,
            false,
            "exports require qualified source vars",
        ));
    }
    for (label, symbol) in [
        (
            "async import used as export",
            Symbol::namespaced("host", "step"),
        ),
        (
            "sync import used as export",
            Symbol::namespaced("sync", "seed"),
        ),
    ] {
        let mut value = baseline.clone();
        value.exports[0].1 = symbol;
        cases.push((
            label,
            WIT.to_owned(),
            value,
            false,
            "distinct qualified source vars",
        ));
    }
    let mut value = baseline.clone();
    value.async_imports[0].source = Symbol::namespaced("owned", "step");
    cases.push((
        "source owned provider",
        WIT.to_owned(),
        value,
        true,
        "owned by a source module",
    ));
    for (label, extra, expected) in [
        (
            "unused exported stream",
            "type unused = stream<u64>;",
            "Portable AOT stream boundary adapters remain unimplemented",
        ),
        (
            "unmapped local constructor",
            "resource unused { constructor(); }",
            "export mappings must name every selected callable exactly once",
        ),
    ] {
        cases.push((
            label,
            WIT.replace(
                "interface public {",
                &format!("interface public {{ {extra}"),
            ),
            baseline.clone(),
            false,
            expected,
        ));
    }
    let witness = reject(
        &WIT.replace("interface public {", "interface public { type unused = error-context;"),
        &baseline,
        false,
    );
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported context through both aliases must reach Macro: {witness}"
    );
    let witness = reject(
        &WIT.replace("interface public {", "interface public { resource unused;"),
        &baseline,
        false,
    );
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported local resources through both aliases reach Macro: {witness}"
    );
    println!("export-mapping-positive=unused-local-resource-aliases runtime-execution=false");
    for (label, wit, options, owned, expected) in &cases {
        let error = reject(wit, options, *owned);
        assert!(
            error.contains(expected),
            "{label}: expected {expected:?}; actual={error}"
        );
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: Macro ran before rejection: {error}"
        );
        println!("export-mapping-check={label} diagnostic={error}");
    }
    // A change from an ordinary export to an async export remains a valid WIT
    // selection; the source implementation is dynamic, and this is not a reason
    // to skip source preparation or weaken a declaration's type.
    let witness = reject(
        &WIT.replace("snapshot:func", "snapshot:async func"),
        &baseline,
        false,
    );
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "all-async aliases reach Macro: {witness}"
    );
    println!(
        "export-mapping-negative-cases={} positive-macro-witnesses=5 no-native-artifacts=true",
        cases.len()
    );
}
