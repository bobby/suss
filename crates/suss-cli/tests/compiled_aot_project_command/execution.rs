use super::{Command, success};
use std::fs;

#[test]
fn project_execution_modes_use_edn_overrides_and_isolate_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    fs::create_dir_all(root.join("tools/demo")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("tools/demo/task.cljc"),
        r#"
       (ns demo.task)
       (defn run [m] (println (+ (:x m) (:a (:n m)) (:b (:n m)))) (map (fn [x] (println "unexpected") x) [1]))"#,
    )
    .unwrap();
    let manifest = r#"{:paths ["src"]
        :aliases {:tool {:extra-paths ["tools"] :ns-default demo.task
                         :ns-aliases {t demo.task} :exec-fn run
                         :exec-args {:x 1 :n {:a 2}}}}}"#;
    fs::write(root.join("deps.edn"), manifest).unwrap();
    for args in [
        &["-X:tool", "t/run", ":x", "9", "[:n :b]", "7"][..],
        &["-T:tool", "[:n :b]", "7", "{:x 9}"],
    ] {
        let result = cli(args);
        success(&result);
        assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "18");
    }
    for args in [
        &["-X:tool", ":x"][..],
        &["-J-Xmx1g"],
        &["-X", "run"],
        &["--fuel", "1", "-X:tool"],
        &["--compile-fuel", "1", "-M"],
    ] {
        let result = cli(args);
        assert!(!result.status.success());
        assert!(!result.stderr.is_empty());
    }
    fs::write(
        root.join("deps.edn"),
        manifest.replacen('{', r#"{:deps {demo/missing {:local/root "missing"}} "#, 1),
    )
    .unwrap();
    assert!(!cli(&["-P", "-X:tool"]).status.success());
    let prepared = cli(&["-P", "-T:tool"]);
    success(&prepared);
    assert!(!String::from_utf8_lossy(&prepared.stdout).contains("18"));
}

#[test]
fn application_options_follow_the_launcher_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../libraries/tools.cli");
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("deps.edn"),
        format!(
            r#"{{:deps {{demo/options {{:local/root {:?}}}}}
         :aliases {{:run {{:main-opts ["-m" "demo"]}}}}}}"#,
            lib
        ),
    )
    .unwrap();
    fs::write(root.join("src/demo.cljc"), r#"
      (ns demo (:require [clojure.tools.cli :as cli]))
      (def specs [["-h" "--help" "Help"]
                  ["-v" "--verbose" "More" :default 0 :update-fn inc]
                  ["-n" "--name NAME" "Name" :default "me" :validate [seq "empty"]]
                  [nil "--tag TAG" "Tags" :default [] :multi true :update-fn conj]])
      (defn -main [& args]
        (let [result (cli/parse-opts args specs)
              invalid (cli/parse-opts ["--name=" "--oops"] specs)]
          (println (:summary result))
          (wasi.cli/exit-with-code
            (if (and (= (:arguments result) ["p" "-v"])
                     (= (:options result) {:verbose 2 :name "A" :tag ["x" "y"] :help true})
                     (nil? (:errors result))
                     (= (:name (:options invalid)) "me")
                     (= (:errors invalid) ["Failed to validate \"--name \": empty" "Unknown option: \"--oops\""]))
              42 1))))"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args([
            "-Srepro", "-M:run", "-vv", "--name=A", "--tag", "x", "--tag", "y", "-h", "p", "--",
            "-v",
        ])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(42),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim_end(),
        "  -h, --help           Help\n  -v, --verbose    0   More\n  -n, --name NAME  me  Name\n      --tag TAG    []  Tags"
    );
}

