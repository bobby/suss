//! Execute linked AOT code and inspect the actual embedded modules.
use suss_compile::portable::aot::{
    LinkOptions, LinkReport,
    driver::{AotOptions, compile_file_with_options},
    input_source_manifests,
};
use wasmtime::{
    Store,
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
    // Merely switching to extra must not suppress the actual library.
    std::fs::write(
        &source,
        "(ns app (:require [stuff :as s]))
        (defn ^:export run [x] (+ (s/twice x) @s/calls))
        (in-ns 'extra)
        (suss.core/in-ns 'app)",
    )
    .unwrap();
    std::fs::write(
        &library,
        "(ns stuff)
        (def calls (atom 0))
        (defn ^:private add [x y] (+ x y))
        (defn twice [x] (let [f add] (f x x)))
        (defn dead-helper [xs] (map inc (reverse xs)))
        (defn unused [xs] (if (seq xs) (stuff/unused (rest xs)) ((juxt dead-helper) xs)))",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("extra.sus"),
        "(ns extra (:require [stuff :as s]))
        (def observed (swap! s/calls inc))
        (defn ^:private helper [x] (+ x x))
        (defn ^:export run [x] 99)
        (defn retained [x] (helper x))
        (defn ignored [] 100)",
    )
    .unwrap();
    let engine = suss_test_support::engine();
    let mut sizes = vec![];
    let mut runtime_sizes = vec![];
    for (tree_shake, keep) in [(false, false), (true, false), (true, true)] {
        let mut link = LinkOptions {
            tree_shake: tree_shake.then_some(true),
            ..Default::default()
        };
        let mut report = LinkReport::default();
        if keep {
            report.queries.insert("extra/helper".into());
            link.report = Some(report.clone());
            link.keep_namespaces.insert("stuff".into());
            link.keep_vars.insert("extra/retained".into());
        }
        let options = AotOptions {
            prune_core: Some(true),
            link,
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        if keep {
            let traces = report.take();
            let decisions = traces[0]["definitions"].as_array().unwrap();
            assert!(
                decisions.iter().any(|d| d["var"] == "extra/helper"
                    && d["kind"] == "direct"
                    && d["reason"] == "explicit"),
                "{decisions:?}"
            );
        }
        let runtime = wasmparser::Parser::new(0)
            .parse_all(&bytes)
            .find_map(|payload| match payload.unwrap() {
                wasmparser::Payload::ModuleSection {
                    unchecked_range, ..
                } => Some(unchecked_range.end - unchecked_range.start),
                _ => None,
            })
            .unwrap();
        runtime_sizes.push(runtime);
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
        assert_eq!(
            run.call(&mut store, (21,)).unwrap().0,
            if keep { 43 } else { 42 }
        );
        run.post_return(&mut store).unwrap();
        for name in ["stuff/unused", "stuff/dead-helper", "suss.core/juxt"] {
            assert_eq!(cells.contains(name), !tree_shake || keep, "{name}");
        }
        assert_eq!(cells.contains("extra/retained"), keep);
        assert!(!cells.contains("extra/ignored"));
        assert!(!cells.contains("extra/run"));
        sizes.push(bytes.len());
    }
    eprintln!("core only, whole program, explicit retention (bytes): {sizes:?}");
    assert!(runtime_sizes[1] < runtime_sizes[0], "{runtime_sizes:?}");
    assert!(sizes[1] < sizes[0], "{sizes:?}");
}

#[test]
fn ordered_initialization_and_var_metadata_match_in_fresh_instances() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("entry.sus");
    let wit = dir.path().join("init.wit");
    std::fs::write(
        &wit,
        "package test:init; world api { export run: func() -> s64; }",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("events.sus"),
        "(ns events)
        (def calls (atom 0))
        (defn record! [n] (swap! calls (fn [x] (+ (* 10 x) n))))
        (def ignored (record! 1))",
    )
    .unwrap();
    std::fs::write(
        &source,
        "(ns entry (:require [events :as events]))
        (defonce first-event (events/record! 2))
        (defonce first-event (events/record! 9))
        (def ^{:effect (events/record! 3)} unused 0)
        (def ^{:score 4} score 0)
        (defn ^:export run [] (+ (* 10 @events/calls) (:score (meta (var score)))))",
    )
    .unwrap();
    let engine = suss_test_support::engine();
    for enabled in [false, true] {
        let link = LinkOptions {
            tree_shake: Some(enabled),
            report: enabled.then(Default::default),
            ..Default::default()
        };
        let options = AotOptions {
            link,
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        if let Some(report) = options.link.report {
            let records = report.take();
            let contract = &records[0]["component"];
            assert_eq!(contract["bytes"], bytes.len());
            assert!(contract["imports"].as_array().unwrap().is_empty());
            assert_eq!(contract["exports"][0]["name"], "run");
        }
        let component = Component::new(&engine, &bytes).unwrap();
        for _ in 0..2 {
            let mut store = Store::new(&engine, ());
            let instance = Linker::new(&engine)
                .instantiate(&mut store, &component)
                .unwrap();
            let run = instance
                .get_typed_func::<(), (i64,)>(&mut store, "run")
                .unwrap();
            for _ in 0..2 {
                assert_eq!(run.call(&mut store, ()).unwrap().0, 1234);
                run.post_return(&mut store).unwrap();
            }
        }
    }
}
