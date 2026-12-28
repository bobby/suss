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
