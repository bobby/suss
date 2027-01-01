//! Actual project commands and typed components through compiled source phases.
use std::{path::Path, process::Command, sync::OnceLock};
use wasmtime::component::{Component, Linker};
use wasmtime::{AsContextMut, Config, Engine, Store};

fn engine() -> Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .wasm_component_model(true)
                .wasm_component_model_implements(true)
                .consume_fuel(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&config).unwrap()
        })
        .clone()
}
fn command(root: &Path, flags: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["compile", "--config", "project/deps.sus"])
        .args(flags)
        .output()
        .unwrap()
}
fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("project/src/app")).unwrap();
    root
}
fn write(root: &Path, path: &str, source: &str) {
    std::fs::write(root.join("project").join(path), source).unwrap();
}
fn success(output: &std::process::Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn configured_entry_world_and_mappings_execute_compiled_phases_without_partial_output() {
    let root = fixture();
    write(
        root.path(),
        "src/dep.cljc",
        "(ns dep) (def counter 0) (def counter (+ counter 1))",
    );
    write(
        root.path(),
        "src/tools.cljc",
        "(ns tools (:require [dep :as d])) (defmacro twice [x] `(+ ~x ~x ~(- d/counter 1)))",
    );
    write(
        root.path(),
        "src/app/core.cljc",
        "#?(:default (ns app.core (:require [dep :as d]) (:require-macros [tools :refer [twice]])) :suss (ns wrong)) (def seen 0) (def ^{:export 7} calculate (fn [x] (do (def seen (+ seen 1)) (twice (+ x 2))))) (def ^:export effects (fn [] (+ seen (* 100 (- d/counter 1))))) (def seen (+ seen 1))",
    );
    write(
        root.path(),
        "api.wit",
        "package test:project@1.2.3; interface operations { calculate: func(x: u32) -> u32; } world unused {} world chosen { export api: operations; export effects: func() -> f64; }",
    );
    write(
        root.path(),
        "deps.sus",
        "{:src-paths [\"src\" \"./src\"] :worlds {:a-good {:namespace app.core :wit \"api.wit\" :wit-world \"chosen\" :exports {\"api#calculate\" app.core/calculate} :output \"app.wasm\"} :z-bad {:namespace absent.core :wit \"absent.wit\" :output \"bad.wasm\"}}}",
    );
    success(&command(root.path(), &["--world", ":a-good"]));
    let engine = engine();
    let component = Component::from_file(&engine, root.path().join("project/app.wasm")).unwrap();
    let api = component.get_export_index(None, "api").unwrap();
    let calculate = component.get_export_index(Some(&api), "calculate").unwrap();
    for _ in 0..2 {
        let mut store = Store::new(&engine, ());
        store.set_fuel(40_000_000).unwrap();
        let instance = Linker::<()>::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let calculate = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, &calculate)
            .unwrap();
        let effects = instance
            .get_typed_func::<(), (f64,)>(&mut store, "effects")
            .unwrap();
        assert_eq!(effects.call(&mut store, ()).unwrap().0, 1.0);
        assert_eq!(calculate.call(&mut store, (19,)).unwrap().0, 42);
        store.gc(None).unwrap();
        assert_eq!(calculate.call(&mut store, (1,)).unwrap().0, 6);
        assert_eq!(effects.call(&mut store, ()).unwrap().0, 3.0);
    }
    write(root.path(), "app.wasm", "prior good");
    write(root.path(), "bad.wasm", "prior bad");
    let output = command(root.path(), &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("absent.core"));
    assert_eq!(
        std::fs::read(root.path().join("project/app.wasm")).unwrap(),
        b"prior good"
    );
    assert_eq!(
        std::fs::read(root.path().join("project/bad.wasm")).unwrap(),
        b"prior bad"
    );
}

