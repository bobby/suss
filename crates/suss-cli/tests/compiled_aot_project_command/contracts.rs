use super::{Command, success};

#[test]
fn project_basis_contracts_only_checks_world_without_loading_provider() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/components {demo/native {:local/root "provider.wasm"}}
       :suss/builds {:app {:wit "api.wit" :providers {"answer" {:component demo/native}}}}}"#,
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.join("nested"))
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let inspect = || {
        let result = cli(&["basis", "--contracts-only", "--format", "json"]);
        success(&result);
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let contracts = inspect();
    let report = &contracts["contracts"];
    assert_eq!(report["builds"][":app"]["world"], "app");
    assert_eq!(
        report["builds"][":app"]["providers"]["answer"]["component"],
        "demo/native"
    );
    assert!(report["components"].as_object().unwrap().is_empty());
    assert!(!cli(&["basis"]).status.success());
    fs::write(root.join("provider.wasm"), b"\0asm\x01\0\0\0").unwrap();
    assert_eq!(contracts, inspect());
    let check = cli(&["deps", "check"]);
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("bare core"));
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u64; }",
    )
    .unwrap();
    assert_ne!(
        report["packages"][":app/wit"]["sha256"],
        inspect()["contracts"]["packages"][":app/wit"]["sha256"]
    );
}

#[test]
fn compose_transitive_providers_then_remove_sources_and_invoke() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let consumer = |import: &str, export: &str| {
        wat::parse_str(format!(
            r#"(component
      (import "{import}" (func $imp (result u32)))
      (core func $lower (canon lower (func $imp)))
      (core module $m
        (import "i" "f" (func $f (result i32)))
        (func (export "out") (result i32) call $f i32.const 1 i32.add))
      (core instance $i (instantiate $m (with "i" (instance (export "f" (func $lower))))))
      (func (export "{export}") (result u32) (canon lift (core func $i "out"))))"#
        ))
        .unwrap()
    };
    let provider = |n: u32| {
        wat::parse_str(format!(
            r#"(component
      (core module $m (func (export "f") (result i32) i32.const {n}))
      (core instance $i (instantiate $m))
      (func (export "value") (result u32) (canon lift (core func $i "f"))))"#
        ))
        .unwrap()
    };
    fs::write(
        root.join("app.wit"),
        "package demo:app; world app { import next: func() -> u32; export run: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/components
        {demo/middle {:local/root "middle.wasm" :providers {"value" {:component demo/leaf}}}
         demo/leaf {:local/root "leaf.wasm"}}
       :suss/builds {:app {:wit "app.wit" :namespace app :bindings host
                            :output "suss.wasm" :exports {"run" app/run}
                            :providers {"next" {:component demo/middle}}}}}"#,
    )
    .unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/app.cljc"),
        "(ns app (:require [host :as h])) (defn run [] (+ 1 (h/next)))",
    )
    .unwrap();
    fs::write(root.join("app.wasm"), consumer("next", "run")).unwrap();
    fs::write(root.join("middle.wasm"), consumer("value", "next")).unwrap();
    let cli = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&result);
        String::from_utf8(result.stdout).unwrap()
    };
    for value in [39, 40] {
        fs::write(root.join("leaf.wasm"), provider(value)).unwrap();
        if value == 39 {
            let manifest = fs::read_to_string(root.join("deps.edn")).unwrap();
            let rejected = |args: &[&str]| {
                let out = Command::new(env!("CARGO_BIN_EXE_suss"))
                    .current_dir(root)
                    .arg("-Srepro")
                    .args(args)
                    .output()
                    .unwrap();
                assert!(!out.status.success());
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("aliases a composition input"),
                    "{out:?}"
                );
            };
            for path in ["leaf.wasm", "deps.edn", "app.wit"] {
                let original = fs::read(root.join(path)).unwrap();
                rejected(&["compose", "app.wasm", "--build", "app", "-o", path]);
                assert_eq!(fs::read(root.join(path)).unwrap(), original);
            }
            fs::write(
                root.join("deps.edn"),
                manifest.replace("suss.wasm", "leaf.wasm"),
            )
            .unwrap();
            for command in ["check", "compile"] {
                rejected(&[command, "--build", "app"]);
                assert_eq!(fs::read(root.join("leaf.wasm")).unwrap(), provider(value));
            }
            fs::write(root.join("deps.edn"), manifest).unwrap();
            cli(&["check", "--build", "app"]);
            assert!(!root.join("suss.wasm").exists());
        }
        cli(&["compile", "--build", "app"]);
        assert_eq!(
            cli(&["run", "suss.wasm", "--invoke", "run"]).trim(),
            (value + 2).to_string()
        );
        assert_eq!(
            cli(&["run", "--build", "app", "app.wasm", "--invoke", "run"]).trim(),
            (value + 2).to_string()
        );
        let check = cli(&["compose", "--build", "app", "app.wasm", "--plan"]);
        let plan: serde_json::Value = serde_json::from_str(&check).unwrap();
        assert_eq!(plan["host-imports"], serde_json::json!([]));
        assert_eq!(
            plan["requirements"],
            serde_json::json!({"imports":["next"],"exports":["run"]})
        );
        fs::write(root.join("report.json"), plan["requirements"].to_string()).unwrap();
        assert_eq!(
            cli(&[
                "compose",
                "--build",
                "app",
                "app.wasm",
                "--requirements",
                "report.json",
                "--plan"
            ]),
            check
        );
        assert_eq!(plan["exports"], serde_json::json!(["run"]));
        assert_eq!(plan["edges"].as_array().unwrap().len(), 2);
        let output = format!("out-{value}.wasm");
        assert_eq!(
            cli(&["compose", "--build", "app", "app.wasm", "-o", &output]),
            check
        );
    }
    for path in [
        "app.wit",
        "deps.edn",
        "app.wasm",
        "middle.wasm",
        "leaf.wasm",
    ] {
        fs::remove_file(root.join(path)).unwrap();
    }
    for (output, expected) in [
        ("out-39.wasm", "41"),
        ("out-40.wasm", "42"),
        ("suss.wasm", "42"),
    ] {
        assert_eq!(cli(&["run", output, "--invoke", "run"]).trim(), expected);
    }
}

