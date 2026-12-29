use std::io::Write;
use std::process::{Command, Stdio};
fn repl(source: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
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
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn persistent_session_command_compiled_macros_keep_effects_and_old_expansions() {
    let output = repl(concat!(
        "(def counter 0)\n",
        "(defmacro add-two [x] (list '+ x 2))\n",
        "(def f (fn [] (add-two 40)))\n",
        "(add-two (do (def counter (+ counter 1)) 40))\n",
        "counter\n",
        "(defmacro add-two [x] (list '+ x 3))\n",
        "(f)\n",
        "(add-two 39)\n",
        "(defmacro invoke [& xs] xs)\n",
        "(invoke + 20 22)\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "#'user/counter\n#'user/add-two\n#'user/f\n42\n1\n#'user/add-two\n42\n42\n#'user/invoke\n42\n"
    );
}
#[test]
fn persistent_session_command_compiled_macros_namespace_errors_and_reset() {
    let output = repl(concat!(
        "(defmacro answer ([] 42))\n",
        ":in-ns other\n",
        "(defmacro answer [] 40)\n",
        "(+ (answer) 2)\n",
        "(user/answer)\n",
        "(defmacro answer [] unresolved)\n",
        "(+ (answer) 2)\n",
        "(defmacro bad [] (atom 1))\n",
        "(def ghost 0) (bad)\n",
        "ghost\n",
        ":reset\n",
        "(user/answer)\n",
        "(+ 20 22)\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "#'user/answer\nnil\n#'other/answer\n42\n42\n42\n#'other/bad\nnil\n42\n"
    );
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(errors.lines().count(), 4, "{errors}");
    for expected in ["unresolved", "macro data", "ghost", "user/answer"] {
        assert!(errors.contains(expected), "{errors}");
    }
}

#[test]
fn namespace_session_command_compiled_macros_expand_load_and_reload() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("src/leaf.sus"),
        "(ns leaf) (def read (fn [] (user/add-two 40)))",
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
        .arg("repl")
        .current_dir(root.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            concat!(
                "(defmacro add-two [x] (list '+ x 2))\n",
                ":load leaf\n",
                "(leaf/read)\n",
                "(defmacro add-two [x] (list '+ x 3))\n",
                "(leaf/read)\n",
                ":reload leaf\n",
                "(leaf/read)\n"
            )
            .as_bytes(),
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "#'user/add-two\nnil\n42\n#'user/add-two\n42\nnil\n43\n"
    );
}
#[test]
fn session_lifecycle_compiled_macro_reset_failure_preserves_both_phase_stores() {
    use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};
    let mut runtime = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(def keep 17)").unwrap();
    portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(defmacro answer [] 42)").unwrap();
    let old = runtime.eval("keep").unwrap();
    let before = runtime.stats();
    macros.set_operation_fuel(0);
    assert!(portable_repl::reset_compiled(&mut runtime, &mut macros).is_err());
    assert_eq!(runtime.stats(), before);
    assert!(runtime.inspect(&old, |_, _| Ok(())).is_ok());
    macros.set_operation_fuel(10_000_000);
    assert_eq!(
        portable_repl::evaluate_compiled(&mut runtime, &mut macros, "keep").unwrap(),
        "17"
    );
    assert_eq!(
        portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(answer)").unwrap(),
        "42"
    );
    portable_repl::reset_compiled(&mut runtime, &mut macros).unwrap();
    assert!(runtime.inspect(&old, |_, _| Ok(())).is_err());
    assert!(portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(answer)").is_err());
}
#[test]
fn persistent_session_command_compiled_macro_core_aliases_conditionals_and_shadowing() {
    let output = repl(concat!(
        "(cljs.core/defmacro a [] 42)\n",
        "(a)\n",
        "#?(:suss (suss.core/defmacro b [] 42) :default (throw 99))\n",
        "(b)\n",
        "(def defmacro (fn [a b c] (+ a (+ b c))))\n",
        "(defmacro 10 20 12)\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "#'user/a\n42\n#'user/b\n42\n#'user/defmacro\n42\n"
    );
}

#[test]
fn namespace_session_command_compiled_macro_definitions_respect_exclusions_and_aliases() {
    let output = repl(concat!(
        "(ns other (:refer-clojure :exclude [defmacro]) (:require [cljs.core :as c]))\n",
        "(defmacro forbidden [] 99)\n",
        "(c/defmacro allowed [] 42)\n",
        "(allowed)\n",
        "forbidden\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "nil\n#'other/allowed\n42\n"
    );
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(errors.lines().count(), 2, "{errors}");
    assert!(errors.contains("defmacro"), "{errors}");
    assert!(errors.contains("forbidden"), "{errors}");
}


#[test]
fn native_eval_catalog_reaches_the_repl_command() {
    let output = repl(concat!(
        "(eval '(defmacro native-entry-answer [] 42))\n",
        "(native-entry-answer)\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "#'user/native-entry-answer\n42\n");
}


#[test]
fn native_eval_catalog_reaches_repl_inputs_in_both_phases() {
    use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};
    for phase in [suss_compile::portable::resolve::Phase::Runtime, suss_compile::portable::resolve::Phase::Macro] {
        let mut runtime = match phase {
            suss_compile::portable::resolve::Phase::Runtime => Session::new_repl(),
            suss_compile::portable::resolve::Phase::Macro => Session::new_macro(),
        }.unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        portable_repl::evaluate_compiled(&mut runtime, &mut macros,
            "(eval '(defmacro entry-caller-context [] (list 'quote (ns-name *ns*))))").unwrap();
        assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros,
            "(entry-caller-context)").unwrap(), "user", "{phase:?}");
        portable_repl::evaluate_compiled(&mut runtime, &mut macros,
            "(def entry-effects (atom 0))").unwrap();
        portable_repl::evaluate_compiled(&mut runtime, &mut macros,
            "(eval '(defmacro entry-caller-effect [] (swap! entry-effects inc) 42))").unwrap();
        for expected in [1, 2] {
            assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros,
                "(entry-caller-effect)").unwrap(), "42", "{phase:?}");
            assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros,
                "@entry-effects").unwrap(), expected.to_string(), "{phase:?}");
        }
        portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(ns entry.next)").unwrap();
        runtime.collect().unwrap();
        assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros,
            "(user/entry-caller-context)").unwrap(), "entry.next", "{phase:?}");
        assert_eq!(runtime.current_namespace(), "entry.next");
    }
}

