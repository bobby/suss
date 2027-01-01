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
fn macros_name_the_type_of_a_result_that_is_not_code() {
    let root = project(&[]);
    for (value, message) in [
        ("(atom 1)", "A macro can't return a value of this type: suss.core.Atom"),
        ("[1 (transient [])]", "A macro can't return a value of this type: suss.core.TransientVector"),
        ("inc", "A macro can't return a value of this type: function"),
        ("(into-array [1])", "A macro can't return an array"),
        ("(list (char-array \"ab\"))", "A macro can't return an array"),
        ("(map (fn [_] (throw (ex-info \"lazy boom\" {}))) [1])", "lazy boom"),
        ("(rest (iterate (fn [_] (throw (ex-info \"iterate boom\" {}))) 1))", "iterate boom"),
    ] {
        let error = failure(&suss(root.path(), &["-Srepro", "-e", &format!("(do (defmacro m [] {value}) (m))")]));
        assert!(error.contains(message), "{value}: {error}");
    }
}

#[test]
fn excluded_names_suggest_an_alternative() {
    let root = project(&[]);
    for (source, advice) in [
        ("(time 1)", "name time. Suss leaves out time because a program has no clock of its own"),
        ("(locking 1 2)", "name locking. Suss leaves out locking"),
        ("(try 1 (catch ArithmeticException e 2))", "name ArithmeticException. Suss has no JVM exception classes. Use Exception"),
        ("(try 1 (catch java.io.IOException e 2))", "name java.io.IOException. Suss has no JVM exception classes. Use Exception"),
        ("(instance? clojure.lang.Keyword :a)", "Suss has no JVM class names. Use keyword? to test a value, or Keyword to extend a protocol"),
        ("(do (defprotocol P (p [x])) (extend-protocol P clojure.lang.IPersistentVector (p [x] x)))", "Use vector? to test a value, or PersistentVector, Subvec and MapEntry to"),
        ("(java.util.Date.)", "Suss has no JVM class names. Use inst?"),
        ("java.util.List", "Suss has no JVM class names. A .cljc file can have a :suss reader branch"),
        ("(do (defprotocol P (p [x])) (extend-type Object P (p [x] x)))", "A protocol can't be extended to Object in Suss. Use default"),
        ("(instance? Object 1)", "Use some? to test for a value other than nil"),
        ("(Math/sqrt 4)", "name Math/sqrt. Suss has no JVM static members. Use clojure.math/sqrt (require clojure.math)"),
        ("(System/currentTimeMillis)", "a program has no clock of its own"),
        ("(.indexOf \"abc\" \"c\")", "No field or method .indexOf on this type: java.lang.String. Use clojure.string/index-of"),
        ("(.toString \"abc\")", "No field or method .toString on this type: java.lang.String. Use str"),
        ("(.startsWith \"abc\" (throw (ex-info \"argument first\" {})))", "argument first"),
        ("(.getMessage (ex-info \"a\" {}))", "No field or method .getMessage on this type: suss.core.ExceptionInfo. Use ex-message"),
        ("(.toString 1)", "No field or method .toString on this type: java.lang.Long. Use str"),
        ("(try (/ 1 0) (catch Exception e (.getMessage e)))", "No field or method .getMessage on this type: Exception. Use ex-message"),
    ] {
        let error = failure(&suss(root.path(), &["-Srepro", "-e", source]));
        assert!(error.contains(advice), "{error}");
    }
    // A type's own methods work, and advice is only for the types it suits.
    let error = failure(&suss(root.path(), &["-Srepro", "-e",
        "(do (deftype Own [] Object (indexOf [_ x] x) (getMessage [_] 2)) (prn (.indexOf (Own.) 1) (.getMessage (Own.))) (.contains [1] 1))"]));
    assert!(error.contains("No field or method .contains on this type: suss.core.PersistentVector") && !error.contains("Use "), "{error}");
}

