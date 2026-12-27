//! Execute linked AOT code and inspect the actual embedded modules.
use suss_compile::portable::aot::{
    driver::{AotOptions, compile_file_with_options},
    input_source_manifests,
};
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};

#[test]
fn linked_dependency_keeps_live_calls_and_discards_dead_closures() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let library = dir.path().join("stuff.sus");
    let wit = dir.path().join("app.wit");
    std::fs::write(
        &wit,
        "package test:link; world api { export run: func(x: s64) -> s64; }",
    )
    .unwrap();
    std::fs::write(
        &source,
        "(ns app (:require [stuff :as s])) (defn ^:export run [x] (s/twice x))",
    )
    .unwrap();
    std::fs::write(
        &library,
        "(ns stuff)
        (defn twice [x] (+ x x))
        (defn dead-helper [xs] (map inc (reverse xs)))
        (defn unused [xs] (dead-helper xs))",
    )
    .unwrap();
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model(true)
        .wasm_component_model_implements(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let mut sizes = vec![];
    for tree_shake in [false, true] {
        let options = AotOptions {
            prune_core: Some(true),
            tree_shake,
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        let manifests = input_source_manifests(&bytes).unwrap();
        assert!(
            manifests
                .iter()
                .any(|m| m.source_path.as_deref() == library.to_str())
        );
        let mut cells = std::collections::BTreeSet::new();
        for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
            if let wasmparser::Payload::ImportSection(imports) = payload.unwrap() {
                for import in imports.into_imports() {
                    let import = import.unwrap();
                    if import.module == "suss.bindings.runtime" {
                        cells.insert(import.name);
                    }
                }
            }
        }
        let component = Component::new(&engine, &bytes).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let run = instance
            .get_typed_func::<(i64,), (i64,)>(&mut store, "run")
            .unwrap();
        assert_eq!(run.call(&mut store, (21,)).unwrap().0, 42);
        run.post_return(&mut store).unwrap();
        for name in ["stuff/unused", "stuff/dead-helper"] {
            assert_eq!(cells.contains(name), !tree_shake, "{name}");
        }
        sizes.push(bytes.len());
    }
    assert!(sizes[1] < sizes[0], "{sizes:?}");
}
