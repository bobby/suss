//! Explicit AOT compilation budgets do not change artifact Runtime execution.
use std::process::Command;

#[test]
fn aot_compile_fuel_file_and_namespace_preserve_defaults_and_failed_output() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("src/budget.sus"),
        "(ns budget) (defmacro result [] 42) (def calculate (fn [] (result)))",
    )
    .unwrap();
    std::fs::write(
        root.path().join("api.wit"),
        "package test:compile-budget; world api { export calculate: func() -> f64; }",
    )
    .unwrap();
    for namespace in [false, true] {
        let compile = |fuel: Option<&str>| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_suss"));
            command.current_dir(root.path()).arg("compile");
            if namespace {
                command.args(["-n", "budget", "--src", "src"]);
            } else {
                command.arg("src/budget.sus");
            }
            command.args([
                "-w",
                "api.wit",
                "--wit-world",
                "api",
                "--export",
                "calculate=budget/calculate",
                "-o",
                "out.wasm",
            ]);
            if let Some(fuel) = fuel {
                command.args(["--compile-fuel", fuel]);
            }
            command.output().unwrap()
        };
        let output = compile(None);
        assert!(
            output.status.success(),
            "default: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::write(root.path().join("out.wasm"), b"prior artifact").unwrap();
        let output = compile(Some("0"));
        assert!(
            !output.status.success(),
            "zero compilation limit must not be ignored"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .to_ascii_lowercase()
                .contains("fuel"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("out.wasm")).unwrap(),
            b"prior artifact"
        );
        let output = compile(Some("10000000000"));
        assert!(
            output.status.success(),
            "explicit: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args(["run", "out.wasm", "--invoke", "calculate"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "42");
    }
}

#[test]
fn expansion_limit_reaches_in_memory_and_warm_aot_builds_without_replacing_the_artifact() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("src/app.sus"),
        "(ns app) (defmacro status [] 23) (def -main (fn [] (wasi.cli/exit-with-code (status))))",
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .args(["--build-dir", "cache"])
            .args(args)
            .output()
            .unwrap()
    };
    let built = cli(&["compile", "-m", "app"]);
    assert!(built.status.success(), "{built:?}");
    let path = root.path().join("app.wasm");
    let original = std::fs::read(&path).unwrap();
    for args in [
        &["--expansion-fuel", "0", "compile", "-m", "app"][..],
        &["--expansion-fuel", "0", "-m", "app"],
    ] {
        let denied = cli(args);
        assert!(!denied.status.success());
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("Expansion fuel exhausted"),
            "{denied:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
    assert_eq!(cli(&["run", "app.wasm"]).status.code(), Some(23));
}

#[test]
fn memory_admission_rejects_a_finite_source_before_replacing_a_command() {
    let root = tempfile::tempdir().unwrap();
    let binary = env!("CARGO_BIN_EXE_suss");
    let file = root.path().join("app.sus");
    let output = root.path().join("app.wasm");
    std::fs::write(&output, b"previous output").unwrap();
    let source = format!(
        "(ns app) (def xs [{}]) (defn -main [] 42)",
        "1 ".repeat(100_000)
    );
    std::fs::write(&file, source).unwrap();
    let build = || {
        Command::new(binary)
            .current_dir(root.path())
            .env("SUSS_COMPILER_MIB", "8")
            .args(["compile", "app.sus", "-m", "app"])
            .output()
            .unwrap()
    };
    let denied = build();
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stderr)
            .contains("reader forms and metadata memory admission"),
        "{denied:?}"
    );
    assert_eq!(std::fs::read(&output).unwrap(), b"previous output");
    std::fs::write(
        &file,
        "(ns app) (def -main (fn [] (wasi.cli/exit-with-code 19)))",
    )
    .unwrap();
    let ok = build();
    assert!(ok.status.success(), "{ok:?}");
    let ran = Command::new(binary)
        .current_dir(root.path())
        .args(["run", "app.wasm"])
        .output()
        .unwrap();
    assert_eq!(ran.status.code(), Some(19), "{ran:?}");
}

/// A checkout's directory must not decide whether it compiles (#914).
#[test]
fn compile_fuel_does_not_depend_on_the_length_of_the_project_path() {
    let root = tempfile::tempdir().unwrap();
    let project = |directory: std::path::PathBuf| {
        std::fs::create_dir_all(directory.join("src/app")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(directory.join(name), text).unwrap();
        write("src/app/tools.sus", "(ns app.tools)\n(defmacro place [] (list 'quote (meta &form)))\n(def ^:private one 1)\n(defn add [x] (+ x one))\n");
        write("src/app/core.sus", "(ns app.core (:require [app.tools :as t]) (:require-macros [app.tools :as t]))\n(def at (t/place))\n(defn calculate [] (if (= \"app/core.sus\" (:file at)) (t/add 41) 0))\n");
        write("api.wit", "package test:place; world api { export calculate: func() -> s64; }");
        directory
    };
    let compile = |directory: &std::path::Path, fuel: u64| {
        Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(directory)
            .args(["--no-cache", "compile", "-n", "app.core", "--src", "src", "-w", "api.wit", "--wit-world", "api",
                "--export", "calculate=app.core/calculate", "-o", "out.wasm", "--compile-fuel", &fuel.to_string()])
            .output().unwrap()
    };
    let short = project(root.path().join("a"));
    let long = project(root.path().join("a-long-directory-name/".repeat(8)));
    let (mut fails, mut works) = (0, 10_000_000);
    let output = compile(&short, works);
    assert!(output.status.success(), "{output:?}");
    while works - fails > 1 {
        let middle = (fails + works) / 2;
        if compile(&short, middle).status.success() { works = middle } else { fails = middle }
    }
    let output = compile(&long, works);
    assert!(output.status.success(), "{works}: {output:?}");
    assert!(!compile(&long, fails).status.success());
    // Nor does a component contain its directory.
    let component = |directory: &std::path::Path| std::fs::read(directory.join("out.wasm")).unwrap();
    assert!(component(&short) == component(&long));
    #[cfg(unix)]
    {
        let linked = root.path().join("linked");
        std::fs::create_dir_all(linked.join("src")).unwrap();
        std::fs::copy(long.join("api.wit"), linked.join("api.wit")).unwrap();
        std::fs::rename(long.join("src/app"), long.join("src/other")).unwrap();
        std::os::unix::fs::symlink(long.join("src/other"), linked.join("src/app")).unwrap();
        let output = compile(&linked, works);
        assert!(output.status.success(), "{works}: {output:?}");
        assert!(component(&short) == component(&linked));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(&long)
        .args(["run", "out.wasm", "--invoke", "calculate"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "42\n", "{output:?}");
}