#[test]
fn session_namespaces_satisfy_later_requires_within_and_between_submissions() {
    let output = repl(concat!(
        "(ns provider)\n",
        "(def f (fn [] 1))\n",
        "(ns user (:require [provider :as p]))\n",
        "(p/f)\n",
        "(def x 1) (ns other) (def y 41) (ns consumer (:require [other :as o])) (+ o/y user/x)\n",
        "(ns unresolved) (def bad missing-name)\n",
        "(ns caller (:require unresolved))\n",
        "o/y\n",
        "(eval '(def injected 74)) (ns dest)\n",
        "consumer/injected\n",
    ));
    assert!(output.status.success(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("missing-name"), "{error}");
    assert!(
        error.contains("No source for namespace unresolved"),
        "{error}"
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "nil\n#'provider/f\nnil\n1\n42\n41\nnil\n74\n"
    );
}

#[test]
fn prompt_history_keeps_runtime_identity_and_the_last_thrown_value() {
    let output = repl(concat!(
        "[*1 *2 *3 *e]\n",
        "(let [a (atom 4)] (fn [] @a))\n",
        "false\n",
        "nil\n",
        "(throw (ex-info \"boom\" {:n 2}))\n",
        "[*1 *2 (*3) (ex-message *e) (:n (ex-data *e))]\n",
        ":reset\n",
        "[*1 *2 *3 *e]\n",
    ));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("[nil nil nil nil]\n"), "{stdout}");
    assert!(stdout.contains("[nil false 4 \"boom\" 2]\n"), "{stdout}");
    assert!(stdout.ends_with("[nil nil nil nil]\n"), "{stdout}");
    assert!(String::from_utf8(output.stderr).unwrap().contains("boom"));
}