#[test]
fn project_tests_report_shared_cljc_assertions_and_exit_codes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/oracle/fixtures/public-tests/src");
    fs::create_dir(root.join("test")).unwrap();
    fs::write(
        root.join("test/fixture_test.cljc"),
        r#"
      (ns fixture-test (:require [clojure.test :refer [deftest is use-fixtures]]))
      (use-fixtures :once (fn [run] (println "<before>") (run) (println "after&")))
      (deftest ^:fast passes (is (= 2 (+ 1 1))))
      (deftest ^:slow ignored (is false))"#,
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        format!(
            r#"{{:deps {{demo/dependency {{:local/root "dependency"}}}}
                :aliases {{:test {{:extra-paths ["test" {:?}]}}}}}}"#,
            samples
        ),
    )
    .unwrap();
    // A library can publish a test namespace alongside the code it covers.
    fs::create_dir_all(root.join("dependency/src/dependency")).unwrap();
    fs::write(root.join("dependency/deps.edn"), "{}").unwrap();
    fs::write(
        root.join("dependency/src/dependency/core.cljc"),
        "(ns dependency.core) (defn twice [x] (* 2 x))",
    )
    .unwrap();
    fs::write(
        root.join("dependency/src/dependency/checks.cljc"),
        "(ns dependency.checks (:require [clojure.test :refer [deftest is]] [dependency.core :as core]))
         (deftest doubles (is (= 42 (core/twice 21))) (is (= 0 (core/twice 0))))",
    )
    .unwrap();
    let run = |args: &[&str], code: i32| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args([
                "-Srepro",
                "-A:test",
                "test",
                "--fuel",
                "100000000",
                "--compile-fuel",
                "1000000000",
                "--seed",
                "7",
                "--junit",
                "report.xml",
            ])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let filtered = run(&["--include", ":fast", "--exclude", "slow"], 0);
    assert!(
        filtered.contains("Testing fixture-test/passes"),
        "{filtered}"
    );
    assert!(filtered.contains("<before>\nafter&"), "{filtered}");
    let captured = fs::read_to_string(root.join("report.xml")).unwrap();
    assert!(
        captured.contains("<system-out>&lt;before&gt;\nafter&amp;"),
        "{captured}"
    );
    let passed = run(&["--var", "sample.passing/arithmetic"], 0);
    assert!(
        passed.contains("Ran 1 tests containing 6 assertions"),
        "{passed}"
    );
    let dependency = run(&["-n", "dependency.checks"], 0);
    assert!(
        dependency.contains("Testing dependency.checks/doubles")
            && dependency.contains("Ran 1 tests containing 2 assertions"),
        "{dependency}"
    );
    let failed = run(&["-n", "sample.failing"], 1);
    assert!(failed.contains("3 failures, 2 errors"), "{failed}");
    let xml = fs::read_to_string(root.join("report.xml")).unwrap();
    assert_eq!(xml.matches("<failure>").count(), 3);
    assert_eq!(xml.matches("<error>").count(), 2);
    // Problems outside a test keep every other result and the XML report.
    fs::create_dir(root.join("test/outside")).unwrap();
    for (name, body) in [
        (
            "asserts",
            "(use-fixtures :once (fn [run] (is (= 1 1)) (run)))
             (deftest inner (is true))
             (deftest outer->inner (inner) (is (= 1 2)))",
        ),
        (
            "throws",
            "(use-fixtures :once (fn [run] (throw (ex-info \"fixture boom\" {}))))
             (deftest unreached (is true))",
        ),
        ("broken", "(deftest unresolved (is (missing-function)))"),
    ] {
        fs::write(
            root.join("test/outside").join(name).with_extension("cljc"),
            format!(
                "(ns outside.{name} (:require [clojure.test :refer [deftest is use-fixtures]]))\n{body}"
            ),
        )
        .unwrap();
    }
    let nested = run(&["-n", "outside.asserts", "--var", "outside.asserts/outer->inner"], 1);
    for expected in [
        "Testing outside.asserts/(fixtures)",
        "FAIL in outside.asserts/outer->inner:",
        "Ran 2 tests containing 3 assertions.\n1 failures, 0 errors.",
    ] {
        assert!(nested.contains(expected), "{nested}");
    }
    let mixed = run(
        &["-n", "outside.broken", "-n", "outside.throws", "-n", "dependency.checks"],
        1,
    );
    for expected in [
        "ERROR in outside.broken/(namespace):",
        "missing-function",
        "ERROR in outside.throws/(fixtures):",
        "fixture boom",
        "Ran 1 tests containing 4 assertions.\n0 failures, 2 errors.",
    ] {
        assert!(mixed.contains(expected), "{mixed}");
    }
    let xml = fs::read_to_string(root.join("report.xml")).unwrap();
    assert!(xml.contains("tests=\"1\"") && xml.contains("name=\"doubles\""), "{xml}");
    assert_eq!(xml.matches("<error>").count(), 2);
    fs::remove_dir_all(root.join("test/outside")).unwrap();
    fs::remove_file(root.join("test/fixture_test.cljc")).unwrap();
    assert!(run(&[], 2).contains("Ran 0 tests"));
}

