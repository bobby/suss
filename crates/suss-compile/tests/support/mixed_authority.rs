//! Selected mixed mappings must reject before any user Macro effects.
use super::*;
const WIT: &str = r#"package test:mixed-authority;
interface operations {
  prepare: func(value:tuple<u64,string>,flag:bool)->string;
  step: async func()->u32;
}
world api { import wire:operations; export run:async func()->u32; }
"#;
const THROWING: &str = r#"(ns app)
(defmacro explode [] (throw "macro-must-not-run")) (explode)
(defn run [] (suss.async/future* 0))"#;
const SYNC: &[(&str, &str)] = &[("wire#prepare", "sync/prepare")];
const ASYNC: &[(&str, &str)] = &[("wire#step", "host/step")];
fn reject(
    wit: &str,
    sync: &[(&str, &str)],
    asynchronous: &[(&str, &str)],
    source: &str,
    owned: bool,
) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("app.sus");
    let api = directory.path().join("api.wit");
    std::fs::write(&path, source).unwrap();
    std::fs::write(&api, wit).unwrap();
    // Grammar failures do not count as mapping/authority evidence.
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&api).unwrap();
    resolve.select_world(&[package], Some("api")).unwrap();
    if owned {
        std::fs::write(
            directory.path().join("owned.sus"),
            "(ns owned) (def prepare identity) (def step identity)",
        )
        .unwrap();
    }
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: sync
            .iter()
            .map(|(path, name)| ((*path).into(), Symbol::parse(name)))
            .collect(),
        async_imports: asynchronous
            .iter()
            .map(|(path, name)| AsyncImportMapping {
                wit_name: (*path).into(),
                source: Symbol::parse(name),
            })
            .collect(),
        ..Default::default()
    };
    compile_file_with_options(
        &path,
        &api,
        Some("api"),
        &[directory.path().to_owned()],
        &options,
    )
    .unwrap_err()
}
pub fn schemas_and_mapping_authority_precede_macros() {
    println!("mixed-authority compiler-source-sha256={}", suss_compile::compiler_source_sha256());
    let error = reject(WIT, SYNC, ASYNC, THROWING, false);
    assert!(
        error.contains("Compiled macro expansion failed"),
        "positive Macro witness: {error}"
    );
    let mut cases = vec![
        (
            "missing sync",
            WIT.to_owned(),
            vec![],
            ASYNC.to_vec(),
            false,
            "every selected callable path exactly once",
        ),
        (
            "unknown sync",
            WIT.to_owned(),
            vec![("wire#missing", "sync/prepare")],
            ASYNC.to_vec(),
            false,
            "selected callable path exactly once",
        ),
        (
            "unknown async",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#missing", "host/step")],
            false,
            "selected callable path exactly once",
        ),
        (
            "duplicate sync path",
            WIT.to_owned(),
            vec![("wire#step", "sync/prepare")],
            ASYNC.to_vec(),
            false,
            "selected callable path exactly once",
        ),
        (
            "duplicate async path",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#prepare", "host/step")],
            false,
            "selected callable path exactly once",
        ),
        (
            "extra mapping",
            WIT.to_owned(),
            vec![
                ("wire#prepare", "sync/prepare"),
                ("wire#prepare", "other/prepare"),
            ],
            ASYNC.to_vec(),
            false,
            "every selected callable path exactly once",
        ),
        (
            "sync mapped async",
            WIT.to_owned(),
            vec![("wire#step", "sync/step")],
            vec![("wire#prepare", "host/prepare")],
            false,
            "requires an asynchronous freestanding function",
        ),
        (
            "async declared sync",
            WIT.replace("prepare: func", "prepare: async func"),
            SYNC.to_vec(),
            ASYNC.to_vec(),
            false,
            "requires a synchronous freestanding function",
        ),
        (
            "sync declared async",
            WIT.replace("step: async func", "step: func"),
            SYNC.to_vec(),
            ASYNC.to_vec(),
            false,
            "requires an asynchronous freestanding function",
        ),
        (
            "duplicate source across lists",
            WIT.to_owned(),
            vec![("wire#prepare", "host/step")],
            ASYNC.to_vec(),
            false,
            "distinct qualified source vars",
        ),
        (
            "unqualified sync",
            WIT.to_owned(),
            vec![("wire#prepare", "prepare")],
            ASYNC.to_vec(),
            false,
            "namespace-qualified",
        ),
        (
            "unqualified async",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#step", "step")],
            false,
            "namespace-qualified",
        ),
        (
            "export source sync",
            WIT.to_owned(),
            vec![("wire#prepare", "app/run")],
            ASYNC.to_vec(),
            false,
            "distinct qualified source vars",
        ),
        (
            "export source async",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#step", "app/run")],
            false,
            "distinct qualified source vars",
        ),
        (
            "source-owned sync",
            WIT.to_owned(),
            vec![("wire#prepare", "owned/prepare")],
            ASYNC.to_vec(),
            true,
            "owned by a source module",
        ),
        (
            "source-owned async",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#step", "owned/step")],
            true,
            "owned by a source module",
        ),
    ];
    for core in [
        "clojure.core/prepare",
        "cljs.core/prepare",
        "suss.core/prepare",
    ] {
        cases.push((
            "core sync",
            WIT.to_owned(),
            vec![("wire#prepare", core)],
            ASYNC.to_vec(),
            false,
            "outside core imports",
        ));
    }
    for core in ["clojure.core/step", "cljs.core/step", "suss.core/step"] {
        cases.push((
            "core async",
            WIT.to_owned(),
            SYNC.to_vec(),
            vec![("wire#step", core)],
            false,
            "outside core imports",
        ));
    }
    for (name, declaration, expected) in [
        (
            "unused stream",
            "type unused = stream<string>;",
            "stream boundary adapters remain unimplemented",
        ),
    ] {
        cases.push((
            name,
            WIT.replace(
                "interface operations {",
                &format!("interface operations {{ {declaration}"),
            ),
            SYNC.to_vec(),
            ASYNC.to_vec(),
            false,
            expected,
        ));
    }
    let typed = WIT.replace("interface operations {", "interface operations { type unused = future<string>;");
    assert_ne!(typed, WIT);
    let witness = reject(&typed, SYNC, ASYNC, THROWING, false);
    assert!(witness.contains("Compiled macro expansion failed"), "{witness}");
    let contexts = WIT.replace("interface operations {", "interface operations { type unused = error-context;");
    let witness = reject(&contexts, SYNC, ASYNC, THROWING, false);
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported mixed error-context declaration must reach Macro: {witness}");
    let type_only_resource = WIT.replace("interface operations {", "interface operations { resource item;");
    let witness = reject(&type_only_resource, SYNC, ASYNC, THROWING, false);
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported type-only resource must reach the Macro witness: {witness}");
    let borrowed = type_only_resource.replace("step: async func()", "step: async func(value:borrow<item>)");
    let witness = reject(&borrowed, SYNC, ASYNC, THROWING, false);
    assert!(witness.contains("Compiled macro expansion failed"),
        "selected borrowed import must reach the Macro witness: {witness}");
    println!("mixed-authority borrowed-import-positive-Macro-witness=true runtime-execution=false");
    for (name, wit, sync, asynchronous, owned, expected) in cases {
        let error = reject(&wit, &sync, &asynchronous, THROWING, owned);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{name}: premature user Macro effects: {error}"
        );
        println!("mixed-authority={name} diagnostic={error}");
    }
}
pub fn runtime_phase_aliases_and_definitions_keep_authority() {
    for (label, call, symbol) in [
        ("sync", "(sync/prepare [0 \"x\"] true)", "sync/prepare"),
        ("async", "(host/step)", "host/step"),
    ] {
        let source =
            format!("(ns app) (defmacro bad [] {call}) (bad) (defn run [] (suss.async/future* 0))");
        let error = reject(WIT, SYNC, ASYNC, &source, false);
        assert!(
            error.contains("Macro") && error.contains(symbol),
            "{label}: {error}"
        );
        println!("mixed-phase={label} diagnostic={error}");
    }
    for (label, namespace, name) in [("sync", "sync", "prepare"), ("async", "host", "step")] {
        let source = format!("(ns {namespace}) (def {name} (fn [] 0)) {THROWING}");
        let error = reject(WIT, SYNC, ASYNC, &source, false);
        assert!(
            error.contains("import cell must not have a source definition"),
            "{label}: {error}"
        );
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: premature Macro: {error}"
        );
        println!("mixed-definition={label} diagnostic={error}");
    }
    for (label, sync, asynchronous, alias) in [
        (
            "sync",
            vec![("wire#prepare", "bridge/prepare")],
            ASYNC.to_vec(),
            "bridge",
        ),
        (
            "async",
            SYNC.to_vec(),
            vec![("wire#step", "bridge/step")],
            "bridge",
        ),
    ] {
        let source =
            format!("(ns app (:require [owned :as {alias}])) (defn run [] (suss.async/future* 0))");
        let error = reject(WIT, &sync, &asynchronous, &source, true);
        assert!(
            error.contains("Ambiguous namespace alias bridge"),
            "{label}: {error}"
        );
        println!("mixed-alias={label} diagnostic={error}");
    }
}