#[test]
fn quoted_macroexpand_uses_compiled_macros_and_respects_lexical_shadowing() {
    let output = repl(concat!(
        "(defmacro inner [x] (list '+ x 1))\n",
        "(defmacro outer [x] (list 'inner x))\n",
        "(= '(inner unbound) (macroexpand-1 '(outer unbound)))\n",
        "(= '(+ unbound 1) (macroexpand '(outer unbound)))\n",
        "(let [outer 0] (= '(outer unbound) (macroexpand '(outer unbound))))\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert!(String::from_utf8(output.stdout).unwrap().ends_with("true\ntrue\ntrue\n"));
}

#[test]
fn prompt_resolves_live_core_and_local_vars_with_aliases_and_exclusions() {
    let output = repl(concat!(
        "(ns demo.origin)\n",
        "(def field 42)\n",
        "(ns demo.lookup (:refer-clojure :exclude [map]) ",
        "(:require [demo.origin :as o :refer [field] :rename {field renamed}]))\n",
        "(def inc 55)\n",
        "[(= #'inc (resolve 'inc)) (nil? (resolve 'map)) ",
        "(= #'demo.origin/field (resolve 'o/field) (resolve 'renamed)) ",
        "(= #'clojure.core/inc (ns-resolve 'user 'inc)) ",
        "(= #'clojure.core/map (resolve 'clojure.core/map))]\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert!(String::from_utf8(output.stdout).unwrap().ends_with("[true true true true true]\n"));
}

#[test]
fn public_clojure_test_projects_match_the_pinned_jvm_runs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/oracle/fixtures/public-tests");
    // The unchanged JVM driver exercises the same three scripts, including
    // the nonzero exit control. No files from the private suite are on src.
    let cycle = ":open :outer :inner :body :message :inner-end :outer-end :close";
    let trace = format!(":trace [{cycle} {cycle} {cycle}]");
    let projects: [(&str, i32, &[&str]); 3] = [
        ("pass", 0, &[":passing [[1 6 0 0] [1 6 0 0] [1 6 0 0]]", &trace]),
        ("fail", 1, &[
            ":totals [2 6 3 2]", ":cleanup [:cleanup]", "FAIL in (broken)",
            "nested diagnostic", "intentional failure", "expected: (= 1 2)",
            "ERROR in (broken)", "inside", "outside",
        ]),
        ("hooks", 0, &[
            ":non-test nil",
            ":reported [:begin-test-ns :begin-test-var :pass :end-test-var :end-test-ns :summary]",
            ":events [selected :called selected :called]",
            ":custom 1 1",
            ":results [[1 1 0 0] [1 1 0 0]]",
        ]),
    ];
    for (file, exit, lines) in projects {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&root)
            .arg(format!("{file}.cljc"))
            .arg("--compile-fuel")
            .arg(suss_test_support::compilation_fuel::COMPILATION_FUEL.to_string())
            .output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(exit), "{file}: {stdout}\n{stderr}");
        for line in lines {
            assert!(stdout.contains(line), "{file}: missing {line} in {stdout}\n{stderr}");
        }
        if exit != 0 {
            assert!(stderr.contains("Tests failed"), "{stderr}");
        }
    }
}

#[test]
fn pprint_is_opt_in_and_pp_uses_the_last_repl_result() {
    let output = repl(concat!(
        "(require '[clojure.pprint :as pp])\n",
        "[1 2 3]\n",
        "(binding [pp/*print-right-margin* 4] (pp/pp))\n",
        "[1 2 3]\n",
    ));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "nil\n[1 2 3]\n[1\n 2\n 3]\nnil\n[1 2 3]\n");
}

const LIBRARY_RUNNER: &str = include_str!("../../../tests/oracle/fixtures/library-run.cljc");

