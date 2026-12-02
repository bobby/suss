//! Compile-phase guards for the standalone owned-export route, with zero async imports.
use super::*;
pub(super) fn options() -> AotOptions {
    AotOptions {
        imports: [
            (LEFT, "read", "left", "read"),
            (LEFT, "read-other", "left", "read-other"),
            (LEFT, "take", "left", "take"),
            (RIGHT, "read", "right", "read"),
        ]
        .into_iter()
        .map(|(p, f, n, v)| (format!("{p}#{f}"), Symbol::namespaced(n, v)))
        .collect(),
        exports: [
            ("entry#run".into(), Symbol::namespaced("app", "run")),
            ("entry#stale".into(), Symbol::namespaced("app", "stale")),
        ]
        .into(),
        ..Default::default()
    }
}
fn reject(wit: &str, options: &AotOptions, owned_namespace: bool) -> String {
    reject_program(
        wit,
        options,
        owned_namespace,
        "(ns app) (defmacro witness [] (throw :standalone-authority-macro-witness)) (witness)",
    )
}
fn reject_program(wit: &str, options: &AotOptions, owned_namespace: bool, program: &str) -> String {
    assert!(options.async_imports.is_empty());
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let api = temp.path().join("api.wit");
    std::fs::write(&api, wit).unwrap();
    std::fs::write(&source, program).unwrap();
    if owned_namespace {
        std::fs::write(
            temp.path().join("left.sus"),
            "(ns left) (def read identity)",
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
fn standalone_schema_and_mapping_guards_precede_user_macro_effects() {
    println!(
        "public-file-aot standalone-authority compiler-source-sha256={} async-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let baseline = options();
    let witness = reject(WIT, &baseline, false);
    assert!(
        witness.contains("Compiled macro expansion failed"),
        "supported schema must reach the effectful macro witness: {witness}"
    );
    // Incoming async borrows now have an invocation scope. Preserve both
    // former refusal signatures as positive, fully mapped phase witnesses.
    for (label, argument) in [
        ("async borrowed argument", "borrow<lc>"),
        ("async nested borrowed argument", "option<list<borrow<lc>>>"),
    ] {
        assert!(WIT.contains("run:async func(value:parcel)"));
        let wit = WIT.replacen("run:async func(value:parcel)", &format!("run:async func(value:{argument})"), 1);
        let witness = reject(&wit, &baseline, false);
        assert!(witness.contains("Compiled macro expansion failed"), "supported {label}: {witness}");
        println!("standalone-supported-Macro-witness={label} zero-async-imports=true runtime-execution=false");
    }
    let local = WIT.replacen("interface service {", "interface service {resource local;", 1);
    let witness = reject(&local, &baseline, false);
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported local resource declaration must reach Macro: {witness}");
    println!("standalone-supported-Macro-witness=local-resource-declaration zero-async-imports=true runtime-execution=false");
    let mut cases: Vec<(&str, String, AotOptions, bool, &str)> = vec![];
    let mut value = baseline.clone();
    value.imports.pop();
    cases.push((
        "missing synchronous mapping",
        WIT.into(),
        value,
        false,
        "mapping",
    ));
    let mut value = baseline.clone();
    value.imports[1].0 = value.imports[0].0.clone();
    cases.push((
        "duplicate synchronous path",
        WIT.into(),
        value,
        false,
        "mapping",
    ));
    let mut value = baseline.clone();
    value.imports[1].1 = value.imports[0].1.clone();
    cases.push((
        "duplicate source binding",
        WIT.into(),
        value,
        false,
        "distinct",
    ));
    let mut value = baseline.clone();
    value.imports[0].1 = Symbol::namespaced("suss.resource", "close!");
    cases.push((
        "trusted lifetime import namespace",
        WIT.into(),
        value,
        false,
        "resource lifetime bindings",
    ));
    let mut value = baseline.clone();
    value.exports[0].1 = Symbol::namespaced("suss.resource", "unrelated");
    cases.push((
        "trusted lifetime export namespace",
        WIT.into(),
        value,
        false,
        "resource lifetime bindings",
    ));
    for ns in ["suss.core", "cljs.core", "clojure.core"] {
        let mut value = baseline.clone();
        value.imports[0].1 = Symbol::namespaced(ns, "read");
        cases.push((ns, WIT.into(), value, false, "core"));
    }
    cases.push((
        "source-owned provider namespace",
        WIT.into(),
        baseline.clone(),
        true,
        "owned by a source module",
    ));
    for (label, from, to, expected) in [
        ("borrowed result", "->parcel;", "->borrow<lc>;", "borrow<T>"),
        (
            "owned map",
            "run:async func(value:parcel)",
            "run:async func(value:map<string,own<lc>>)",
            "map",
        ),
        (
            "typed future",
            "run:async func(value:parcel)",
            "run:async func(value:future<own<lc>>)",
            "boundary adapters",
        ),
        (
            "typed stream",
            "run:async func(value:parcel)",
            "run:async func(value:stream<own<lc>>)",
            "boundary adapters",
        ),
        // Imported async borrowed methods are supported when completely mapped.
        // This fixture keeps zero async mappings and must reject the missing path
        // before the effectful Macro witness, rather than reject the method kind.
        (
            "unmapped async borrowed method",
            "resource counter;",
            "resource counter {read:async func()->u64;}",
            "Async import mappings",
        ),
        (
            "unmapped local resource constructor",
            "interface service {",
            "interface service {resource local {constructor();}",
            "mapping",
        ),
    ] {
        assert!(WIT.contains(from));
        cases.push((
            label,
            WIT.replacen(from, to, 1),
            baseline.clone(),
            false,
            expected,
        ));
    }
    for (label, wit, options, owned, expected) in &cases {
        let error = reject(wit, options, *owned);
        println!("standalone-pre-macro case={label} diagnostic={error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: user macro effects reached: {error}"
        );
        assert!(
            error.to_lowercase().contains(&expected.to_lowercase()),
            "{label}: expected qualified {expected:?} diagnostic: {error}"
        );
    }
    for expression in [
        "(suss.resource/close! nil)",
        "(suss.resource/call-with-scope (fn [] nil))",
    ] {
        let program = format!(
            "(ns app) (defmacro effect [] {expression}) (defn run [packet] (effect)) (defn stale [] false)"
        );
        let error = reject_program(WIT, &baseline, false, &program);
        println!("standalone-runtime-only-macro expression={expression} diagnostic={error}");
        assert!(
            error.contains("Unresolved Macro name suss.resource/"),
            "Runtime lifetime API unexpectedly resolved during macro expansion: {error}"
        );
    }
    println!(
        "standalone-pre-macro rejected={} positive-effect-witnesses=4 resource-component-execution=false zero-async-imports=true",
        cases.len()
    );
}
