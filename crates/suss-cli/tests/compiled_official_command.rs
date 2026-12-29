//! Execute the official command artifact emitted by `compile --main`.
use std::{
    path::Path,
    process::{Command, Output},
};
use wasmtime::component::{
    Component,
    types::{ComponentItem, Type},
};
use wasmtime::{Config, Engine};

fn compile(root: &Path, source: &str) {
    std::fs::write(root.join("app.sus"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["compile", "app.sus", "--main", "app", "-o", "app.wasm"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run(root: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["run", "app.wasm", "--"])
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn main_emits_official_async_result_and_normal_number_completion_succeeds() {
    let root = tempfile::tempdir().unwrap();
    compile(root.path(), "(ns app) (def -main (fn [] 73))");
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model(true)
        .wasm_component_model_async(true)
        // Reporting an exception writes to a stream.
        .wasm_component_model_more_async_builtins(true)
        .wasm_component_model_implements(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let component = Component::from_file(&engine, root.path().join("app.wasm")).unwrap();
    assert!(
        component
            .component_type()
            .imports(&engine)
            .all(|(name, _)| !name.starts_with("wasi:cli/stdout@"))
    );
    let interface = component
        .get_export_index(None, "wasi:cli/run@0.3.1")
        .expect("official versioned command interface");
    let (ComponentItem::ComponentFunc(run_type), _) = component
        .get_export(Some(&interface), "run")
        .expect("official run function")
    else {
        panic!("run must be a function")
    };
    assert!(run_type.async_());
    assert_eq!(run_type.params().len(), 0);
    let results = run_type.results().collect::<Vec<_>>();
    assert_eq!(results.len(), 1);
    let Type::Result(result) = &results[0] else {
        panic!("run must return result")
    };
    assert!(result.ok().is_none() && result.err().is_none());
    let output = run(root.path(), &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "ordinary return is command completion"
    );
    for value in ["false", "nil", "##NaN"] {
        compile(
            root.path(),
            &format!("(ns app) (def -main (fn [] {value}))"),
        );
        let output = run(root.path(), &[]);
        assert!(
            output.status.success(),
            "ordinary {value} return: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn main_receives_only_user_strings_in_order_and_uncaught_exception_fails() {
    let root = tempfile::tempdir().unwrap();
    compile(
        root.path(),
        r#"(ns app)
           (def read-args (fn [] *command-line-args*))
           (def -main
             (fn [first second third]
               (if (and (= [first second third] ["" "λ雪🦊" "--x"])
                        (= (read-args) [first second third]))
                 73
                 (throw 17))))"#,
    );
    let output = run(root.path(), &["", "λ雪🦊", "--x"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    for invoke in ["wasi:cli/run@0.3.1#run", "run"] {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args([
                "run",
                "app.wasm",
                "--invoke",
                invoke,
                "--",
                "",
                "λ雪🦊",
                "--x",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "explicit {invoke}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }
    let failed = run(root.path(), &["", "--x", "λ雪🦊"]);
    assert!(
        !failed.status.success(),
        "source exception must fail the command"
    );
    assert!(failed.stdout.is_empty());
}

#[test]
fn main_uses_compiled_macros_source_paths_and_preflights_selection_before_output() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("deps")).unwrap();
    std::fs::write(root.path().join("deps/math.sus"), "(ns math) (def bias 21)").unwrap();
    let source = "(ns app (:require [math :as m])) (defmacro twice [x] `(+ ~x ~x)) (def -main (fn [] (if (= (twice m/bias) 42) 73 (throw 17))))";
    std::fs::write(root.path().join("app.sus"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path())
        .args([
            "compile", "app.sus", "--main", "app", "--src", "deps", "-o", "app.wasm",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(root.path(), &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let artifact = std::fs::read(root.path().join("app.wasm")).unwrap();
    for flags in [
        ["--wit", "missing.wit"],
        ["--world", "ignored"],
        ["--config", "missing.sus"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args(["compile", "app.sus", "--main", "app", "-o", "app.wasm"])
            .args(flags)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("official command world"));
        assert_eq!(
            std::fs::read(root.path().join("app.wasm")).unwrap(),
            artifact
        );
    }
    std::fs::write(
        root.path().join("app.sus"),
        "(ns wrong) (def -main (fn [] 73))",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path())
        .args(["compile", "app.sus", "--main", "app", "-o", "app.wasm"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("namespace"));
    assert_eq!(
        std::fs::read(root.path().join("app.wasm")).unwrap(),
        artifact
    );
}

#[test]
fn explicit_exit_uses_u8_status_and_invalid_values_are_catchable_language_errors() {
    let root = tempfile::tempdir().unwrap();
    for code in [0, 73, 255] {
        compile(
            root.path(),
            &format!(
                "(ns app) (def -main (fn [] (do (wasi.cli/exit-with-code {code}) (throw 17))))"
            ),
        );
        let output = run(root.path(), &[]);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
        assert!(output.stderr.is_empty());
    }
    compile(
        root.path(),
        "(ns app (:require [wasi.cli :as cli])) (cli/exit-with-code 19) (def -main (fn [] (throw 17)))",
    );
    assert_eq!(run(root.path(), &[]).status.code(), Some(19));
    for invalid in ["-1", "256", "1.5", "nil", "false", "##NaN", "##Inf"] {
        compile(
            root.path(),
            &format!(
                "(ns app) (def -main (fn [] (try (wasi.cli/exit-with-code {invalid}) (catch :default e 73))))"
            ),
        );
        let output = run(root.path(), &[]);
        assert!(
            output.status.success(),
            "invalid status {invalid}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn runtime_exit_capability_is_unavailable_to_compiled_macro_phase() {
    let root = tempfile::tempdir().unwrap();
    compile(root.path(), "(ns app) (def -main (fn [] 73))");
    let artifact = std::fs::read(root.path().join("app.wasm")).unwrap();
    std::fs::write(
        root.path().join("app.sus"),
        "(ns app) (defmacro die [] (wasi.cli/exit-with-code 73)) (def -main (fn [] (die)))",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path())
        .args(["compile", "app.sus", "--main", "app", "-o", "app.wasm"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_ne!(
        output.status.code(),
        Some(73),
        "Macro evaluation must not acquire Runtime exit capability"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Macro"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read(root.path().join("app.wasm")).unwrap(),
        artifact
    );
}

#[test]
fn invalid_official_command_shape_is_rejected_before_guest_initialization() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("app.sus"),
        "(ns app) (def run (fn [] 73)) (throw 17)",
    )
    .unwrap();
    for declaration in ["func() -> u32", "async func() -> u32"] {
        std::fs::write(root.path().join("api.wit"), format!("package wasi:cli@0.3.1; interface run {{ run: {declaration}; }} world selected {{ export run; }}")).unwrap();
        let compiled = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args([
                "compile",
                "app.sus",
                "-w",
                "api.wit",
                "--export",
                "wasi:cli/run@0.3.1#run=app/run",
                "-o",
                "app.wasm",
            ])
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        if let Some(directory) = std::env::var_os("SUSS_OFFICIAL_SHAPE_ARTIFACT_DIR") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            let bytes = std::fs::read(root.path().join("app.wasm")).unwrap();
            let name = format!("official-shape-async-{}.wasm", declaration.starts_with("async"));
            std::fs::write(directory.join(&name), &bytes).unwrap();
            println!("official-shape-artifact={name} bytes={} compiler-source-sha256={}",
                bytes.len(), suss_compile::compiler_source_sha256());
        }
        for invoke in [None, Some("run"), Some("wasi:cli/run@0.3.1#run")] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_suss"));
            command.current_dir(root.path()).args(["run", "app.wasm"]);
            if let Some(invoke) = invoke {
                command.args(["--invoke", invoke]);
            }
            let output = command.output().unwrap();
            assert!(!output.status.success());
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                error.contains("Official command requires async func() -> result"),
                "{declaration}: {error}"
            );
            assert!(
                !error.contains("instantiate"),
                "guest initializer must not run: {error}"
            );
            assert!(output.stdout.is_empty());
        }
    }
}


#[test]
fn main_compile_fuel_preserves_failed_output_and_executes_explicit_budget() {
    let root = tempfile::tempdir().unwrap();
    // Use the existing official-command fixture and run helper. The explicit
    // exit status proves the generated main actually evaluates the macro value.
    compile(root.path(), "(ns app) (defmacro result [] 42) (def -main (fn [] (if (= (result) 42) (wasi.cli/exit-with-code 23) (wasi.cli/exit-with-code 24))))");
    std::fs::write(root.path().join("app.wasm"), b"prior main artifact").unwrap();
    let compile_budget = |fuel: &str| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args(["compile", "app.sus", "--main", "app", "-o", "app.wasm",
                   "--compile-fuel", fuel])
            .output().unwrap()
    };
    let output = compile_budget("0");
    assert!(!output.status.success(), "zero compilation limit must not be ignored");
    assert!(String::from_utf8_lossy(&output.stderr).to_ascii_lowercase().contains("fuel"),
            "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(std::fs::read(root.path().join("app.wasm")).unwrap(), b"prior main artifact");
    let output = compile_budget("10000000000");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let output = run(root.path(), &[]);
    assert_eq!(output.status.code(), Some(23),
               "actual main execution: {}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout.is_empty());
}

#[test]
fn module_main_resolves_roots_and_runs_the_same_command_in_memory_and_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    std::fs::create_dir_all(root.join("src/app")).unwrap();
    std::fs::write(
        root.join("src/app/core.sus"),
        r#"(ns app.core)
           (defn -main [a b]
             (if (= a "--flag")
               (if (= b "") 73 (wasi.cli/exit-with-code 23))
               (throw 42)))"#,
    )
    .unwrap();
    let direct = cli(&["-m", "app.core", "--flag", ""]);
    assert!(direct.status.success(), "{direct:?}");
    assert!(direct.stdout.is_empty());
    assert!(!root.join("core.wasm").exists());
    std::fs::rename(root.join("src"), root.join("project")).unwrap();
    let missing = cli(&["-m", "app.core"]);
    assert!(String::from_utf8_lossy(&missing.stderr).contains("No source for namespace"));
    std::fs::write(root.join("deps.sus"), r#"{:src-paths ["project"]}"#).unwrap();
    let built = cli(&["compile", "-m", "app.core", "-o", "app.wasm"]);
    assert!(built.status.success(), "{built:?}");
    for args in [
        &["-m", "app.core", "--flag", "雪"][..],
        &["run", "app.wasm", "--", "--flag", "雪"],
    ] {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(23), "{output:?}");
    }
    assert_eq!(cli(&["-m", "app.core", "fail", ""]).status.code(), Some(1));
    std::fs::create_dir_all(root.join("alternate/app")).unwrap();
    std::fs::write(root.join("alternate/app/core.sus"), "(ns app.core)").unwrap();
    std::fs::write(
        root.join("deps.sus"),
        r#"{:src-paths ["project" "alternate"]}"#,
    )
    .unwrap();
    let ambiguous = cli(&["-m", "app.core", "--flag", ""]);
    assert!(!ambiguous.status.success());
    assert!(
        String::from_utf8_lossy(&ambiguous.stderr)
            .to_lowercase()
            .contains("ambiguous"),
        "{ambiguous:?}"
    );
}

#[test]
fn command_output_uses_wasi_stdout_and_survives_repl_reset() {
    use std::io::Write;
    use std::process::Stdio;
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    compile(
        root,
        r#"(ns app)
        (println "init")
        (defn -main [x]
          (print "λ雪🦊" (str x x x x x x x x))
          (flush)
          (prn "quoted" [1 2])
          (binding [*print-length* 1] (println [1 2]))
          (println))"#,
    );
    // Span a memory page without relying on a long OS argument limit.
    let chunk = "a".repeat(9000);
    let output = run(root, &[&chunk]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "init\nλ雪🦊 {}\"quoted\" [1 2]\n[1 ...]\n\n",
            chunk.repeat(8)
        )
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all("(println \"λ雪🦊\")\n:reset\n(prn \"ok\")\n".as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "λ雪🦊\nnil\nnil\n\"ok\"\nnil\n"
    );
}
