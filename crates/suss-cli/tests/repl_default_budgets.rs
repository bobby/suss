//! A REPL started without budget flags runs ordinary programs: definitions
//! whose macro expansion is expensive, and collection work of a few hundred
//! thousand steps (#289). An explicit limit reports which budget ran out and
//! the flag that raises it.
use std::io::Write;
use std::process::{Command, Stdio};

fn repl(flags: &[&str], source: &str) -> (String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
        .arg("repl")
        .args(flags)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
}

#[test]
fn default_repl_budgets_run_records_protocols_and_large_collections() {
    let (out, errors) = repl(&[], concat!(
        "(defrecord Point [x y])\n",
        "(:y (->Point 1 2))\n",
        "(defprotocol Area (area [s]))\n",
        "(extend-type Point Area (area [p] (* (:x p) (:y p))))\n",
        "(area (->Point 3 4))\n",
        "(deftype Box [v] Area (area [_] v))\n",
        "(area (Box. 9))\n",
        "(let [v (vec (range 100000))] [(count v) (nth v 99999) (reduce + v)])\n",
    ));
    assert_eq!(errors, "");
    let lines = out.lines().collect::<Vec<_>>();
    assert_eq!(lines[1], "2", "{out}");
    assert_eq!(lines[4], "12", "{out}");
    assert_eq!(lines[6], "9", "{out}");
    assert_eq!(lines[7], "[100000 99999 4999950000]", "{out}");
}

#[test]
fn explicit_repl_budgets_name_the_exhausted_budget_and_its_flag() {
    let (out, errors) = repl(&["--fuel", "1000000"], concat!(
        "(count (vec (range 100000)))\n",
        "(+ 1 2)\n",
    ));
    assert_eq!(out, "3\n");
    assert!(errors.contains("Evaluation fuel exhausted (limit 1000000 per input); raise it with --fuel"), "{errors}");
    let (out, errors) = repl(&["--compile-fuel", "1000000"], concat!(
        "(defrecord Point [x y])\n",
        "(+ 1 2)\n",
    ));
    assert_eq!(out, "3\n");
    assert!(errors.contains("Compilation fuel exhausted (limit 1000000 per input); raise it with --compile-fuel"), "{errors}");
    // A runtime trap after a failed compilation is still evaluation fuel.
    let (out, errors) = repl(&["--fuel", "1000000"], concat!(
        "(defrecord Point [x y])\n",
        "(count (vec (range 100000)))\n",
        "(+ 1 2)\n",
    ));
    assert_eq!(out, "3\n");
    let errors = errors.lines().collect::<Vec<_>>();
    assert!(errors[0].starts_with("Error: Compilation fuel exhausted (limit 1000000 per input)"), "{errors:?}");
    assert!(errors[1].starts_with("Error: Evaluation fuel exhausted (limit 1000000 per input)"), "{errors:?}");
    // A macro definition traps in the macro session: compilation fuel, not
    // the (ample) evaluation budget.
    let (_, errors) = repl(&["--fuel", "100000000000", "--compile-fuel", "3000"], "(defmacro m [] 1)\n");
    assert!(errors.starts_with("Error: Compilation fuel exhausted (limit 3000 per input); raise it with --compile-fuel"), "{errors}");
}

/// Unbounded budgets never claim exhaustion, and a compiler-internal fixed
/// counter is not reported as a budget the flags could raise.
#[test]
fn unbounded_budgets_report_real_errors() {
    let (out, errors) = repl(&[], "(throw (ex-info \"fuel exhausted\" {}))\n(+ 1 2)\n");
    assert_eq!(out, "3\n");
    assert!(!errors.contains("raise it with"), "{errors}");
}

#[test]
fn eval_reports_and_accepts_operation_limits() {
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_suss")).args(args).output().unwrap();
    let source = "(count (reduce conj [] (range 10000)))";
    for (args, expected) in [
        (vec!["-e", source], "Evaluation fuel exhausted (limit 10000000 per input); raise it with --fuel"),
        (vec!["-e", "(def x 1)", "--fuel", "0", "--compile-fuel", "10000000"],
         "Evaluation fuel exhausted (limit 0 per input); raise it with --fuel"),
        (vec!["-e", "(defmacro m [] 1)", "--compile-fuel", "3000"],
         "Compilation fuel exhausted (limit 3000 per input); raise it with --compile-fuel"),
    ] {
        let output = run(&args);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(String::from_utf8(output.stderr).unwrap().trim(), format!("Error: {expected}"));
    }
    let output = run(&["--fuel", "100000000000", "-e", source]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"10000\n");
}

/// Scripts run to completion, as compiled programs do (#943).
#[test]
fn scripts_have_no_default_evaluation_limit() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("sum.cljc");
    std::fs::write(&file, "(println (reduce + (range 3000000)))").unwrap();
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_suss")).arg(&file).args(args).output().unwrap();
    let output = run(&[]);
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("4499998500000\n"), "{output:?}");
    let output = run(&["--fuel", "100000", "--compile-fuel", "10000000"]);
    assert!(!output.status.success());
    assert_eq!(String::from_utf8(output.stderr).unwrap().trim(),
        "Error: Evaluation fuel exhausted (limit 100000 per input); raise it with --fuel");
}

fn functions(count: usize) -> String {
    (0..count).map(|i| format!(
        "(defn f{i} [x] (let [y (map inc (filter even? (range {i})))] (if (seq y) (reduce + (vals (assoc {{}} :a (first y)))) (count (keys x)))))\n"
    )).collect()
}

/// The default compilation limit leaves room for a large file and still stops
/// a macro that never returns (#967).
#[test]
fn default_compile_limit_fits_a_large_file_and_stops_an_endless_macro() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("large.cljc");
    let run = |source: String| {
        std::fs::write(&file, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_suss")).arg(&file).output().unwrap()
    };
    let output = run(format!("{}(println (f7 {{}}))", functions(200)));
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("1\n"), "{output:?}");
    let output = run("(defmacro m [] (loop [] (recur))) (m)".into());
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("Compilation fuel exhausted (limit 1000000000 per input); raise it with --compile-fuel"), "{error}");
}

/// A macro that reads `&env` doesn't pay for the source and bodies of its
/// namespace's functions (#965). With them, this needed 97 million units.
#[test]
fn reading_the_environment_is_cheap_in_a_namespace_with_functions() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("env.cljc");
    std::fs::write(&file, format!(
        "(ns env)\n{}(defmacro m [x] (if (contains? (:locals &env) x) :local (some? (:ns &env))))\n(println (m q) (let [q 1] (m q)))",
        functions(30))).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss")).arg(&file).args(["--compile-fuel", "25000000"]).output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("true :local\n"), "{output:?}");
}

/// `suss test` evaluates without a limit unless it is given one, as a script does.
#[test]
fn tests_run_without_an_evaluation_limit() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("deps.edn"), "{:paths [\"test\"]}").unwrap();
    std::fs::create_dir(root.path().join("test")).unwrap();
    std::fs::write(root.path().join("test/busy_test.cljc"), "(ns busy-test (:require [clojure.test :refer [deftest is]]))
        (deftest busy (is (= 3000000 (loop [i 0] (if (< i 3000000) (recur (inc i)) i)))))").unwrap();
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).arg("test").args(args).output().unwrap();
    let output = run(&[]);
    assert!(output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 assertions"), "{output:?}");
    let output = run(&["--fuel", "100000", "--compile-fuel", "1000000000"]);
    assert!(!output.status.success(), "{output:?}");
}