#[test]
fn retained_world_groups_prepare_shared_roots_once_and_preserve_all_source_effects() {
    let root = fixture();
    #[cfg(unix)]
    std::os::unix::fs::symlink(".", root.path().join("project/src/again")).unwrap();
    write(
        root.path(),
        "src/a.cljc",
        "(ns a (gen-world :bundle) (:require [b :as b])) (def ^:export calculate (fn [x] (+ x b/counter))) (def ^:export effects (fn [] b/counter))",
    );
    write(
        root.path(),
        "src/b.cljc",
        "#?(:default (ns b (gen-world :bundle))) (def counter 0) (def counter (+ counter 1)) (def bump (fn [] (def counter (+ counter 10))))",
    );
    write(
        root.path(),
        "src/c.sus",
        "(ns c (gen-world :bundle) (:require [b :as b])) (b/bump)",
    );
    write(
        root.path(),
        "api.wit",
        "package test:group; world api { export calculate: func(x: u32) -> u32; export effects: func() -> f64; }",
    );
    write(
        root.path(),
        "deps.sus",
        "{:src-paths [\"src\" \"./src\"] :worlds {:bundle {:wit \"api.wit\" :output \"app.wasm\"}}}",
    );
    success(&command(root.path(), &[]));
    let engine = engine();
    let component = Component::from_file(&engine, root.path().join("project/app.wasm")).unwrap();
    for _ in 0..2 {
        let mut store = Store::new(&engine, ());
        store.set_fuel(40_000_000).unwrap();
        let instance = Linker::<()>::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let calculate = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "calculate")
            .unwrap();
        let effects = instance
            .get_typed_func::<(), (f64,)>(&mut store, "effects")
            .unwrap();
        assert_eq!(effects.call(&mut store, ()).unwrap().0, 11.0);
        assert_eq!(calculate.call(&mut store, (31,)).unwrap().0, 42);
        store.gc(None).unwrap();
        assert_eq!(calculate.call(&mut store, (1,)).unwrap().0, 12);
        assert_eq!(effects.call(&mut store, ()).unwrap().0, 11.0);
    }
}

#[test]
fn project_selection_and_headers_reject_before_macro_effects_and_preserve_output() {
    let root = fixture();
    write(root.path(), "api.wit", "package test:errors; world api {}");
    let ordinary = "{:src-paths [\"src\"] :worlds {:bundle {:namespace app.core :wit \"api.wit\" :output \"app.wasm\"}}}";
    for (source, config, expected) in [
        (
            "(ns app.core (gen-world :other)) (defmacro bomb [] (throw 17)) (bomb)",
            ordinary,
            "targets :other",
        ),
        (
            "(ns app.core (gen-world :bundle :extra)) (defmacro bomb [] (throw 17)) (bomb)",
            ordinary,
            "exactly one world keyword",
        ),
        (
            "(ns app.core (gen-world :bundle) (gen-world :bundle)) (defmacro bomb [] (throw 17)) (bomb)",
            ordinary,
            "Duplicate namespace clause",
        ),
        (
            "(ns wrong) (defmacro bomb [] (throw 17)) (bomb)",
            ordinary,
            "does not match requested",
        ),
        (
            "(defmacro bomb [] (throw 17)) (bomb)",
            ordinary,
            "leading ns",
        ),
        (
            "(ns app.core)",
            "{:src-paths [\"src\"] :deps {:lib \"1\"} :worlds {:bundle {:namespace app.core :wit \"api.wit\" :output \"app.wasm\"}}}",
            ":deps cannot be ignored",
        ),
        (
            "(ns app.core)",
            "{:src-paths [\"src\"] :worlds {:bundle {:namespace app.core :wit \"api.wit\" :exports {\"f\" unqualified} :output \"app.wasm\"}}}",
            "qualified source symbols",
        ),
    ] {
        write(root.path(), "src/app/core.sus", source);
        write(root.path(), "deps.sus", config);
        write(root.path(), "app.wasm", "prior artifact");
        let output = command(root.path(), &[]);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("project/app.wasm")).unwrap(),
            b"prior artifact"
        );
    }
    write(root.path(), "deps.sus", ordinary);
    write(root.path(), "src/app/core.sus", "(ns app.core)");
    write(root.path(), "src/app/core.cljs", "(ns app.core)");
    let output = command(root.path(), &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Ambiguous"));
    let output = command(root.path(), &["--world", ":missing"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("World ':missing' not found"));
    for flags in [
        ["--src", "other"],
        ["--wit", "absent.wit"],
        ["--output", "ignored.wasm"],
    ] {
        let output = command(root.path(), &flags);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("Project mode takes WIT, source paths and outputs from configuration")
        );
    }
    assert_eq!(
        std::fs::read(root.path().join("project/app.wasm")).unwrap(),
        b"prior artifact"
    );
}

#[test]
fn project_compilation_defers_original_runtime_exception_to_each_fresh_store() {
    let root = fixture();
    write(
        root.path(),
        "src/app/core.sus",
        "(ns app.core (gen-world :bundle)) (throw 17) (throw 99)",
    );
    write(
        root.path(),
        "api.wit",
        "package test:deferred; world api {}",
    );
    write(
        root.path(),
        "deps.sus",
        "{:worlds {:bundle {:wit \"api.wit\" :output \"app.wasm\"}}}",
    );
    for flags in [&[][..], &["--no-tree-shake"], &["--tree-shake"]] {
        success(&command(root.path(), flags));
        check_first_exception(root.path());
    }
}

