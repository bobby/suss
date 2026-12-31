//! `clojure.repl` at the prompt, in `-e` and in programs (#934).
use std::{io::Write, path::Path, process::{Command, Stdio}};

/// Standard output, with standard error after it.
fn run(root: &Path, args: &[&str], input: &str) -> (String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root).arg("-Srepro").args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
}
fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("src/app")).unwrap();
    std::fs::write(root.path().join("deps.edn"), "{:paths [\"src\"]}").unwrap();
    std::fs::write(root.path().join("src/app/tools.cljc"),
        "(ns app.tools)\n(defn sprocket \"Makes a sprocket.\" [x] x)\n(defn- hidden [] 1)\n(def ^:private secret 2)\n(def ^{:private true} third 3)\n(def shown 4)\n").unwrap();
    root
}

#[test]
fn the_prompt_answers_helpers_from_source_files() {
    let root = project();
    let (output, errors) = run(root.path(), &["repl"], "(dir app.tools)
(find-doc \"Makes a sprocket\")
(apropos \"secret\")
(defn typed \"Typed here.\" [x] x)
(doc typed)
(source typed)
(require '[clojure.repl :as r :refer [doc]] '[app.tools :as tools])
(r/dir tools)
(doc tools/sprocket)
(when true (doc typed))
(do (defrecord Gear [x]) (declare later))
(dir user)
(count (r/apropos \"*print\"))
(r/apropos 'sprocke)
(def doc 7)
doc
");
    assert!(output.starts_with("shown\nsprocket\nnil\napp.tools/sprocket ("), "{output}");
    assert_eq!(output.matches("shown\nsprocket\nnil\n").count(), 2, "{output}");
    assert_eq!(output.matches("[x]\nMakes a sprocket.\nnil\n").count(), 2, "{output}");
    assert_eq!(output.matches("-------------------------\nuser/typed\n([x])\n  Typed here.\nnil\n").count(), 2, "{output}");
    assert!(!output.contains("secret") && output.ends_with("7\n"), "{output}");
    assert!(output.contains("->Gear\nGear\nlater\nmap->Gear\n") && output.contains("\n(app.tools/sprocket)\n"), "{output}");
    assert!(errors.contains("no source for user/typed") && errors.lines().count() == 1, "{errors}");
}

#[test]
fn the_last_exception_prints() {
    let root = project();
    let (output, errors) = run(root.path(), &["repl"],
        "((fn [x] x) 1 2)\n*e\n(try (nil 1) (catch Exception e [(str e) (type e)]))\n(/ 1 0)\n*e\n(throw (ex-info \"outer\" {:a 1} (ex-info \"inner\" {:b 2})))\n(pst)\n(clojure.repl/pst *e)\n");
    assert!(output.starts_with("#error {\n :cause \"Wrong number of args (2) passed to: fn\"\n"), "{output}");
    assert!(output.contains("[\"Exception: Not callable: nil\" Exception]\n#error {\n :cause \"Divide by zero\"\n"), "{output}");
    let inner = "ExceptionInfo inner {:b 2}\n";
    assert!(errors.ends_with(&format!("{inner}ExceptionInfo outer {{:a 1}}\nCaused by:\n{inner}")), "{errors}");
}

#[test]
fn expressions_and_programs_use_loaded_vars() {
    let root = project();
    let (output, errors) = run(root.path(), &["-e", "(doc map)"], "");
    assert!(output.starts_with("suss.core/map ("), "{output}{errors}");
    // A lone search reads the sources, so it fits the default limits.
    for (search, found) in [("(apropos \"sproc\")", "app.tools/sprocket\nnil\n"), ("(find-doc \"Makes a sprocket\")", "Makes a sprocket.")] {
        let (output, errors) = run(root.path(), &["-e", search], "");
        assert!(output.contains(found), "{output}{errors}");
    }
    let (_, errors) = run(root.path(), &["-e", "(doc when)"], "");
    assert!(errors.contains("built into the compiler"), "{errors}");
    let search = "(require '[clojure.repl :as r] 'app.tools)\n(r/dir app.tools)\n(println (r/apropos \"sproc\") (r/apropos #\"^sproc\"))\n(r/find-doc \"Makes a\")";
    let (output, errors) = run(root.path(), &["-e", search, "--fuel", "100000000000"], "");
    assert!(output.starts_with("shown\nsprocket\n(app.tools/sprocket) (app.tools/sprocket)\n-------------------------\napp.tools/sprocket\n([x])\n  Makes a sprocket.\n"), "{output}{errors}");
    // A component has no list of its namespaces.
    std::fs::write(root.path().join("src/app/main.cljc"),
        "(ns app.main (:require [clojure.repl :as r] [app.tools :as tools]))\n(defn -main [& _]\n  (r/doc tools/sprocket)\n  (r/pst (Exception. \"caught\")))\n").unwrap();
    let (output, errors) = run(root.path(), &["-M", "-m", "app.main"], "");
    assert_eq!((&*output, &*errors), ("-------------------------\napp.tools/sprocket\n([x])\n  Makes a sprocket.\n", "Exception caught\n"));
}

/// A macro prints where the input that expands it prints (#964).
#[test]
fn macros_print_when_they_are_expanded() {
    let root = project();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("src/app/loud.cljc", "(ns app.loud (:require [clojure.pprint :refer [pprint]]))
(defn note [x] (println \"helper\" x) x)
(defmacro loud [x] (print \"p\") (pr \"q\") (prn :r) (pprint {:a 1}) (binding [*out* *err*] (println \"error\")) (note x))");
    write("app.cljc", "(ns app (:require [app.loud :refer [loud]]))\n(defn -main [] (println \"run\" (loud 5)))\n(-main)");
    let printed = "p\"q\":r\n{:a 1}\nhelper 5\n";
    let (output, errors) = run(root.path(), &["app.cljc"], "");
    assert_eq!((output.as_str(), errors.as_str()), (format!("{printed}run 5\nnil\n").as_str(), "error\n"));
    // Macros evaluate what they use of the program again, without its output.
    write("src/app/noisy.cljc", "(ns app.noisy) (println \"loading\") (def one (do (println \"one\") 1)) (defn same [x] x) (defmacro nm [x] [one (same x)])");
    write("twice.cljc", "(ns twice (:require [app.noisy :as n]))\n(def two (do (println \"two\") 2))\n(defmacro am [] (println \"am\") [two (n/same 2)])\n[(n/nm 1) (am)]");
    assert_eq!(run(root.path(), &["twice.cljc"], ""), ("am\nloading\none\ntwo\n[[1 1] [2 2]]\n".into(), "".into()));
    // A build's own output can be piped.
    let (output, errors) = run(root.path(), &["compile", "app.cljc", "--main", "app", "-o", "app.wasm"], "");
    assert!(output.starts_with("Compiled"), "{output}{errors}");
    assert_eq!(errors, "p\"q\":r\n{:a 1}\nerror\nhelper 5\n");
    let macros = "(defmacro m [] (println \"expanding\") 1)\n";
    let (output, errors) = run(root.path(), &["repl"], &format!("{macros}(m)\n(with-out-str (m))\n(eval '(m))\n:reset\n{macros}(m)\n"));
    assert_eq!((output.as_str(), errors.as_str()),
        ("#'user/m\nexpanding\n1\nexpanding\n\"\"\nexpanding\n1\nnil\n#'user/m\nexpanding\n1\n", ""));
    for input in ["(read-line)", "(read)"] {
        let (output, errors) = run(root.path(), &["-e", &format!("(defmacro m [] {input}) (m)")], "typed\n");
        assert!(output.is_empty() && errors.contains("No input stream is installed"), "{output}{errors}");
    }
}
