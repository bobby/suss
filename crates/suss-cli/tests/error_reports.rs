//! What the command line says about an uncaught exception or a compile error (#932).
use std::{io::Write, path::Path, process::{Command, Output, Stdio}};

fn suss(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root).args(args).output().unwrap()
}
fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("deps.edn"), "{:paths [\"src\"]}").unwrap();
    std::fs::create_dir_all(root.path().join("src/app")).unwrap();
    for (path, source) in files {
        std::fs::write(root.path().join(path), source).unwrap();
    }
    root
}
fn failure(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn main_reports_its_exception_on_standard_error() {
    let root = project(&[
        ("src/app/fail.cljc", "(ns app.fail)\n(defn -main [& _]\n  (println \"before\")\n  (throw (ex-info \"my message\" {:id 7} (ex-info \"inner\" {}))))\n"),
        ("src/app/load.cljc", "(ns app.load)\n(def x (/ 1 0))\n(defn -main [& _] nil)\n"),
        ("src/app/data.cljc", "(ns app.data)\n(defn -main [& _]\n  (binding [*err* nil]\n    (throw (ex-info \"lazy data\" {:x (map (fn [y] (/ y 0)) [1])}))))\n"),
        ("src/app/warn.cljc", "(ns app.warn)\n(defn -main [& _]\n  (binding [*out* *err*] (println \"warning\"))\n  (println \"result\"))\n"),
    ]);
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.fail"]);
    assert_eq!(failure(&output), "Uncaught exception in app.fail/-main: my message\n  {:id 7}\nCaused by: inner\n");
    assert_eq!(output.stdout, b"before\n");
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.load"]);
    assert_eq!(failure(&output), "Uncaught exception while loading app/load.cljc:2: Divide by zero\n");
    // Neither data that cannot be printed nor a broken *err* hides the message.
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.data"]);
    assert!(failure(&output).starts_with("Uncaught exception in app.data/-main: lazy data\n  "), "{output:?}");
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.warn"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!((&*output.stdout, &*output.stderr), (&b"result\n"[..], &b"warning\n"[..]));

    // A linked component keeps the report.
    let output = suss(root.path(), &["-Srepro", "compile", "-m", "app.fail", "--tree-shake", "-o", "fail.wasm"]);
    assert!(output.status.success(), "{output:?}");
    let output = suss(root.path(), &["run", "fail.wasm"]);
    assert!(failure(&output).starts_with("Uncaught exception in app.fail/-main: my message\n"), "{output:?}");
}

#[test]
fn runtime_errors_name_the_function_file_and_line() {
    let root = project(&[
        ("script.cljc", "(ns script)\n(defn a [x]\n  (let [y (inc x)]\n    (/ y 0)))\n(try\n  (a 2)\n  (finally (try (throw (ex-info \"handled\" {})) (catch :default _))))\n"),
        // The throw runs inside a lazy sequence, which catches it to clean up.
        ("src/app/lazy.cljc", "(ns app.lazy)\n(defn check [y]\n  (when (odd? y)\n    (throw (ex-info \"odd\" {:y y}))))\n(defn all [xs] (map (fn [x] (inc (check x))) xs))\n"),
    ]);
    let error = failure(&suss(root.path(), &["-e", "(defn a [x] (/ x 0))\n(defn b [x] (a x))\n(b 1)"]));
    assert_eq!(error, "Error: Uncaught language exception: Divide by zero\n  at user/a (line 1)\n");
    let error = failure(&suss(root.path(), &["-e", "nil\n(/ 1 0)"]));
    assert_eq!(error, "Error: Uncaught language exception: Divide by zero\n  at top level (line 2)\n");
    let error = failure(&suss(root.path(), &["-Srepro", "-e", "(require 'app.lazy) (vec (app.lazy/all [1]))"]));
    assert!(error.contains("odd\n  at app.lazy/check (") && error.ends_with("lazy.cljc:4)\n"), "{error}");
}

#[test]
fn cleanup_that_handles_its_own_exception_still_leaves_a_location() {
    let root = project(&[("script.cljc", "(defn a [x] (/ x 0))\n(try\n  (a 2)\n  (finally\n    (try (throw (ex-info \"handled\" {})) (catch :default _))))\n")]);
    let error = failure(&suss(root.path(), &["script.cljc"]));
    assert!(error.starts_with("Error: Uncaught language exception: Divide by zero\n  at "), "{error}");
}

#[test]
fn compile_errors_give_a_line_and_column() {
    let root = project(&[("script.cljc", "(ns script)\n(defn f [x]\n  (when x\n    (+ 1 missing)))\n")]);
    for (source, expected) in [
        ("(def x 1)\n(+ x missing)", "Error: Unresolved Runtime name missing (line 2, column 6)\n"),
        ("(def x 1)\n(foo", "Error: Unclosed collection; expected ) (line 2, column 1)\n"),
        // Forms passed through macros keep their own positions.
        ("(defn f [x]\n  (when x\n    (+ 1 missing)))", "Error: Unresolved Runtime name missing (line 3, column 10)\n"),
    ] {
        assert_eq!(failure(&suss(root.path(), &["-e", source])), expected);
    }
    let error = failure(&suss(root.path(), &["script.cljc"]));
    assert_eq!(error, "Error: script.cljc:4:10: Unresolved Runtime name missing\n");
    // A macro that fails in a loaded file is located there.
    let root = project(&[
        ("script.cljc", "(ns script (:require [app.uses]))\n(println (+ 1 2) \"a script longer than the file it loads\")\n"),
        ("src/app/uses.cljc", "(ns app.uses)\n(defmacro fail [] (throw (ex-info \"boom\" {})))\n(def x\n  (fail))\n"),
    ]);
    let error = failure(&suss(root.path(), &["script.cljc"]));
    assert!(error.ends_with("src/app/uses.cljc:4:3: Compiled macro expansion failed during compiled macro invocation: boom (app.uses)\n"), "{error}");
}

#[test]
fn the_repl_locates_both_kinds_of_error() {
    use std::io::Write;
    let mut repl = Command::new(env!("CARGO_BIN_EXE_suss")).arg("repl")
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .spawn().unwrap();
    repl.stdin.take().unwrap().write_all(b"(defn a [x]\n  (/ x 0))\n(a 1)\n(+ 1\n  missing)\n(foo))\n\
        (try (throw :k) (catch :default _ 1))\n(do\n  (throw :k))\n(vec (partition-by odd? [1 \"x\"]))\n(foo").unwrap();
    let output = repl.wait_with_output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("Divide by zero\n  at user/a (line 2)\n"), "{errors}");
    assert!(errors.contains("Unresolved Runtime name missing (line 2, column 3)\n"), "{errors}");
    // A reader error is located in its own input, and a throw that was caught
    // earlier does not lend its place to a later one.
    assert!(errors.contains("Unexpected closing delimiter (line 1, column 6)\n"), "{errors}");
    assert!(errors.contains(": :k\n  at top level (line 2)\n"), "{errors}");
    assert!(errors.contains("Argument must be an integer: x\n  at top level (line 1)\n"), "{errors}");
    assert!(errors.ends_with("Unclosed collection; expected ) (line 1, column 1)\n"), "{errors}");
}