fn check_first_exception(root: &Path) {
    let engine = engine();
    let component = Component::from_file(&engine, root.join("project/app.wasm")).unwrap();
    for _ in 0..2 {
        let mut store = Store::new(&engine, ());
        store.set_fuel(40_000_000).unwrap();
        assert!(
            Linker::<()>::new(&engine)
                .instantiate(&mut store, &component)
                .is_err()
        );
        let exception = store.as_context_mut().take_pending_exception().unwrap();
        let fields = exception.fields(&mut store).unwrap().collect::<Vec<_>>();
        assert_eq!(fields.len(), 1);
        assert_eq!(
            suss_compile::portable_session::runtime_number(&mut store, &fields[0]).unwrap(),
            Some(suss_compile::portable_session::RuntimeNumber::Long(17))
        );
    }
}

#[test]
fn explicitly_selected_core_source_is_not_skipped_as_bootstrap_initialization() {
    let root = fixture();
    std::fs::create_dir_all(root.path().join("project/src/suss")).unwrap();
    write(
        root.path(),
        "src/suss/core.sus",
        "(ns suss.core) (def ^:export calculate (fn [x] (+ x 23)))",
    );
    write(
        root.path(),
        "api.wit",
        "package test:core-entry; world api { export calculate: func(x: u32) -> u32; }",
    );
    write(
        root.path(),
        "deps.sus",
        "{:worlds {:bundle {:namespace suss.core :wit \"api.wit\" :output \"app.wasm\"}}}",
    );
    success(&command(root.path(), &[]));
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path().join("project"))
        .args([
            "compile",
            "--namespace",
            "suss.core",
            "-w",
            "api.wit",
            "-o",
            "namespace.wasm",
        ])
        .output()
        .unwrap();
    success(&output);
    let engine = engine();
    for path in ["app.wasm", "namespace.wasm"] {
        let component =
            Component::from_file(&engine, root.path().join("project").join(path)).unwrap();
        for _ in 0..2 {
            let mut store = Store::new(&engine, ());
            store.set_fuel(40_000_000).unwrap();
            let instance = Linker::<()>::new(&engine)
                .instantiate(&mut store, &component)
                .unwrap();
            let calculate = instance
                .get_typed_func::<(u32,), (u32,)>(&mut store, "calculate")
                .unwrap();
            assert_eq!(calculate.call(&mut store, (19,)).unwrap().0, 42);
            store.gc(None).unwrap();
            assert_eq!(calculate.call(&mut store, (1,)).unwrap().0, 24);
        }
    }
}

#[test]
fn selected_project_worlds_reject_output_aliases_before_replacing_artifacts() {
    let root = fixture();
    write(
        root.path(),
        "src/app/core.sus",
        "(ns app.core) (def ^:export answer (fn [] 42))",
    );
    write(
        root.path(),
        "api.wit",
        "package test:output-alias; world api { export answer: func() -> u32; }",
    );
    std::fs::create_dir(root.path().join("project/dist")).unwrap();
    write(root.path(), "dist/core-0.wasm", "old module");
    write(root.path(), "deps.sus", r#"{:worlds {
        :a {:namespace app.core :wit "api.wit" :target :browser :output "dist"}
        :z {:namespace app.core :wit "api.wit" :output "./dist/core-0.wasm"}}}"#);
    let failed = command(root.path(), &[]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("share output"));
    assert_eq!(std::fs::read(root.path().join("project/dist/core-0.wasm")).unwrap(), b"old module");
    write(root.path(), "app.wasm", "prior artifact");
    #[cfg(unix)]
    std::os::unix::fs::symlink("app.wasm", root.path().join("project/alias.wasm")).unwrap();
    let mut aliases = vec!["app.wasm", "./app.wasm", "new/../app.wasm"];
    #[cfg(unix)]
    aliases.push("alias.wasm");
    for alias in aliases {
        write(
            root.path(),
            "deps.sus",
            &format!(
                "{{:worlds {{:first {{:namespace app.core :wit \"api.wit\" :output \"app.wasm\"}} :second {{:namespace app.core :wit \"api.wit\" :output \"{alias}\"}}}}}}"
            ),
        );
        let output = command(root.path(), &[]);
        assert!(
            !output.status.success(),
            "Both worlds silently overwrote one artifact"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("share output"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("project/app.wasm")).unwrap(),
            b"prior artifact"
        );
        // Unselected worlds do not impose output constraints on a valid selection.
        success(&command(root.path(), &["--world", ":first"]));
        let engine = engine();
        let component =
            Component::from_file(&engine, root.path().join("project/app.wasm")).unwrap();
        for _ in 0..2 {
            let mut store = Store::new(&engine, ());
            store.set_fuel(40_000_000).unwrap();
            let instance = Linker::<()>::new(&engine)
                .instantiate(&mut store, &component)
                .unwrap();
            let answer = instance
                .get_typed_func::<(), (u32,)>(&mut store, "answer")
                .unwrap();
            assert_eq!(answer.call(&mut store, ()).unwrap().0, 42);
            store.gc(None).unwrap();
            assert_eq!(answer.call(&mut store, ()).unwrap().0, 42);
        }
        write(root.path(), "app.wasm", "prior artifact");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("future.wasm", root.path().join("project/future-alias.wasm"))
            .unwrap();
        write(
            root.path(),
            "deps.sus",
            "{:worlds {:first {:namespace app.core :wit \"api.wit\" :output \"future.wasm\"} :second {:namespace app.core :wit \"api.wit\" :output \"future-alias.wasm\"}}}",
        );
        let output = command(root.path(), &[]);
        assert!(
            !output.status.success(),
            "Dangling symlink outputs silently collided"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("share output"));
        assert!(!root.path().join("project/future.wasm").exists());
    }
}