fn library_output(root: &std::path::Path, expr: &str, exit: i32) -> (String, String) {
    let fuel = suss_test_support::compilation_fuel::COMPILATION_FUEL.to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["--compile-fuel", &fuel, "--fuel", &fuel, "-e", expr])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(exit), "{stdout}\n{stderr}");
    (stdout, stderr)
}

fn check_reports(stdout: &str, ns: &str, expected: &serde_json::Map<String, serde_json::Value>) {
    let mut reports = Vec::new();
    let mut totals = [0; 3];
    for (name, counts) in expected {
        let [p, f, e]: [u64; 3] = serde_json::from_value(counts.clone()).unwrap();
        reports.push(format!("VAR {name} {p} {f} {e}"));
        totals[0] += p;
        totals[1] += f;
        totals[2] += e;
    }
    let [p, f, e] = totals;
    assert!(!reports.is_empty() && p + f + e > 0);
    reports.push(format!("TOTAL {ns} {} {p} {f} {e}", expected.len()));
    let mut actual: Vec<_> = stdout.lines()
        .filter(|s| s.starts_with("VAR ") || s.starts_with("TOTAL "))
        .map(str::to_owned)
        .collect();
    actual.sort();
    reports.sort();
    assert_eq!(actual, reports, "{stdout}");
}

#[test]
fn unchanged_library_projects_match_the_reviewed_observations() {
    use sha2::{Digest, Sha256};
    use std::fs;

    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/oracle/libraries.json")).unwrap();
    for row in lock["libraries"].as_array().unwrap() {
        let name = row["repo"].as_str().unwrap().split('/').next_back().unwrap();
        let base = repo.join("vendor/portability").join(name);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let src = row["source"].as_str().unwrap();
        let ns = row["tests"].as_str().unwrap();
        let result = &row["suss"];
        // Check the source by itself before making the test namespace available.
        for (index, namespace) in [src, ns].iter().enumerate() {
            let relative = namespace.replace('.', "/").replace('-', "_") + ".cljc";
            let input = format!("{}/{relative}", row["roots"][index].as_str().unwrap());
            let bytes = fs::read(base.join(&input)).unwrap();
            let digest = format!("{:x}", Sha256::digest(&bytes));
            assert_eq!(digest, row["sha256"][&input], "{input}");
            let output = root.join("src").join(relative);
            fs::create_dir_all(output.parent().unwrap()).unwrap();
            fs::write(output, bytes).unwrap();
            if index == 0 {
                let expr = format!("(ns user (:require [{src}])) (println :loaded)");
                if let Some(error) = result["source-error"].as_str() {
                    let (out, err) = library_output(root, &expr, 1);
                    assert!(err.contains(error) && !out.contains(":loaded"), "{err}");
                } else {
                    let (out, _) = library_output(root, &expr, 0);
                    assert!(out.lines().any(|line| line == ":loaded"));
                }
            }
        }

        let expr = format!("(ns user (:require [clojure.test :as t] [{ns}]))\n\
                            {LIBRARY_RUNNER}\n(observe-library '{ns})");
        if let Some(error) = result["tests-error"].as_str() {
            let (out, err) = library_output(root, &expr, 1);
            assert!(err.contains(error), "{ns}: {err}");
            assert!(!out.contains("VAR ") && !out.contains("TOTAL "), "{out}");
        } else {
            let expected = result["observations"].as_object().unwrap();
            let failed = expected.values().any(|v| v[1] != 0 || v[2] != 0);
            let (out, err) = library_output(root, &expr, i32::from(failed));
            if failed {
                assert!(err.contains("Incomplete or failing library tests"), "{err}");
            }
            check_reports(&out, ns, expected);
        }
    }
}