#[test]
fn caught_errors_print_as_exceptions() {
    let root = project(&[]);
    for (source, expected) in [
        ("(try (/ 1 0) (catch :default e [(str e) (type e)]))", "[\"Exception: Divide by zero\" Exception]"),
        ("(try (/ 1 0) (catch :default e (pr-str e)))",
            r##""#error {\n :cause \"Divide by zero\"\n :via\n [{:type Exception\n   :message \"Divide by zero\"}]\n :trace\n []}""##),
        ("[(str (Exception. \"a\")) (str (Exception.)) (str Exception)]", "[\"Exception: a\" \"Exception\" \"class Exception\"]"),
        ("[(str (ex-info \"a\" {:b 1})) (str (ex-info \"a\" {})) (str (ex-info nil {}))]",
            "[\"suss.core.ExceptionInfo: a {:b 1}\" \"suss.core.ExceptionInfo: a {}\" \"suss.core.ExceptionInfo {}\"]"),
    ] {
        let output = suss(root.path(), &["-Srepro", "-e", source]);
        assert_eq!(String::from_utf8_lossy(&output.stdout), format!("{expected}\n"), "{source}: {output:?}");
    }
}

#[test]
fn test_errors_report_the_message() {
    let root = project(&[("src/app/boom_test.cljc",
        "(ns app.boom-test (:require [clojure.test :refer [deftest is]]))\n(deftest boom (is (= 1 (/ 1 0))))\n")]);
    let output = suss(root.path(), &["-Srepro", "test"]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("ERROR in app.boom-test/boom") && text.contains(":cause \"Divide by zero\""), "{output:?}");
}

#[test]
fn excluded_names_suggest_an_alternative() {
    let root = project(&[]);
    for (source, advice) in [
        ("(time 1)", "name time. Suss leaves out time because a program has no clock of its own"),
        ("(locking 1 2)", "name locking. Suss leaves out locking"),
        ("(try 1 (catch ArithmeticException e 2))", "name ArithmeticException. Suss has no JVM exception classes. Use Exception"),
    ] {
        let error = failure(&suss(root.path(), &["-Srepro", "-e", source]));
        assert!(error.contains(advice), "{error}");
    }
}

#[test]
fn missing_clojure_libraries_suggest_an_alternative() {
    let root = project(&[]);
    for (namespace, advice) in [
        ("clojure.core.async", "No source for namespace clojure.core.async. Suss's channels and go blocks are in suss.core.async"),
        ("clojure.spec.alpha", "No source for namespace clojure.spec.alpha. Suss does not have clojure.spec yet"),
    ] {
        let error = failure(&suss(root.path(), &["-Srepro", "-e", &format!("(require '{namespace})")]));
        assert!(error.contains(advice), "{error}");
    }
}

/// A core function given the wrong kind of value names itself and the value's
/// type (#935).
#[test]
fn core_functions_name_the_operation_and_the_type() {
    let long = "java.lang.Long";
    let cases = [
        ("(doall (map inc 5))", format!("Don't know how to create ISeq from: {long}")),
        ("(first :a)", "Don't know how to create ISeq from: suss.core.Keyword".into()),
        ("(reduce + 5)", format!("Don't know how to create ISeq from: {long}")),
        ("(count 5)", format!("count not supported on this type: {long}")),
        ("(conj 5 1)", format!("conj not supported on this type: {long}")),
        ("(assoc 5 :a 1)", format!("assoc not supported on this type: {long}")),
        ("(dissoc [1] 0)", "dissoc not supported on this type: suss.core.PersistentVector".into()),
        ("(disj [1] 0)", "disj not supported on this type: suss.core.PersistentVector".into()),
        ("(nth {:a 1} 0)", "nth not supported on this type: suss.core.PersistentArrayMap".into()),
        ("(contains? 5 1)", format!("contains? not supported on this type: {long}")),
        ("(peek 5)", format!("peek not supported on this type: {long}")),
        ("(keys [1])", format!("key not supported on this type: {long}")),
        ("(vals [1])", format!("val not supported on this type: {long}")),
        ("(deref nil)", "deref not supported on this type: nil".into()),
        ("(swap! {} inc)", "swap! not supported on this type: suss.core.PersistentArrayMap".into()),
        ("(with-meta 5 {})", format!("with-meta not supported on this type: {long}")),
        ("(compare 1 :a)", format!("Cannot compare values: {long} and suss.core.Keyword")),
        ("(type inc)", "type not supported on this type: function".into()),
        ("(5 1)", format!("Not callable: {long}")),
        ("(nil 1)", "Not callable: nil".into()),
        ("(.nope \"s\")", "No field or method .nope on this type: java.lang.String".into()),
        ("(inc \"a\")", "inc requires number operands".into()),
        ("(instance? 5 1)", "instance? requires a type as its first operand".into()),
        ("(do (defprotocol P (m [x])) (m nil))", "No implementation of method: :m of protocol: #'user/P found for type: nil".into()),
        ("(slurp \"a.txt\")", "slurp cannot open \"a.txt\". Suss has no access to files by name. Use suss.io.wasi in a component that its host grants a directory".into()),
    ];
    let source: String = cases.iter()
        .map(|(source, _)| format!("(println (try {source} \"no error\" (catch :default e (ex-message e))))\n")).collect();
    let root = project(&[("cases.cljc", &source)]);
    let output = suss(root.path(), &["cases.cljc"]);
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    let messages: Vec<_> = text.lines().take(cases.len()).collect();
    assert_eq!(messages, cases.iter().map(|(_, message)| message.as_str()).collect::<Vec<_>>(), "{output:?}");
}

/// Printing an infinite sequence fills the heap. The REPL must then let go of
/// it, or every later input fails too (#944).
#[test]
fn the_repl_recovers_after_printing_an_infinite_sequence() {
    let root = project(&[]);
    let mut repl = Command::new(env!("CARGO_BIN_EXE_suss")).args(["-Srepro", "repl"]).current_dir(root.path())
        .env("SUSS_GC_INITIAL_MIB", "32").env("SUSS_GC_MAX_MIB", "64")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    repl.stdin.take().unwrap().write_all(b"(def kept 41)\n(iterate inc 1)\n*1\n(inc kept)\n(reduce + (range 100000))\n").unwrap();
    let output = repl.wait_with_output().unwrap();
    let (out, errors) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(out.ends_with("nil\n42\n4999950000\n"), "{}\n{errors}", &out[out.len().saturating_sub(200)..]);
    assert!(errors.contains("SUSS_GC_MAX_MIB"), "{errors}");
}