#[test]
fn script_arguments_after_main_mode_are_application_data() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("demo.cljc"),
        "(ns demo) (prn (vec *command-line-args*)) (map (fn [x] (println :unexpected) x) [1])",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(dir.path())
        .args(["-Srepro", "-M", "demo.cljc", "--fuel", "x", "", "--", "λ"])
        .output()
        .unwrap();
    success(&out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"["--fuel" "x" "" "--" "λ"]"#
    );
}

#[test]
fn compatibility_tracks_selected_sources_and_keeps_unused_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("lib/src")).unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"{:deps {demo/portable {:local/root "lib"}}}"#,
    )
    .unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    let target = root.join("lib/src/sample.cljc");
    fs::write(
        root.join("lib/src/tools.cljc"),
        "(ns tools) (defmacro twice [x] `(+ ~x ~x))",
    )
    .unwrap();
    fs::write(root.join("lib/src/input.cljc"), "(ns input) (def value 21)").unwrap();
    let source = r#"(ns sample
        #?(:clj (:import java.util.Date))
        (:require [clojure.test :refer [deftest is use-fixtures]]
                  #?@(:cljs [["npm-only"]] :suss [[input :as i]]))
        #?@(:clj [(:require-macros [jvm.macros])] :default [(:require-macros [tools :refer [twice]])]))
        #?(:cljs (js/alert "inactive"))
        (defn host-only [] #?(:clj 10 :cljs 11))
        (defn unused [] ::kind)
        (use-fixtures :once (fn [run] (is true) (run)))
        (deftest result (is (= 42 (twice #?(:default i/value :suss 0)))))"#;
    let run = |valid: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args([
                "-Srepro",
                "compatibility",
                "-n",
                "sample",
                "--test",
                "--compile-fuel",
                "1000000000",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), valid, "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout)
            .unwrap_or_else(|_| panic!("{out:?}"))
    };
    fs::write(&target, source).unwrap();
    let report = run(true);
    assert_eq!(report["source"]["root"]["library"], "demo/portable");
    // The fixture asserts too, but is not a test.
    assert_eq!(report["tests"]["count"], 1);
    assert_eq!(report["tests"]["assertions"], 2);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(report["warnings"][0]["definition"], "host-only");
    assert!(report["emittedRuntimeDefinitions"].is_null());
    assert!(
        report["analyzedRuntimeDefinitions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "sample/unused"),
        "{report}"
    );
    assert!(
        report["discoveredNamespaces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "input"),
        "{report}"
    );
    fs::write(&target, format!("{source}\n(defn bad [] (js/alert 42))")).unwrap();
    let failed = run(false);
    assert_eq!(failed["reading"], "passed");
    assert_eq!(failed["analysis"], "failed");
    assert_eq!(failed["execution"], "not-run");
    assert!(failed["diagnostic"].as_str().unwrap().contains("js"));
    assert_eq!(failed["problem"]["kind"], "javascript-api");
    assert_eq!(failed["problem"]["source"]["form"], "js/alert");
}

#[test]
fn compatibility_names_the_library_revision_and_form_of_host_only_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(root.join("lib"))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgSign=false"])
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    fs::create_dir_all(root.join("lib/src/jvm")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    fs::write(
        root.join("lib/src/jvm/only.clj"),
        "(ns jvm.only) (defmacro m [x] (System/getenv x))",
    )
    .unwrap();
    // The failing form starts line 2 of the library, not of the application.
    let cases = [
        ("java", "(ns java-lib)\n(defn f [] (java.util.Date.))", "java-interop", "java.util.Date."),
        ("static", "(ns static-lib)\n(defn f [] (System/nanoTime))", "java-interop", "System/nanoTime"),
        ("script", "(ns script-lib)\n(defn f [] (js/alert 1))", "javascript-api", "js/alert"),
        ("import", "(ns import-lib\n(:import java.util.Date))", "java-import", ":import"),
        ("npm", "(ns npm-lib (:require\n[\"react\" :as r]))", "npm-module", "\"react\""),
        (
            "macro",
            "(ns macro-lib (:require-macros\n[jvm.only :refer [m]]))\n(defn f [] (m 1))",
            "jvm-only-macro",
            "jvm.only",
        ),
        ("absent", "(ns absent-lib)\n(defn f [] (portable-only 1))", "unresolved-name", "portable-only"),
    ];
    for (name, source, ..) in &cases {
        fs::write(root.join(format!("lib/src/{name}_lib.cljc")), source).unwrap();
        let app = format!("(ns {name}-app (:require [{name}-lib :as lib]))");
        fs::write(root.join(format!("src/{name}_app.cljc")), app).unwrap();
    }
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    let revision = git(&["rev-parse", "HEAD"]);
    fs::write(
        root.join("deps.edn"),
        format!(
            r#"{{:paths ["src"] :deps {{demo/hosted {{:git/url "{}" :git/sha "{revision}"}}}}}}"#,
            root.join("lib").display()
        ),
    )
    .unwrap();
    for (name, _, kind, form) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .env("SUSS_GIT_DIR", root.join("cache"))
            .args(["-Srepro", "compatibility", "-n", &format!("{name}-app")])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let problem = &report["problem"];
        assert_eq!(report["analysis"], "failed", "{report}");
        assert_eq!(problem["kind"], kind, "{problem}");
        assert_eq!(problem["source"]["form"], form, "{problem}");
        assert_eq!(problem["source"]["line"], 2, "{problem}");
        assert_eq!(problem["origin"]["root"]["library"], "demo/hosted");
        assert_eq!(problem["revision"], revision, "{problem}");
        assert!(!problem["advice"].as_str().unwrap().is_empty());
        assert_eq!(problem["jvmSource"].is_null(), kind != "jvm-only-macro");
    }
}

#[test]
fn isolated_build_tasks_require_authority_and_preserve_release_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tools = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../libraries/build");
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("test")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("src/app.cljc"), "(ns app) (defn answer [] 42)").unwrap();
    fs::write(root.join("test/app_test.cljc"),"(ns app-test (:require [clojure.test :refer [is deftest]] [app :as a])) (deftest result (is (= 42 (a/answer))))").unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:api; world api { export answer: func() -> u32; }",
    )
    .unwrap();
    fs::write(root.join("build.cljc"),r#"(ns build (:require [suss.build :as b]))
        (defn clean [m] (b/delete {:path "target/app.wasm"}))
        (defn compile-app [m] (b/compile-app {:build :app}))
        (defn release [m] (b/plan (b/create-basis {}) (b/test {:alias :test})
                           (compile-app m)
                           (b/package {:from "target/app.wasm" :to "target/release.wasm"})))
        (defn broken [m] (b/plan (b/compile-app {:build :missing}) (b/delete {:path "target/release.wasm"})))
        (defn invalid [m] (b/package {:from "target/bad.wasm" :to "target/release.wasm"}))
        (defn remove-file [m] (b/delete m))"#).unwrap();
    let config = r#"{:deps/prep-lib {:alias :build :fn compile-app :ensure "target/app.wasm"}
        :aliases {:build {:extra-deps {suss/build {:local/root LIB}} :ns-default build :suss/build-task true}
                  :x {:extra-paths ["."] :extra-deps {suss/build {:local/root LIB}} :suss/build-task true
                      :exec-fn build/remove-file :exec-args {:path "target/release.wasm"}}
                  :test {:extra-paths ["test"]}}
        :suss/builds {:app {:namespace app :wit "api.wit" :exports {"answer" app/answer} :output "target/app.wasm"}}}"#;
    fs::write(
        root.join("deps.edn"),
        config.replace("LIB", &format!("{tools:?}")),
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro", "--offline"])
            .args(args)
            .output()
            .unwrap()
    };
    success(&cli(&["-P", "-T:build", "release"]));
    assert!(!cli(&["-T:build", "release"]).status.success());
    assert!(!cli(&["deps", "prep"]).status.success());
    assert!(!root.join("target/app.wasm").exists());
    success(&cli(&["--allow-build", "deps", "prep"]));
    assert!(root.join("target/app.wasm").exists());
    success(&cli(&["--allow-build", "-T:build", "clean"]));
    assert!(!root.join("target/app.wasm").exists());
    success(&cli(&["--allow-build", "-T:build", "release"]));
    let released = fs::read(root.join("target/release.wasm")).unwrap();
    assert!(
        !cli(&["--allow-build", "-T:build", "broken"])
            .status
            .success()
    );
    // A failed compilation or package keeps both earlier outputs.
    let denied = cli(&["--locked", "--allow-build", "-T:build", "release"]);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("build tasks do not apply --locked"));
    let application = fs::read(root.join("target/app.wasm")).unwrap();
    fs::write(root.join("target/bad.wasm"), "invalid").unwrap();
    let source = fs::read(root.join("src/app.cljc")).unwrap();
    fs::write(root.join("src/app.cljc"), "(ns app) (defn answer [] absent)").unwrap();
    for task in ["compile-app", "invalid"] {
        let failed = cli(&["--allow-build", "-T:build", task]);
        assert!(!failed.status.success(), "{task}");
        assert_eq!(fs::read(root.join("target/app.wasm")).unwrap(), application);
        assert_eq!(fs::read(root.join("target/release.wasm")).unwrap(), released);
    }
    fs::write(root.join("src/app.cljc"), source).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |name| fs::metadata(root.join(name)).unwrap().permissions().mode();
        assert_eq!(mode("target/release.wasm"), mode("target/app.wasm"));
    }
    success(&cli(&[
        "--allow-build",
        "-X:x",
        ":path",
        "\"target/app.wasm\"",
    ]));
    assert!(!root.join("target/app.wasm").exists());
    assert_eq!(
        fs::read(root.join("target/release.wasm")).unwrap(),
        released
    );
    let result = cli(&["run", "target/release.wasm", "--invoke", "answer"]);
    success(&result);
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "42");
}