#[test]
fn project_command_rejects_ignored_main_and_conflicting_configuration_selection() {
    let root = fixture();
    write(root.path(), "src/app/core.sus", "(ns app.core)");
    write(
        root.path(),
        "api.wit",
        "package test:selection; world api {}",
    );
    write(
        root.path(),
        "deps.sus",
        "{:worlds {:bundle {:namespace app.core :wit \"api.wit\" :output \"app.wasm\"}}}",
    );
    for (flags, expected) in [
        (vec!["--main", "app.core"], "--main uses the official command world and cannot be combined with --wit, --world or --config"),
        (
            vec!["other/deps.sus"],
            "cannot combine a positional configuration with --config",
        ),
    ] {
        write(root.path(), "app.wasm", "prior artifact");
        let output = command(root.path(), &flags);
        assert!(
            !output.status.success(),
            "Project routing silently ignored {flags:?}"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("project/app.wasm")).unwrap(),
            b"prior artifact"
        );
    }
}


#[test]
fn project_compile_fuel_preserves_failed_output_and_executes_explicit_budget() {
    let root = fixture();
    // Reuse this target's project directory/configuration helpers and namespace
    // selection route. No Runtime execution budget is changed.
    write(root.path(), "src/app/core.sus",
          "(ns app.core) (defmacro result [] 42) (def calculate (fn [] (result)))");
    write(root.path(), "api.wit",
          "package test:project-budget; world api { export calculate: func() -> f64; }");
    write(root.path(), "deps.sus",
          "{:src-paths [\"src\"] :worlds {:budget {:namespace app.core :wit \"api.wit\" :wit-world \"api\" :exports {\"calculate\" app.core/calculate} :output \"app.wasm\"}}}");
    success(&command(root.path(), &["--world", ":budget"]));
    write(root.path(), "app.wasm", "prior project artifact");
    let output = command(root.path(), &["--world", ":budget", "--compile-fuel", "0"]);
    assert!(!output.status.success(), "zero compilation limit must not be ignored");
    assert!(String::from_utf8_lossy(&output.stderr).to_ascii_lowercase().contains("fuel"),
            "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(std::fs::read(root.path().join("project/app.wasm")).unwrap(),
               b"prior project artifact");
    success(&command(root.path(), &["--world", ":budget", "--compile-fuel", "10000000000"]));
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path().join("project"))
        .args(["run", "app.wasm", "--invoke", "calculate"])
        .output().unwrap();
    success(&output);
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "42");
}