#[test]
fn library_controls_reject_failures_missing_tests_and_unavailable_dependencies() {
    let root = tempfile::tempdir().unwrap();
    for (definition, summary) in [
        ("(t/deftest broken (t/is (= 1 2)))", "1 0 1 0"),
        ("(def ordinary 1)", "0 0 0 0"),
    ] {
        let expr = format!("(ns control (:require [clojure.test :as t]))\n\
                            {definition}\n{LIBRARY_RUNNER}\n(observe-library 'control)");
        let (out, err) = library_output(root.path(), &expr, 1);
        assert!(out.contains(&format!("TOTAL control {summary}")), "{out}");
        assert!(err.contains("Incomplete or failing library tests"), "{err}");
    }
    let (out, err) = library_output(
        root.path(), "(ns user (:require [portability.no-such-dependency])) (prn :loaded)", 1,
    );
    assert!(err.contains("No source for namespace portability.no-such-dependency") && !out.contains(":loaded"), "{err}");
}

#[cfg(unix)]
#[test]
fn project_repl_recovers_after_failed_addition_and_keeps_state() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("lib/src/demo")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("deps.edn"), "{}").unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    fs::write(root.join("lib/src/demo/math.cljc"), r#"(ns demo.math)
(defn answer "Portable result" [] #?(:suss 42 :clj missing))"#).unwrap();
    let run = |source: &str, locked: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_suss"));
        cmd.current_dir(root).args(["-Srepro", "--offline"]);
        if locked { cmd.arg("--locked"); }
        let mut child = cmd.arg("repl").stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
    };
    let (out, err) = run(r#"(def saved
  7)
:add-libs {demo/bad {:local/root "missing"}}
:add-libs {demo/math {:local/root "lib"}}
:complete demo.m
:doc demo.math/answer
:source demo.math/answer
:apropos demo.math/swe
(require 'demo.math)
(+ saved (demo.math/answer))
:add-libs {demo/math {:local/root "other"}}
(demo.math/answer)
"#,false);
    for fragment in ["demo.math", "Portable result", "math.cljc:2", "(defn answer", "49\n", "42\n"] {
        assert!(out.contains(fragment), "{fragment}: {out} {err}");
    }
    assert!(err.contains("missing") && err.contains("restart"), "{err}");
    assert!(Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root)
        .args(["-Srepro","deps","lock"]).status().unwrap().success());
    let (out, err) = run(":add-libs {demo/math {:local/root \"lib\"}}\nsaved\n(+ 2 3)\n",true);
    assert!(err.contains("locked session") && err.contains("saved"), "{err}");
    assert!(out.ends_with("5\n"), "{out}");
}

