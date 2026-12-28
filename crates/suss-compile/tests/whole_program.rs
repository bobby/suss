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
                .any(|m| m.source_path.as_deref() == library.canonicalize().unwrap().to_str())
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

#[test]
fn native_method_tables_follow_escaping_dispatchers_and_preserve_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("dispatch.sus");
    let wit = dir.path().join("dispatch.wit");
    std::fs::write(
        &wit,
        "package test:dispatch; world api { export run: func() -> s64; }",
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns dispatch)
        (defn dead-native-body [x] (juxt identity identity))
        (defprotocol Unused (discarded [x]))
        (extend-type number Unused (discarded [x] (dead-native-body x)))
        (defprotocol Missing (missing-value [x]))
        (defprotocol Measure (measure [x]))
        (extend-type default Measure (measure [x] 2))
        (extend-type number Measure (measure [x] 100))
        (def before (measure 1))
        (extend-type number Measure (measure [x] 3))
        (defrecord Box [n] Measure (measure [x] n))
        (def callbacks (atom {}))
        (def callback-registration (swap! callbacks assoc :via-registration (fn [] 11)))
        (defmulti select-method identity)
        (defmethod select-method :default [x] 7)
        (defmethod select-method :named [x] 8)
        (defn ^:export run []
          (let [f measure
                local (reify Measure (measure [x] 5))]
            (+ before (f 1) (f "fallback") (f (->Box 4)) (f local)
               (select-method :other) (select-method :named)
               ((:via-registration @callbacks))
               (try (missing-value 1) 0 (catch :default e 13)))))"#,
    )
    .unwrap();
    let engine = suss_test_support::engine();
    let mut sizes = Vec::new();
    for enabled in [false, true] {
        let report = LinkReport::default();
        let options = AotOptions {
            link: LinkOptions {
                tree_shake: Some(enabled),
                report: enabled.then(|| report.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        let component = Component::new(&engine, &bytes).unwrap();
        let mut store = Store::new(&engine, ());
        let start = std::time::Instant::now();
        let instance = Linker::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        eprintln!(
            "linked={enabled}, bytes={}, instantiation={:?}",
            bytes.len(),
            start.elapsed()
        );
        let run = instance
            .get_typed_func::<(), (i64,)>(&mut store, "run")
            .unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap().0, 153);
        run.post_return(&mut store).unwrap();
        if enabled {
            let traces = report.take();
            let registrations = &traces[0]["source_registrations"];
            eprintln!("{registrations}");
            assert_eq!(registrations["native-method"]["removed"], 1);
            assert_eq!(registrations["native-method"]["retained"], 3);
        }
        let name = b"dispatch/dead-native-body";
        assert_eq!(bytes.windows(name.len()).any(|s| s == name), !enabled);
        sizes.push(bytes.len());
    }
    assert!(sizes[1] < sizes[0]);
}

#[test]
fn namespace_scope_and_reader_survive_a_removed_referred_function() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("app.wit");
    std::fs::write(
        &wit,
        "package test:scope; world api { export run: func() -> string; }",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("stuff.sus"),
        "(ns stuff) (defn unused [xs] (map inc (reverse xs)))",
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [stuff :as s :refer [unused]]))
        (declare later)
        (defn initialize [] (def later 42))
        (initialize)
        (def seen
          [(ns-name *ns*)
           (ns-name (find-ns 'stuff))
           (ns-name (get (ns-aliases *ns*) 's))
           (get (ns-refers *ns*) 'unused)
           (suss.core/reader-resolve-symbol 's/unused)
           (suss.core/reader-resolve-symbol 'unused)
           (read-string "::s/answer")])
        (defn ^:export run [] (pr-str [seen later (ns-name *ns*)]))"#,
    )
    .unwrap();
    let engine = suss_test_support::engine();
    for enabled in [false, true] {
        let options = AotOptions {
            link: LinkOptions {
                tree_shake: Some(enabled),
                ..Default::default()
            },
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        let component = Component::new(&engine, &bytes).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let run = instance
            .get_typed_func::<(), (String,)>(&mut store, "run")
            .unwrap();
        let value = run.call(&mut store, ()).unwrap().0;
        run.post_return(&mut store).unwrap();
        assert_eq!(
            value,
            "[[app stuff stuff stuff/unused stuff/unused stuff/unused :stuff/answer] 42 suss.core]"
        );
        for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
            if let wasmparser::Payload::ImportSection(imports) = payload.unwrap() {
                for import in imports.into_imports() {
                    let import = import.unwrap();
                    if enabled && import.module == "suss.bindings.runtime" {
                        assert_ne!(import.name, "stuff/unused");
                    }
                }
            }
        }
    }
}

#[test]
fn initialization_cost_excludes_an_unused_library_body() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("tiny.sus");
    let library = dir.path().join("stuff.sus");
    let wit = dir.path().join("tiny.wit");
    std::fs::write(
        &wit,
        "package demo:tiny; world api { export ping: func(); }",
    )
    .unwrap();
    let engine = suss_test_support::resource_engine();
    let mut measurements = vec![];
    for (case, dependency) in [
        ("noop", None),
        ("empty", Some("(ns stuff)")),
        (
            "unused",
            Some("(ns stuff) (defn unused [xs] (map inc (reverse xs)))"),
        ),
    ] {
        let require = if let Some(text) = dependency {
            std::fs::write(&library, text).unwrap();
            " (:require [stuff :as s])"
        } else {
            ""
        };
        std::fs::write(
            &source,
            format!("(ns tiny{require})\n(defn ^:export ping [] nil)\n"),
        )
        .unwrap();
        let report = LinkReport::default();
        let options = AotOptions {
            link: LinkOptions {
                tree_shake: Some(true),
                report: Some(report.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let bytes =
            compile_file_with_options(&source, &wit, Some("api"), &[dir.path().into()], &options)
                .unwrap();
        let traces = report.take();
        let bootstrap = traces[0]["component"]["module_bytes"][2].as_u64().unwrap();
        let component = Component::new(engine, &bytes).unwrap();
        let mut store = Store::new(engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance = Linker::new(engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let fuel = 100_000_000 - store.get_fuel().unwrap();
        let ping = instance
            .get_typed_func::<(), ()>(&mut store, "ping")
            .unwrap();
        ping.call(&mut store, ()).unwrap();
        ping.post_return(&mut store).unwrap();
        eprintln!("{case}: bootstrap={bootstrap}, initialization fuel={fuel}");
        assert!(fuel > 0);
        measurements.push((bootstrap, fuel));
    }
    assert_eq!(measurements[1], measurements[2]);
}
