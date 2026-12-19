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