#[test]
fn missing_clojure_libraries_suggest_an_alternative() {
    let root = project(&[]);
    for (namespace, advice) in [
        ("clojure.core.async", "No source for namespace clojure.core.async. Suss's channels and go blocks are in suss.core.async"),
        ("clojure.spec.test.alpha", "No source for namespace clojure.spec.test.alpha. Suss has clojure.spec.alpha, but can't instrument or check functions"),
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
        ("(nth {:a 1} 0)", "nth not supported on this type: PersistentArrayMap".into()),
        ("(contains? 5 1)", format!("contains? not supported on this type: {long}")),
        ("(peek 5)", format!("peek not supported on this type: {long}")),
        ("(first (keys [1]))", format!("key not supported on this type: {long}")),
        ("(first (vals [1]))", format!("val not supported on this type: {long}")),
        ("(deref nil)", "deref not supported on this type: nil".into()),
        ("(swap! {} inc)", "swap! not supported on this type: suss.core.PersistentArrayMap".into()),
        ("(with-meta 5 {})", format!("with-meta not supported on this type: {long}")),
        ("(compare 1 :a)", format!("Cannot compare values: {long} and suss.core.Keyword")),
        ("(type inc)", "type not supported on this type: function".into()),
        ("(5 1)", format!("Not callable: {long}")),
        ("(nil 1)", "Not callable: nil".into()),
        ("(apply 5 [1])", format!("Not callable: {long}")),
        ("({} 1 2 3)", "Wrong number of args (3) passed to: suss.core.PersistentArrayMap".into()),
        ("(:a)", "Wrong number of args (0) passed to: suss.core.Keyword".into()),
        ("(do (deftype Fi [] IFn (-invoke [_ a] a)) ((Fi.) 1 2))", "Wrong number of args (2) passed to: user.Fi".into()),
        ("(compare 1 inc)", format!("Cannot compare values: {long} and function")),
        ("(sort [inc dec])", "Cannot compare values: function and function".into()),
        ("(compare (int-array 1) (int-array 1))", "Cannot compare values: [I and [I".into()),
        ("(compare true false)", "no error".into()),
        ("(disj! 5 1)", format!("disj! not supported on this type: {long}")),
        ("(subseq 5 > 1)", format!("subseq not supported on this type: {long}")),
        ("(.length (int-array 1))", "No field or method .length on this type: [I".into()),
        ("(.foo {} 1)", "No field or method .foo on this type: suss.core.PersistentArrayMap".into()),
        ("(.nope \"s\")", "No field or method .nope on this type: java.lang.String".into()),
        ("(inc \"a\")", "+ requires number operands".into()),
        ("(instance? 5 1)", "instance? requires a type as its first operand".into()),
        ("(instance? inc 1)", "instance? requires a type as its first operand".into()),
        ("(apply instance? [inc 1])", "instance? requires a type as its first operand".into()),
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

/// Evaluating or printing an infinite sequence fills the heap. The REPL must then let go of
/// it, or every later input fails too (#944).
#[test]
fn the_repl_recovers_after_an_infinite_sequence_fills_the_heap() {
    let source = "(def kept 41)\n(iterate inc 1)\n*1\n(inc kept)\n\
        (do (alter-var-root (var *print-length*) (constantly 2)) (iterate inc 1))\n(count *1)\n(inc kept)\n\
        (throw (ex-info \"x\" {:all (iterate inc 1)}))\n(alter-var-root (var *print-length*) (constantly nil))\n*e\n*e\n(reduce + (vec (range 100000)))\n";
    let root = project(&[]);
    let mut repl = Command::new(env!("CARGO_BIN_EXE_suss")).args(["-Srepro", "repl"]).current_dir(root.path())
        .env("SUSS_GC_INITIAL_MIB", "32").env("SUSS_GC_MAX_MIB", "64")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    repl.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
    let output = repl.wait_with_output().unwrap();
    let (out, errors) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(out.ends_with("nil\n42\n(1 2 ...)\n42\nnil\nnil\n4999950000\n"), "{}\n{errors}", &out[out.len().saturating_sub(200)..]);
    assert_eq!(errors.matches("SUSS_GC_MAX_MIB").count(), 3, "{errors}");
}

#[test]
fn nrepl_recovers_after_an_infinite_sequence_fills_the_heap() {
    let root = project(&[]);
    let mut server = Command::new(env!("CARGO_BIN_EXE_suss")).args(["-Srepro", "nrepl", "--port", "0"]).current_dir(root.path())
        .env("SUSS_GC_INITIAL_MIB", "32").env("SUSS_GC_MAX_MIB", "64")
        .stdout(Stdio::null()).spawn().unwrap();
    let started = std::time::Instant::now();
    let port = loop {
        match std::fs::read_to_string(root.path().join(".nrepl-port")) {
            Ok(port) if !port.is_empty() => break port,
            _ => assert!(started.elapsed().as_secs() < 300, "no server"),
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let mut socket = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(300))).unwrap();
    // Every request uses the server's one default session.
    for (code, expected) in [("(iterate inc 1)", "SUSS_GC_MAX_MIB"), ("(+ 1 2)", "5:value1:3")] {
        write!(socket, "d4:code{}:{code}2:op4:evale", code.len()).unwrap();
        let mut reply = String::new();
        while !reply.contains("6:status") {
            let mut bytes = [0; 4096];
            let count = std::io::Read::read(&mut socket, &mut bytes).unwrap();
            assert_ne!(count, 0, "{reply}");
            reply += &String::from_utf8_lossy(&bytes[..count]);
        }
        assert!(reply.contains(expected), "{code}: {reply}");
    }
    server.kill().unwrap();
    server.wait().unwrap();
}
