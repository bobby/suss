//! What the command line says about an uncaught exception or a compile error (#932).
use std::{path::Path, process::{Command, Output}};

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
        ("src/app/warn.cljc", "(ns app.warn)\n(defn -main [& _]\n  (binding [*out* *err*] (println \"warning\"))\n  (println \"result\"))\n"),
    ]);
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.fail"]);
    assert_eq!(failure(&output), "Uncaught exception in app.fail/-main: my message\n  {:id 7}\nCaused by: inner\n");
    assert_eq!(output.stdout, b"before\n");
    let output = suss(root.path(), &["-Srepro", "-M", "-m", "app.load"]);
    assert_eq!(failure(&output), "Uncaught exception while loading the program: Divide by zero\n");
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
}

#[test]
fn the_repl_locates_both_kinds_of_error() {
    use std::io::Write;
    let mut repl = Command::new(env!("CARGO_BIN_EXE_suss")).arg("repl")
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .spawn().unwrap();
    repl.stdin.take().unwrap().write_all(b"(defn a [x]\n  (/ x 0))\n(a 1)\n(+ 1\n  missing)\n").unwrap();
    let output = repl.wait_with_output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("Divide by zero\n  at user/a (line 2)\n"), "{errors}");
    assert!(errors.contains("Unresolved Runtime name missing (line 2, column 3)\n"), "{errors}");
}