/// Drive one REPL, checking each input's output before sending the next.
#[cfg(unix)]
#[test]
fn project_repl_reloads_macros_and_explains_library_sources() {
    use std::{fs, io::{BufRead, BufReader}};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["src/app", "lib/src/lib", "extra/src/a"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("deps.edn"), r#"{:deps {demo/lib {:local/root "lib"}}}"#).unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    fs::write(root.join("extra/deps.edn"), "{}").unwrap();
    fs::write(root.join("extra/src/a/extra.cljc"), r#"(ns a.extra)
(defn hi {:doc "Attribute doc."} [] :extra)
(defn ^{:doc "Metadata doc."} lo [] 1)
(defmulti area "Multi doc." :shape)
(deftype Point [x])
(defprotocol Shape (edge [this] "Method doc."))"#).unwrap();
    let mac = |body: &str| fs::write(root.join("lib/src/lib/mac.cljc"),
        format!("(ns lib.mac)\n\n(defmacro add [x] {body})")).unwrap();
    let core = |tail: &str| fs::write(root.join("lib/src/lib/core.cljc"),
        format!(r#"(ns lib.core (:require-macros [lib.mac :refer [add]]))
(def state (atom 0))
(defonce kept (atom 0))
(defn value "The current value." [] (add 10))
{tail}"#)).unwrap();
    mac("`(+ ~x 1)");
    core("");
    fs::write(root.join("src/app/main.cljc"), "(ns app.main (:require [lib.core :as l])) (defn go [] (l/value))").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root)
        .args(["-Srepro", "--offline", "repl"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut errors = BufReader::new(child.stderr.take().unwrap());
    let mut say = |text: &str| {
        writeln!(input, "{text}\n:end-of-output").unwrap();
        let mut found = String::new();
        loop {
            let mut line = String::new();
            assert!(output.read_line(&mut line).unwrap() > 0, "{text}: {found}");
            if line == ":end-of-output\n" { return found.trim_end().to_owned(); }
            found += &line;
        }
    };
    let mut error = || {
        // An error's location follows it on lines of their own.
        loop {
            let mut line = String::new();
            assert!(errors.read_line(&mut line).unwrap() > 0);
            if !line.starts_with("  at ") { return line; }
        }
    };
    say("(require '[lib.core :as l] '[app.main :as main])");
    say("(swap! l/state inc)");
    say("(swap! l/kept inc)");
    say("(def held l/value)");
    // A plain reload keeps the macro. Atoms restart and defonce values survive.
    mac("`(+ ~x 100)");
    assert_eq!(say("(require '[lib.core :as again] :reload)"), "nil");
    assert_eq!(say("[(again/value) @l/state @l/kept]"), "[11 0 1]");
    // Dependencies include macros. Captured functions keep their old code.
    assert_eq!(say("(require 'app.main :reload-all)"), "nil");
    assert_eq!(say("[(main/go) (l/value) (held) @l/kept]"), "[110 110 11 1]");
    mac("`(+ ~x 200)");
    say(":reload-all lib.core");
    assert_eq!(say("(l/value)"), "210");
    // Failures name the library source and leave the last working code.
    mac("(missing x)");
    say("(require 'lib.core :reload-all)");
    let message = error();
    assert!(message.contains("lib/mac.cljc:3:"), "{message}");
    assert_eq!(say("(l/value)"), "210");
    mac("`(+ ~x 300)");
    core("(defn bad [] (missing))");
    say("(require 'lib.core :reload-all)");
    let message = error();
    assert!(message.contains("lib/core.cljc:5:15: ") && message.contains("missing"), "{message}");
    assert_eq!(say("(l/value)"), "210");
    core(r#"(throw (ex-info "init failed" {}))"#);
    say("(require 'lib.core :reload-all)");
    assert!(error().contains("init failed"));
    core("");
    say("(require 'lib.core :reload-all)");
    assert_eq!(say("(l/value)"), "310");
    let doc = say("(doc l/value)");
    assert!(doc.contains("lib/core.cljc:4, local") && doc.contains("[]\n") && doc.contains("current value"), "{doc}");
    assert_eq!(say("(clojure.repl/doc lib.core/value)"), doc);
    assert!(say("(source again/value)").contains("(defn value"));
    assert!(say(r#"(apropos "valu")"#).contains("lib.core/value"));
    assert!(say("(doc map)").contains("lazy sequence"));
    // A library whose name sorts first still follows the existing sources.
    say(r#":add-libs {a/extra {:local/root "extra"}}"#);
    say("(require 'a.extra)");
    assert_eq!(say("[(a.extra/hi) (l/value)]"), "[:extra 310]");
    for (name, text) in [
        ("a.extra/hi", "Attribute doc."),
        ("a.extra/lo", "Metadata doc."),
        ("a.extra/area", "Multi doc."),
        ("a.extra/edge", "[this]\nMethod doc."),
        ("clojure.test/deftest", "macros.sus"),
    ] {
        let doc = say(&format!("(doc {name})"));
        assert!(doc.contains(text), "{name}: {doc}");
    }
    assert!(say("(source a.extra/Point)").contains("(deftype Point [x])"));
    assert!(say(r#"(apropos "blank?")"#).contains("clojure.string/blank?"));
    say("(doc when)");
    assert!(error().contains("built into the compiler"));
    say("(defn doc [x] :mine)");
    assert_eq!(say("(doc 1)"), ":mine");
    say("(+ 40 2)");
    say("(+ 40 3)");
    assert_eq!(say("[*1 *2]"), "[:end-of-output 43]");
    drop(say);
    drop(input);
    assert!(child.wait().unwrap().success());
}