#[test]
fn check_project_validates_mappings_without_running_initializers_or_writing_outputs() {
    let dir = fixture();
    let root = dir.path();
    write(
        root,
        "src/app/core.sus",
        "(ns app.core) (throw 42) (defn answer [] 73)",
    );
    write(
        root,
        "api.wit",
        "package test:api; world api { export value: func() -> u32; }",
    );
    write(
        root,
        "deps.sus",
        r#"{:worlds
        {:valid {:namespace app.core :wit "api.wit" :exports {"value" app.core/answer} :output "out.wasm"}
         :invalid {:namespace app.core :wit "api.wit" :exports {"unknown" app.core/answer} :output "bad.wasm"}}}"#,
    );
    write(root, "out.wasm", "existing");
    let check = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["check", "--config", "project/deps.sus"])
            .args(args)
            .output()
            .unwrap()
    };
    let valid = check(&["--world", ":valid"]);
    success(&valid);
    assert!(String::from_utf8_lossy(&valid.stdout).contains(":valid"));
    let invalid = check(&[]);
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("Unknown WIT export mapping"),
        "{invalid:?}"
    );
    assert_eq!(invalid.stderr, command(root, &[]).stderr);
    assert_eq!(
        std::fs::read(root.join("project/out.wasm")).unwrap(),
        b"existing"
    );
    assert!(!root.join("project/bad.wasm").exists());
}

#[test]
fn project_basis_is_shared_across_commands_from_nested_directories() {
    use std::{fs, io::Write, process::Stdio};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let nested = root.join("work/nested");
    fs::create_dir_all(&nested).unwrap();
    for (dir, value) in [("first", 41), ("second", 42)] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::write(
            root.join(dir).join("dep.cljc"),
            format!("(ns dep) (def answer #?(:clj 0 :suss {value}))"),
        )
        .unwrap();
    }
    fs::create_dir(root.join("app")).unwrap();
    fs::write(
        root.join("app/main.sus"),
        "(ns main (:require [dep :as d])) (defn answer [] d/answer)",
    )
    .unwrap();
    fs::write(
        root.join("app/entry.sus"),
        "(ns entry (:require [dep :as d])) (defn -main [] (wasi.cli/exit-with-code d/answer))",
    )
    .unwrap();
    fs::write(
        root.join("api.wit"),
        "package example:app; world api { export answer: func() -> u32; }",
    )
    .unwrap();
    let manifest = |dir: &str| {
        fs::write(
            root.join("deps.edn"),
            r#"{:paths ["app" "DIR" "./DIR" "missing"]
          :suss/worlds {:api {:namespace main :wit "api.wit" :output "app.wasm"
                              :exports {"answer" main/answer}}}}"#
                .replace("DIR", dir),
        )
        .unwrap();
    };
    manifest("first");
    #[cfg(unix)]
    {
        fs::rename(root.join("deps.edn"), root.join("manifest")).unwrap();
        std::os::unix::fs::symlink("manifest", root.join("deps.edn")).unwrap();
    }
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&nested)
            .args(args)
            .output()
            .unwrap()
    };
    let ok = |args: &[&str]| {
        let out = cli(args);
        success(&out);
        String::from_utf8(out.stdout).unwrap()
    };
    let inspect = ["basis", "--format", "json", "-n", "dep"];
    let first = ok(&inspect);
    let at_root = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(inspect)
        .output()
        .unwrap();
    assert_eq!(at_root.stdout, first.as_bytes());
    let report: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(report["source"]["relative-path"], "dep.cljc");
    assert_eq!(report["roots"].as_array().unwrap().len(), 3);
    let expr = "(require '[dep :as d])\nd/answer\n";
    fs::write(nested.join("script.sus"), expr).unwrap();
    for args in [&["-e", expr][..], &["script.sus"]] {
        assert_eq!(ok(args).trim(), "41");
    }
    let mut repl = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(&nested)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    repl.stdin
        .take()
        .unwrap()
        .write_all(expr.as_bytes())
        .unwrap();
    let out = repl.wait_with_output().unwrap();
    success(&out);
    assert!(
        String::from_utf8_lossy(&out.stdout).ends_with("41\n"),
        "{out:?}"
    );
    assert!(ok(&["analyze", "-n", "dep", "--emit", "forms"]).contains("41"));
    assert!(
        ok(&[
            "analyze",
            "-n",
            "dep",
            "--src",
            "../../second",
            "--emit",
            "forms"
        ])
        .contains("42")
    );
    assert_eq!(cli(&["-m", "entry"]).status.code(), Some(41));
    ok(&["check"]);
    ok(&["compile"]);
    let invoke = ["run", "../../app.wasm", "--invoke", "answer"];
    assert_eq!(ok(&invoke).trim(), "41");
    manifest("second");
    assert_ne!(ok(&inspect), first);
    ok(&["compile"]);
    assert_eq!(ok(&invoke).trim(), "42");
    manifest("first");
    fs::write(root.join("app/dep.sus"), "(ns dep)").unwrap();
    assert!(!cli(&inspect).status.success());
    assert!(!cli(&["compile"]).status.success());
}