#[test]
fn migrate_and_select_named_native_and_browser_targets() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("app")).unwrap();
    fs::write(root.join("app/demo.cljc"), "(ns demo) (defn answer [] 42)").unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:example; world api { export answer: func() -> u32; }",
    )
    .unwrap();
    let original = r#"{:src-paths ["app"] :worlds {:api {:namespace demo :wit "api.wit"
        :exports {"answer" demo/answer} :output "old.wasm"}}}"#;
    fs::write(root.join("deps.sus"), original).unwrap();
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap()
    };
    cli(&["compile"]);
    let first = cli(&["run", "old.wasm", "--invoke", "answer"]);
    assert_eq!(first.trim(), "42");
    let preview = cli(&["config", "migrate", "--dry-run"]);
    assert!(!root.join("deps.edn").exists());
    cli(&["config", "migrate"]);
    assert_eq!(fs::read_to_string(root.join("deps.sus")).unwrap(), original);
    assert_eq!(fs::read_to_string(root.join("deps.edn")).unwrap(), preview);
    let named = format!(
        r#"{} :suss/builds {{:native {{:world :api :target :wasi :output "new.wasm"}}
        }}
        :aliases {{:dev {{:suss/build :web}}}}}}"#,
        preview.trim().strip_suffix('}').unwrap()
    );
    fs::write(root.join("deps.edn"), &named).unwrap();
    let foreign = r#"{:source-paths ["app"] :builds {:web {:entries [demo] :target :browser :output-dir "dist"}}}"#;
    fs::write(root.join("shadow-cljs.edn"), foreign).unwrap();
    let import = [
        "config",
        "import",
        "shadow-cljs.edn",
        "--dry-run",
        "--world",
        "api",
    ];
    let imported = cli(&import);
    assert_eq!(fs::read_to_string(root.join("deps.edn")).unwrap(), named);
    fs::write(root.join("deps.edn"), &imported).unwrap();
    assert_eq!(cli(&import), imported);
    assert_eq!(
        fs::read_to_string(root.join("shadow-cljs.edn")).unwrap(),
        foreign
    );
    cli(&["check", "--build", "native"]);
    assert!(!root.join("new.wasm").exists());
    cli(&["-A:dev", "compile", "--build", "native"]);
    assert_eq!(cli(&["run", "new.wasm", "--invoke", "answer"]), first);
    cli(&["check", "--build", "web"]);
    assert!(!root.join("dist").exists());
    cli(&["-A:dev", "compile"]);
    assert!(root.join("dist/index.js").is_file());
}

#[cfg(unix)]
#[test]
fn live_provider_initializers_repeated_calls_and_reset_use_one_session_instance() {
    use std::{fs,io::Write,process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("api.wit"),"package demo:counter; world app { import step: func(x: u32) -> u32; }").unwrap();
    fs::write(root.join("deps.edn"),r#"{:suss/components {demo/provider {:local/root "counter.wasm"}}
      :suss/builds {:app {:wit "api.wit" :bindings demo.host :providers {"step" {:component demo/provider}}}}}"#).unwrap();
    fs::write(root.join("src/counter_test.cljc"),r#"(ns counter-test
        (:require [demo.host :as h] [clojure.test :refer [deftest is]]))
      (def first-result (h/step 41))
      (deftest state (is (= 42 first-result)) (is (= 43 (h/step 41))))"#).unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_suss"));
        cmd.current_dir(root).args(["-Srepro", "--offline"]);
        cmd
    };
    let test = || cli().args(["test","--build","app","--compile-fuel","1000000000"]).output().unwrap();
    let missing = test();
    assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains("demo/provider"));
    fs::write(root.join("counter.wasm"),wat::parse_str(r#"(component
      (core module $m
        (global $count (mut i32) (i32.const 0))
        (func (export "step") (param i32) (result i32)
          global.get $count i32.const 1 i32.add global.set $count
          global.get $count local.get 0 i32.add))
      (core instance $i (instantiate $m))
      (func (export "step") (param "x" u32) (result u32)
        (canon lift (core func $i "step"))))"#).unwrap()).unwrap();
    let result = test();
    success(&result);
    assert!(String::from_utf8_lossy(&result.stdout).contains("2 assertions"));
    let mut child = cli().args(["repl","--build","app"]).stdin(Stdio::piped())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"(require 'demo.host)\n(demo.host/step 41)\n(demo.host/step 41)\n:reset\n(require 'demo.host)\n(demo.host/step 41)\n").unwrap();
    let result = child.wait_with_output().unwrap();
    success(&result);
    assert!(result.stderr.is_empty(),"{result:?}");
    let values: Vec<_> = String::from_utf8_lossy(&result.stdout).lines().filter_map(|line|line.parse::<i64>().ok()).collect();
    assert_eq!(values,[42,43,42]);
}

#[test]
fn dependency_update_resolves_artifacts_before_world_bindings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("suss.lock.edn"), "{corrupt").unwrap();
    std::fs::write(root.join("deps.edn"), r#"
        {:suss/worlds {:app {:wit "unbuilt.wit" :bindings demo.host}}}"#).unwrap();
    for args in [&["deps","update"][..], &["deps","verify"], &["--locked","-P"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro","--offline"])
            .args(args)
            .output().unwrap();
        success(&output);
    }
}