#[test]
fn new_projects_run_in_clean_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = |path: &std::path::Path, args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(path)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&result);
        String::from_utf8(result.stdout).unwrap()
    };
    for kind in ["app", "lib", "portable", "component", "browser"] {
        let project = format!("project-{kind}");
        cli(tmp.path(), &["new", kind, &format!("demo/{project}")]);
        let root = tmp.path().join(project);
        match kind {
            "app" => assert_eq!(cli(&root, &["-M:run"]).trim(), "42"),
            "lib" | "portable" => {
                cli(&root, &["-A:test", "test", "--compile-fuel", "1000000000"]);
            }
            _ => {
                for command in ["check", "compile"] {
                    cli(&root, &[command, "--build", "app", "--compile-fuel", "1000000000"]);
                }
                if kind == "component" {
                    assert_eq!(cli(&root, &["run", "target/app.wasm", "--invoke", "answer"]).trim(), "42");
                    let provider = fs::read_to_string(root.join("provider.edn")).unwrap();
                    cli(&root, &["-Sdeps", &provider, "deps", "check"]);
                } else {
                    assert!(root.join("dist/index.js").is_file());
                }
            }
        }
    }
}

#[test]
fn editor_index_selects_suss_and_missing_tools_leave_settings_alone() {
    let tmp = tempfile::tempdir().unwrap();
    // clojure-lsp would split an absolute path here at the comma.
    let root = &tmp.path().join("a,b");
    fs::create_dir(root).unwrap();
    for directory in ["src", ".lsp", ".clj-kondo"] {
        fs::create_dir(root.join(directory)).unwrap();
    }
    for file in ["deps.edn", ".lsp/config.edn", ".clj-kondo/config.edn"] {
        fs::write(root.join(file), "{}").unwrap();
    }
    fs::write(root.join("src/shared.cljc"),
        "(ns shared)\n(def value #?(:suss 42 :clj missing-on-clj :cljs js/alert))").unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .env("PATH", root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let index = cli(&["analyze", "-n", "shared", "--index", "edn"]);
    success(&index);
    let report = String::from_utf8(index.stdout).unwrap();
    assert!(report.contains("value") && !report.contains("missing-on-clj"));
    for tool in ["clj-kondo", "clojure-lsp", "cljfmt"] {
        let result = cli(&["lint", "--tool", tool, "src/shared.cljc"]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(&format!("Install {tool}")));
    }
    fs::write(root.join("src/x,y.cljc"), "(ns x)").unwrap();
    // It would report a file outside the source paths as clean.
    fs::write(root.join("outside.cljc"), "(ns outside)").unwrap();
    let result = cli(&["lint", "--tool", "clojure-lsp", "outside.cljc"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("outside the selected source paths"));
    let result = cli(&["lint", "--tool", "clojure-lsp", "src/x,y.cljc"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("contains a comma"));
    for file in [".lsp/config.edn", ".clj-kondo/config.edn"] {
        assert_eq!(fs::read_to_string(root.join(file)).unwrap(), "{}");
    }
}

#[test]
fn editor_index_records_protocols_types_and_var_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("deps.edn"), "{}").unwrap();
    fs::write(
        root.join("src/lib.cljc"),
        "(ns lib)
(defprotocol P (pm [this]))
(deftype T [a] P (pm [_] a))
(defrecord R [b])
(def ^:dynamic *d* 1)",
    )
    .unwrap();
    fs::write(
        root.join("src/app.cljc"),
        "(ns app (:require [lib :as l :refer [*d*]]))
(def own #'l/pm)
(defn f [] (binding [*d* 2 l/*d* 3] [#'own #'map]))",
    )
    .unwrap();
    let index = |ns: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro", "analyze", "-n", ns, "--index", "json"])
            .output()
            .unwrap();
        success(&output);
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let entries = report["entries"].as_array().unwrap().iter();
        entries
            .map(|e| {
                let text = |key: &str| e[key].as_str().unwrap().to_owned();
                // Generated expressions have no span.
                let line = e["span"]["line"].as_u64().unwrap_or(0);
                format!("{} {}/{} {line}", text("op"), text("namespace"), text("name"))
            })
            .collect::<Vec<_>>()
    };
    let library = index("lib");
    for definition in ["P 2", "pm 2", "T 3", "->T 3", "R 4", "->R 4", "*d* 5"] {
        let entry = format!(":def lib/{definition}");
        assert!(library.contains(&entry), "{entry}: {library:#?}");
    }
    let caller = index("app");
    for target in ["lib/pm 2", "app/own 3", "suss.core/map 3"] {
        let entry = format!(":var {target}");
        assert!(caller.contains(&entry), "{entry}: {caller:#?}");
    }
    assert_eq!(caller.iter().filter(|e| *e == ":var lib/*d* 3").count(), 2);
}

#[test]
fn prep_cannot_delegate_to_an_ancestor_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in [root.to_owned(), root.join("sub")] {
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("target/sentinel"), "keep").unwrap();
        fs::write(dir.join("build.sus"), r#"(ns build)
            (defn prepare [m] [{:op :delete :path "target/sentinel"}])"#).unwrap();
    }
    let config = r#"{:deps/prep-lib {:alias :build :fn prepare :ensure "target"}
        :aliases {:build {:ns-default build :suss/build-task true}}}"#;
    fs::write(root.join("deps.edn"), config).unwrap();
    fs::write(root.join("sub/custom.edn"), config).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["-Srepro","--offline","--config","sub/custom.edn","--allow-build","deps","prep"])
        .output().unwrap();
    assert_eq!(fs::read_to_string(root.join("target/sentinel")).unwrap(), "keep");
    success(&output);
    assert!(!root.join("sub/target/sentinel").exists());
}

#[test]
fn project_basis_maven_inspection_distinguishes_platform_requests() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("deps.edn"),
        r#"{:deps {org.clojure/clojure {:mvn/version "1.12.6"}}}"#).unwrap();
    for args in [&["-Stree"][..], &["deps","why","org.clojure/clojure"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(tmp.path())
            .args(["-Srepro","--offline"]).args(args).output().unwrap();
        success(&output);
        assert!(String::from_utf8_lossy(&output.stdout)
            .contains("org.clojure/clojure platform-provided (requested 1.12.6)"));
    }
}