#[test]
fn project_basis_layers_user_extra_and_selected_aliases() {
    use std::fs;
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    for (name, contents) in [
        (".clojure", r#"{:aliases {:dev {:extra-paths ["clj"]}}}"#),
        (".suss", r#"{:aliases {:dev {:main-opts ["-e" "17"]}}}"#),
    ] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("deps.edn"), contents).unwrap();
    }
    fs::write(
        root.join("deps.edn"),
        r#"{:paths ["app"]
        :aliases {:test {:extra-paths ["test"] :jvm-opts ["-Xmx1g"]}
                  :unused {:extra-deps {demo/lib {:mvn/version "1"}}}}}"#,
    )
    .unwrap();
    fs::write(root.join("more.edn"), r#"{:paths ["extra"]}"#).unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&root)
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .args(args)
            .output()
            .unwrap()
    };
    let roots = |args: &[&str]| {
        let out = cli(args);
        success(&out);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        report["roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                Path::new(r["path"].as_str().unwrap())
                    .strip_prefix(&root)
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        roots(&[
            "--clojure-user",
            "-Sdeps",
            "more.edn",
            "-A:dev:test",
            "basis",
            "--format",
            "json"
        ]),
        ["clj", "test", "extra"].map(std::path::PathBuf::from)
    );
    assert_eq!(
        roots(&[
            "--clojure-user",
            "-Srepro",
            "-A:dev:test",
            "basis",
            "--format",
            "json"
        ]),
        ["test", "app"].map(std::path::PathBuf::from)
    );
    let out = cli(&["-M:dev"]);
    success(&out);
    assert_eq!(out.stdout, b"17\n");
    let out = cli(&[
        "-Sdeps",
        r#"{:aliases {:dev {:main-opts ["-e" "23"]}}}"#,
        "-M:dev",
    ]);
    success(&out);
    assert_eq!(out.stdout, b"23\n");
    let out = cli(&["-A:test:missing", "basis"]);
    success(&out);
    let warnings = String::from_utf8_lossy(&out.stderr);
    assert!(
        warnings.contains(":missing") && warnings.contains(":jvm-opts"),
        "{warnings}"
    );
    let out = cli(&["-A:unused", "basis"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("demo/lib"));
}

#[test]
fn project_basis_local_transitive_source_resource_macro_and_cache() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["app", "middle/src", "leaf/src", "leaf/resources"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for (name, source) in [
        (
            "deps.edn",
            r#"{:paths ["." "app"] :deps {demo/middle {:local/root "middle"}}
         :suss/worlds {:api {:wit "api.wit" :output "app.wasm" :exports {"answer" app/answer}}}}"#,
        ),
        (
            "api.wit",
            "package example:app; world api { export answer: func() -> u32; }",
        ),
        (
            "app/app.cljc",
            "(ns app (gen-world :api) (:require [middle :as m])) (defn answer [] m/value)",
        ),
        (
            "middle/deps.edn",
            r#"{:deps {demo/leaf {:local/root "../leaf"}}}"#,
        ),
        (
            "middle/src/middle.cljc",
            "(ns middle (:require [leaf :as l]) (:require-macros [tools :refer [twice]])) (def value (twice l/value))",
        ),
        (
            "leaf/deps.edn",
            r#"{:paths ["src" "resources"] :aliases {:dev {:extra-paths ["missing"]}}}"#,
        ),
        (
            "leaf/src/tools.cljc",
            "(ns tools) (defmacro twice [x] `(+ ~x ~x))",
        ),
        (
            "leaf/src/unreachable.cljc",
            "(ns unreachable (gen-world :api)) (throw 17)",
        ),
        ("leaf/resources/marker.txt", "portable"),
    ] {
        fs::write(root.join(name), source).unwrap();
    }
    let cli = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        success(&out);
        String::from_utf8(out.stdout).unwrap()
    };
    let basis = cli(&["basis", "--format", "json", "--resource", "marker.txt"]);
    let report: serde_json::Value = serde_json::from_str(&basis).unwrap();
    assert_eq!(report["source"]["root"]["library"], "demo/leaf");
    for (ns,lib,relative) in [
        ("tools",Some("demo/leaf"),"tools.cljc"),
        ("leaf.src.tools",None,"leaf/src/tools.cljc"),
    ] {
        let output=cli(&["basis","--format","json","-n",ns]);
        let report:serde_json::Value=serde_json::from_str(&output).unwrap();
        assert_eq!(report["source"]["root"]["library"].as_str(),lib);
        assert_eq!(report["source"]["relative-path"],relative);
    }
    for (n, expected) in [(21, "42"), (22, "44")] {
        fs::write(
            root.join("leaf/src/leaf.cljc"),
            format!("(ns leaf) (def value #?(:suss {n} :default 0))"),
        )
        .unwrap();
        cli(&["compile"]);
        assert_eq!(
            cli(&["run", "app.wasm", "--invoke", "answer"]).trim(),
            expected
        );
    }
}

#[test]
fn tree_shaking_named_builds_isolate_alias_roots_and_allow_explicit_override() {
    let root = fixture();
    let dir = root.path().join("project");
    write(root.path(), "src/state.sus", "(ns state) (def n (atom 41))");
    write(
        root.path(),
        "src/app/core.sus",
        "(ns app.core (:require [state :as s]) (gen-world :api)) (defn run [] @s/n)",
    );
    write(
        root.path(),
        "src/hooks.sus",
        "(ns hooks (:require [state :as s]))
         (def effect (swap! s/n inc))
         (defn ^:export notify [] 0)
         (defmacro only-macro [] 0)",
    );
    write(root.path(), "app.wit", "package test:build; world api { export run: func() -> s64; }");
    write(
        root.path(),
        "deps.edn",
        r#"{:paths ["src"]
            :aliases {:debug {:suss/builds {:small {:keep-vars [hooks/notify]}}}}
            :suss/worlds {:api {:wit "app.wit" :exports {"run" app.core/run}}}
            :suss/builds {:small {:world :api :output "small.wasm" :tree-shake true
                                  :keep-vars [hooks/only-macro]}
                          :full {:world :api :output "full.wasm" :tree-shake false}}}"#,
    );
    let compile = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&dir)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let run = |name: &str| {
        let engine = engine();
        let component = Component::from_file(&engine, dir.join(name)).unwrap();
        assert!(component.get_export_index(None, "notify").is_none());
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance = Linker::new(&engine).instantiate(&mut store, &component).unwrap();
        let f = instance.get_typed_func::<(), (i64,)>(&mut store, "run").unwrap();
        let value = f.call(&mut store, ()).unwrap().0;
        f.post_return(&mut store).unwrap();
        value
    };
    // The builds supply :output, so commands that write nothing accept :api.
    for args in [&["basis"][..], &["-e", "1"], &["analyze", "-n", "state"]] {
        success(&compile(args));
    }
    let unnamed = compile(&["compile", "--world", ":api"]);
    assert!(!unnamed.status.success());
    let message = String::from_utf8_lossy(&unnamed.stderr);
    assert!(message.contains("missing :output for :api"), "{message}");
    success(&compile(&["-A:debug", "compile"]));
    assert_eq!(run("small.wasm"), 42);
    assert_eq!(run("full.wasm"), 41);
    let small = std::fs::read(dir.join("small.wasm")).unwrap();
    let full = std::fs::read(dir.join("full.wasm")).unwrap();
    assert!(small.len() < full.len());
    let invalid = compile(&["compile", "--build", ":small"]);
    assert!(!invalid.status.success());
    let message = String::from_utf8_lossy(&invalid.stderr);
    assert!(message.contains("hooks/only-macro"), "{message}");
    assert_eq!(std::fs::read(dir.join("small.wasm")).unwrap(), small);
    write(root.path(), "src/macros.sus", "(ns macros) (defmacro m [] 0)");
    write(root.path(), "src/twice.sus", "(ns twice) (def n 1)");
    write(root.path(), "src/twice.cljc", "(ns twice) (def n 2)");
    for (build, args, expected) in [
        (":full", vec!["--tree-shake", "--keep-ns", "macros"], "Macro-only"),
        (":full", vec!["--keep-ns", "twice"], "twice"),
        (":full", vec!["--keep-ns", "absent"], "absent"),
        (":full", vec!["--link-report"], "--tree-shake"),
    ] {
        let rejected = compile(&[&["compile", "--build", build][..], &args].concat());
        let message = String::from_utf8_lossy(&rejected.stderr);
        assert!(!rejected.status.success() && message.contains(expected), "{message}");
        assert_eq!(std::fs::read(dir.join("full.wasm")).unwrap(), full);
    }
    success(&compile(&["compile", "--build", ":small", "--no-tree-shake"]));
    assert_eq!(run("small.wasm"), 41);
    assert_eq!(std::fs::read(dir.join("full.wasm")).unwrap(), full);
}

#[test]
fn project_basis_git_prefetch_and_standalone_command_run_offline() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    let lib = tmp.path().join("lib");
    fs::create_dir_all(app.join("src/example")).unwrap();
    fs::create_dir_all(lib.join("pkg/src/example")).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&lib)
            .args([
                "-c",
                "user.name=Suss Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet"]);
    fs::write(lib.join("pkg/deps.edn"), r#"{:paths ["src"]}"#).unwrap();
    fs::write(app.join("src/example/core.cljc"),
        "(ns example.core (:require [example.value :as v])) (defn -main [] (wasi.cli/exit-with-code v/answer))").unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&app)
            .env("SUSS_GIT_DIR", tmp.path().join("cache"))
            .args(["-Srepro"])
            .args(args)
            .output()
            .unwrap()
    };
    for answer in [41, 42] {
        fs::write(
            lib.join("pkg/src/example/value.cljc"),
            format!("(ns example.value) (def answer #?(:clj 9 :suss {answer}))"),
        )
        .unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "fixture"]);
        let sha = git(&["rev-parse", "HEAD"]);
        let manifest = format!(
            r#"{{:deps {{example/value {{:git/url "{}" :git/sha "{sha}" :deps/root "pkg"}}}}}}"#,
            lib.display()
        );
        fs::write(app.join("deps.edn"), manifest).unwrap();
        success(&cli(&["-P"]));
        let outdated = cli(&["deps", "outdated"]);
        success(&outdated);
        assert!(String::from_utf8_lossy(&outdated.stdout).contains(&format!("current {sha}")));
        if answer == 41 {
            success(&cli(&["deps", "lock"]));
        } else {
            let stale = cli(&["--locked", "-P"]);
            assert!(!stale.status.success());
            assert!(String::from_utf8_lossy(&stale.stderr).contains("stale suss.lock.edn"));
            success(&cli(&["deps", "update"]));
        }
        let disconnected = tmp.path().join("disconnected");
        fs::rename(&lib, &disconnected).unwrap();
        success(&cli(&["--offline", "deps", "verify"]));
        success(&cli(&["--offline", "deps", "check"]));
        assert!(!cli(&["--offline", "deps", "outdated"]).status.success());
        let find = cli(&["--offline", "deps", "find", "example.value"]);
        success(&find);
        assert!(String::from_utf8_lossy(&find.stdout).contains(&sha));
        if answer == 41 {
            let report = cli(&["--offline", "--locked", "analyze", "--main", "-n", "example.core", "--index", "json"]);
            success(&report);
            let doc: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
            assert_eq!(doc["targets"]["example.value"]["root"]["revision"], sha);
            assert!(doc["entries"].as_array().unwrap().iter().any(|e|
                e["namespace"] == "example.value" && e["name"] == "answer" && e["span"]["line"] == 1));
        }
        let direct = cli(&["--offline", "-M", "-m", "example.core"]);
        assert_eq!(direct.status.code(), Some(answer), "{direct:?}");
        success(&cli(&[
            "--offline",
            "--locked",
            "--no-cache",
            "compile",
            "-m",
            "example.core",
            "-o",
            "app.wasm",
        ]));
        fs::rename(&disconnected, &lib).unwrap();
    }
    fs::rename(tmp.path().join("cache"), tmp.path().join("hidden-cache")).unwrap();
    assert!(!cli(&["--offline", "-P"]).status.success());
    let run = cli(&["run", "app.wasm"]);
    assert_eq!(run.status.code(), Some(42), "{run:?}");
}

#[test]
fn project_basis_why_uses_an_unexcluded_path() {
    let tmp = tempfile::tempdir().unwrap();
    for (dir, manifest) in [
        (".", r#"{:deps {demo/a {:local/root "a"} demo/b {:local/root "b"}}}"#),
        ("a", r#"{:deps {demo/c {:local/root "../c" :exclusions [demo/d]}}}"#),
        ("b", r#"{:deps {demo/c {:local/root "../c"}}}"#),
        ("c", r#"{:deps {demo/d {:local/root "../d"}}}"#),
        ("d", "{}"),
    ] {
        let base = tmp.path().join(dir);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("deps.edn"), manifest).unwrap();
    }
    let why = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(tmp.path())
        .args(["-Srepro", "deps", "why", "demo/d"])
        .output()
        .unwrap();
    success(&why);
    assert!(String::from_utf8_lossy(&why.stdout).starts_with("demo/b -> demo/c -> demo/d\n"));
}

mod contracts;
mod execution;
mod jvm_only;
mod clojurescript_files;
mod providers;
mod watch;
