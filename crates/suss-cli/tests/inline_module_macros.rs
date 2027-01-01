//! Source namespaces must prepare local transformers in the compiled Macro phase.
use suss_cli::{portable_macros::CompiledMacros, portable_session::{Session, SessionOptions}};
use suss_compile::portable::resolve::Phase;
use suss_test_support::portable_decode;
use portable_decode::{Decoder, Observation};

fn value(session: &mut Session, macros: &mut CompiledMacros, source: &str) -> String {
    let value = session.eval_with_macros(source, macros).unwrap();
    suss_cli::portable_repl::NativeDisplay::default().display(session, &value).unwrap()
}

#[test]
fn source_namespace_local_macros_use_phase_imports_and_expand_following_forms() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("local")).unwrap();
    std::fs::write(root.path().join("local/reader.sus"), r##"(ns local.reader
  (:require [clojure.edn :as edn]))
(defmacro data [text] (list 'quote (edn/read-string text)))
(defmacro wrapped [text] `(vector (data ~text) :ok))
(def answer (wrapped "[1.25M #uuid \"1-2-3-4-5\"]"))
"##).unwrap();
    for phase in [Phase::Runtime, Phase::Macro] {
        let options = SessionOptions {
            source_paths: vec![root.path().to_owned()],
            ..SessionOptions::default()
        };
        let mut session = match phase {
            Phase::Runtime => Session::new_repl_with_options(options),
            Phase::Macro => Session::new_macro_with_options(options),
        }.unwrap();
        let mut decoder = Decoder::capture(&mut session, 20_000).unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        session.load_namespace_with_macros("local.reader", &mut macros).unwrap();
        assert_eq!(session.current_namespace(), "user");
        let value = session.eval("local.reader/answer").unwrap();
        session.collect().unwrap();
        assert_eq!(decoder.decode_session(&mut session, &value).unwrap(), Observation::Vector(vec![
            Observation::Vector(vec![
                Observation::Decimal { unscaled: "125".into(), scale: 2 },
                Observation::Uuid { most: 0x100020003, least: 0x4000000000005 },
            ]),
            Observation::Keyword(None, "ok".encode_utf16().collect()),
        ]), "{phase:?}");
    }
}

#[test]
fn source_namespace_macro_replacements_roll_back_after_failed_reload_and_recover() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("app.sus");
    std::fs::write(&file, "(ns app) (defmacro answer [] 17) (def value (answer))").unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    session.load_namespace_with_macros("app", &mut macros).unwrap();
    assert_eq!(value(&mut session, &mut macros, "[app/value (app/answer)]"), "[17 17]");
    std::fs::write(&file, "(ns app) (defmacro answer [] 99) (def value (answer)) unresolved").unwrap();
    let failure = session.reload_namespace_with_macros("app", false, &mut macros).unwrap_err();
    assert!(failure.to_string().contains("unresolved"), "{failure}");
    session.collect().unwrap();
    assert_eq!(session.current_namespace(), "user");
    assert_eq!(value(&mut session, &mut macros, "[app/value (app/answer)]"), "[17 17]");
    std::fs::write(&file, "(ns app) (defmacro answer [] 23) (def value (answer))").unwrap();
    session.reload_namespace_with_macros("app", false, &mut macros).unwrap();
    assert_eq!(value(&mut session, &mut macros, "[app/value (app/answer)]"), "[23 23]");
}

#[test]
fn source_namespace_macros_do_not_leak_from_a_later_script_compile_failure() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("app.sus"), "(ns app) (defmacro answer [] 17) (def value (answer))").unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    let failure = suss_cli::portable_repl::evaluate_script_compiled(&mut session, &mut macros,
        "(ns caller (:require [app])) unresolved", None).unwrap_err();
    assert!(failure.to_string().contains("unresolved"), "{failure}");
    assert!(session.eval_with_macros("app/value", &mut macros).is_err());
    assert!(session.eval_with_macros("(app/answer)", &mut macros).is_err());
    assert_eq!(session.current_namespace(), "user");
    session.load_namespace_with_macros("app", &mut macros).unwrap();
    assert_eq!(value(&mut session, &mut macros, "[app/value (app/answer)]"), "[17 17]");
}

#[test]
fn source_script_local_macros_keep_each_namespace_import_scope() {
    let mut session = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    let result = suss_cli::portable_repl::evaluate_script_compiled(&mut session, &mut macros, r#"
(ns first (:require [clojure.edn :as edn]))
(defmacro data [text] (list 'quote (edn/read-string text)))
(def answer (data "1.25M"))
(ns second (:require [clojure.edn :as other]))
(defmacro data [text] (list 'quote (other/read-string text)))
(def answer (data "[7]"))
[first/answer second/answer]
"#, None).unwrap();
    assert_eq!(result, "[1.25M [7]]");
    assert_eq!(session.current_namespace(), "second");
}

#[test]
fn namespace_local_macros_preserve_successfully_loaded_macro_dependencies() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("tools.sus"),
        "(ns tools) (def effects (atom 0)) (swap! effects inc) (defmacro imported [] @effects)").unwrap();
    let file = root.path().join("app.sus");
    let prefix = "(ns app (:require-macros [tools :refer [imported]])) (defmacro answer [] (imported)) (def value (answer))";
    std::fs::write(&file, format!("{prefix} unresolved")).unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    assert!(session.load_namespace_with_macros("app", &mut macros).is_err());
    assert!(session.eval_with_macros("(app/answer)", &mut macros).is_err());
    assert_eq!(value(&mut session, &mut macros, "(tools/imported)"), "1");
    std::fs::write(&file, prefix).unwrap();
    session.load_namespace_with_macros("app", &mut macros).unwrap();
    assert_eq!(value(&mut session, &mut macros, "[app/value (app/answer) (tools/imported)]"), "[1 1 1]");
}

#[test]
fn partial_macro_import_failure_recovers_source_identities_and_emission_reuse() {
    use suss_compile::portable::ExpansionHost;
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("ledger.sus"),
        "(ns ledger) (def effects (atom []))").unwrap();
    let first = root.path().join("a.sus");
    std::fs::write(&first,
        "(ns a (:require [ledger])) (swap! ledger/effects conj :a) (def value (fn [] (count @ledger/effects)))").unwrap();
    let later = root.path().join("b.sus");
    std::fs::write(&later,
        "(ns b (:require [a])) (throw (suss.bootstrap/error \"later initializer failed\")) (def value (fn [] (a/value)))").unwrap();
    std::fs::write(root.path().join("app.sus"),
        "(ns app (:require [b])) (defmacro result [] (b/value)) (def value (result))").unwrap();
    // Observe A's original identity from a successful, independent source
    // load; a repair must retain this identity even after A's file changes.
    std::fs::write(root.path().join("identity_probe.sus"),
        "(ns identity-probe (:require [a])) (defmacro result [] (a/value)) (def value (result))").unwrap();
    let original_a_identity = {
        let mut witness = Session::new_repl_with_options(SessionOptions {
            source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
        }).unwrap();
        let mut witness_macros = CompiledMacros::new().unwrap();
        witness.load_namespace_with_macros("identity-probe", &mut witness_macros).unwrap();
        witness_macros.artifact_dependencies().unwrap().into_iter()
            .find(|(name, _)| name == "module:a").unwrap().1
    };
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    // Runtime initializes A first. Preparing app then initializes A in the
    // isolated Macro Store before B throws; neither phase may replay A.
    session.load_namespace_with_macros("a", &mut macros).unwrap();
    assert!(session.load_namespace_with_macros("app", &mut macros).is_err());
    assert!(macros.artifact_dependencies().is_none(), "B is still incomplete");
    assert_eq!(session.current_namespace(), "user");
    std::fs::write(&first,
        "(ns a) (throw (suss.bootstrap/error \"successful dependency was replayed\"))").unwrap();
    std::fs::write(&later,
        "(ns b (:require [a])) (def value (fn [] (a/value)))").unwrap();
    session.load_namespace_with_macros("app", &mut macros).unwrap();
    assert_eq!(value(&mut session, &mut macros,
        "[app/value (app/result) (count @ledger/effects)]"), "[1 1 1]");
    let dependencies = macros.artifact_dependencies()
        .expect("all successfully initialized source identities must recover after retry");
    for name in ["module:ledger", "module:a", "module:b"] {
        assert!(dependencies.iter().any(|(actual, identity)| actual == name && identity.len() == 64),
            "missing initialized dependency {name}: {dependencies:?}");
    }
    assert_eq!(dependencies.iter().find(|(name, _)| name == "module:a").unwrap().1,
        original_a_identity, "retain the initialized source, not A's changed file");
    assert_eq!(value(&mut session, &mut macros, "(app/result)"), "1");
    let before = macros.artifact_cache_stats();
    assert_eq!(value(&mut session, &mut macros, "(app/result)"), "1");
    let after = macros.artifact_cache_stats();
    assert!(after.hits > before.hits, "eligible emission must regain cache hits");
    assert_eq!(after.bypasses, before.bypasses);
}

#[test]
fn source_namespace_local_macros_execute_in_actual_aot_with_original_positions() {
    use std::process::Command;
    let root = tempfile::tempdir().unwrap();
    // macOS's temporary folder is a symbolic link.
    let file = root.path().canonicalize().unwrap().join("app.sus");
    let wit = root.path().join("probe.wit");
    let wasm = root.path().join("probe.wasm");
    std::fs::write(root.path().join("tools.sus"), "(ns tools) (defmacro same [x] x)").unwrap();
    std::fs::write(root.path().join("state.sus"), "(ns state) (def effects (atom 0))").unwrap();
    let source = concat!(
        "(ns app (:require [clojure.edn :as edn] [state]) (:require-macros [tools :refer [same]]))\n",
        "(swap! state/effects inc)\n",
        "(defmacro data [text] (same (list 'quote (edn/read-string text))))\n",
        "(defmacro where [] (list 'quote [(get (meta &form) :line) (get (meta &form) :column) (get (meta &form) :file)]))\n",
        "(def table {:a 40}) (defn- pick [k] (get table k)) (defmacro picked [k] (pick k))\n",
        "(def location (where))\n",
        r##"(def result (data "[1.25M #uuid \"1-2-3-4-5\"]"))
"##,
    );
    // Write first so the exact filename asserted by guest data is canonical.
    std::fs::write(&file, source).unwrap();
    let path = "\"app.sus\""; // relative to the source directory, as in Clojure
    let check = format!(r#"(def check (fn [unused] (if (and
      (= result [1.25M #uuid "1-2-3-4-5"])
      (= @state/effects 1) (= location [6 15 {path}]) (= (picked :a) 40)) 1 0)))"#);
    std::fs::write(&file, format!("{source}{check}\n")).unwrap();
    std::fs::write(&wit, "package test:inline; world w { export check: func(unused: u32) -> u32; }").unwrap();
    let compiled = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path())
        .args(["--no-cache", "compile", "--compile-fuel", "30000000"]).arg(&file).args(["--src"]).arg(root.path())
        .args(["-w"]).arg(&wit).args(["--export", "check=app/check", "-o"]).arg(&wasm)
        .output().unwrap();
    assert!(compiled.status.success(), "{compiled:?}");
    let executed = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path())
        .args(["--no-cache", "run"]).arg(&wasm).args(["--invoke", "check", "0"]).output().unwrap();
    assert!(executed.status.success(), "{executed:?}");
    assert_eq!(String::from_utf8(executed.stdout).unwrap(), "1\n");
}

/// Referring to a namespace's names works for its functions and its own
/// macros, in each spelling that Clojure and ClojureScript sources use (#949).
#[test]
fn namespaces_refer_the_public_functions_and_macros_of_another() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("lib.cljc"), r#"(ns lib (:require-macros [lib :as self]))
(def one 1)
(defn first [x] [:lib x])
(defn- hidden [x] x)
(defmacro twice [x] `(hidden* (+ ~x ~x)))
(defn hidden* [x] x)
(defmacro ^:private secret [] 1)
(def level (self/twice (secret)))
"#).unwrap();
    for (declaration, expression, expected) in [
        ("(:use lib)", "[one (first 5) (twice one) level]", "[1 [:lib 5] 2 2]"),
        ("(:require [lib :as l :refer :all :rename {one uno, twice dbl}])", "[uno (dbl 4) (l/twice 3)]", "[1 8 6]"),
        ("(:use [lib :rename {first head}])", "[(head 5) (first [1 2])]", "[[:lib 5] 1]"),
        ("(:require [lib :refer [twice]])", "[(twice 4) (first [1 2])]", "[8 1]"),
        ("(:require [lib :include-macros true :refer [one] :refer-macros [twice]])", "(twice one)", "2"),
        // Private names stay free for the namespace's own use.
        ("(:use lib)", "(do (defn hidden [] 7) (defn secret [] 8) [(hidden) (secret)])", "[7 8]"),
        // A bundled library whose macros have their own source.
        ("(:require [suss.async :as s] [suss.core.async :as a :refer [go chan <! >!]])",
            "(let [c (chan 1)] [(some? (go (>! c (<! c)))) (some? (a/go 1)) (some? (s/future 1)) (a/offer! c 1)])", "[true true true true]"),
        ("(:refer-clojure :exclude [map into reduce merge]) (:require [suss.core.async :refer :all])", "(some? (go (<! (chan))))", "true"),
    ] {
        let mut session = Session::new_repl_with_options(SessionOptions {
            source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
        }).unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        session.eval_with_macros(&format!("(ns app {declaration})"), &mut macros).unwrap();
        assert_eq!(value(&mut session, &mut macros, expression), expected, "{declaration}");
    }
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    value(&mut session, &mut macros, "(require '[lib :refer :all])");
    assert_eq!(value(&mut session, &mut macros, "[(first 1) (twice 2)]"), "[[:lib 1] 4]");
    for (source, message) in [
        ("(hidden 1)", "Unresolved Runtime name hidden"),
        ("(secret)", "Unresolved Runtime name secret"),
        ("(require '[lib :refer :some])", "Expected namespace symbol sequence"),
        ("(require '[lib :refer :all :rename {absent x}])", "Renamed name must be referred"),
        ("(require '[lib :refer [absent]])", "absent"),
    ] {
        let error = session.eval_with_macros(source, &mut macros).unwrap_err().to_string();
        assert!(error.contains(message), "{source}: {error}");
    }
}

/// A macro uses what its namespace defined before it, as in Clojure (#962).
#[test]
fn macros_use_their_namespaces_definitions_as_on_the_jvm() {
    #[path = "support/jvm_oracle.rs"]
    mod jvm_oracle;
    let mut session = Session::new_repl().unwrap();
    session.set_operation_fuel(200_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    macros.set_operation_fuel(200_000_000);
    suss_cli::portable_repl::evaluate_script_compiled(&mut session, &mut macros,
        include_str!("../../../tests/oracle/preludes/macro-helpers.cljc"), None).unwrap();
    let (failures, _) = jvm_oracle::differences(
        include_str!("../../../tests/oracle/macro-helpers-cases.json"), &mut session, &mut macros);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The forms of a top-level `do` and of a macro's expansion are top-level
/// forms, as in Clojure (#960).
#[test]
fn a_top_level_do_evaluates_its_forms_in_turn_as_on_the_jvm() {
    script_matches_jvm(include_str!("../../../tests/oracle/preludes/top-level-do.cljc"),
        include_str!("../../../tests/oracle/top-level-do-cases.json"));
}

#[test]
fn syntax_quote_names_types_in_full_as_on_the_jvm() {
    script_matches_jvm(include_str!("../../../tests/oracle/preludes/quoted-types.cljc"),
        include_str!("../../../tests/oracle/quoted-type-cases.json"));
}

/// Evaluate a corpus's prelude as a script, whose macros belong to its
/// namespaces, and then its cases.
fn script_matches_jvm(prelude: &str, corpus: &str) {
    #[path = "support/jvm_oracle.rs"]
    mod jvm_oracle;
    let mut session = Session::new_repl().unwrap();
    session.set_operation_fuel(2_000_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    macros.set_operation_fuel(2_000_000_000);
    suss_cli::portable_repl::evaluate_script_compiled(&mut session, &mut macros, prelude, None).unwrap();
    let (failures, _) = jvm_oracle::differences(corpus, &mut session, &mut macros);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn clojure_spec_matches_jvm_clojure() {
    script_matches_jvm(include_str!("../../../tests/oracle/preludes/spec.cljc"), include_str!("../../../tests/oracle/spec-cases.json"));
}

/// Specs that exist keep working, in programs and in macros.
#[test]
fn reloading_clojure_spec_keeps_the_registry() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("lib.cljc"), "(ns lib (:require [clojure.spec.alpha :as s])) (s/def ::q string?)").unwrap();
    let mut session = Session::new_repl_with_options(suss_compile::portable_session::SessionOptions {
        source_paths: vec![root.path().to_owned()], ..Default::default() }).unwrap();
    session.set_operation_fuel(2_000_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    macros.set_operation_fuel(2_000_000_000);
    for source in ["(require '[clojure.spec.alpha :as s] 'lib)", "(s/def ::p int?)", "(defmacro v [x] (s/valid? ::p x))"] {
        enter(&mut session, &mut macros, source);
    }
    for reload in ["(require '[clojure.spec.alpha :as s] :reload)", "(require 'lib :reload-all)"] {
        enter(&mut session, &mut macros, reload);
        assert_eq!(enter(&mut session, &mut macros, "[(v 1) (v :a) (s/valid? ::p 1) (s/valid? :lib/q 1)]"), "[true false true false]", "{reload}");
    }
}

/// A macro checks its arguments with specs of its own library, in a script and
/// in a build. Suss has no generators.
#[test]
fn macros_use_specs_of_their_own_library_in_files_and_builds() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("deps.edn", "{:paths [\".\"]}");
    write("lib.cljc", "(ns lib (:require [clojure.spec.alpha :as s]))
        (defmacro pairs [bindings & body] (let [parsed (s/conform ::bindings bindings)]
          (if (s/invalid? parsed) (throw (ex-info (s/explain-str ::bindings bindings) {}))
            `(let [~@(mapcat (juxt :name :value) parsed)] ~@body))))
        (s/def ::bindings (s/and vector? (s/* (s/cat :name simple-symbol? :value any?)))) (s/def ::port (s/int-in 1 65536))");
    write("app.cljc", "(ns app (:require [lib :as l] [clojure.spec.alpha :as s])) (s/def ::even (s/and ::l/port even?))
        (defn -main [] (println (l/pairs [a 1 b (+ a 1)] [a b]) (s/valid? ::even 80) (s/explain-str ::even 0)))");
    write("wrong.cljc", "(require '[lib :as l]) (l/pairs [:a 1] 2)");
    write("generate.cljc", "(require '[clojure.spec.alpha :as s]) (s/exercise int?)");
    let run = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).args(args).output().unwrap();
    let compiled = run(&["compile", "app.cljc", "--main", "app", "--src", ".", "-o", "app.wasm"]);
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run(&["run", "app.wasm"]);
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "[1 2] true 0 - failed: (int-in-range? 1 65536 %) spec: :lib/port\n\n",
        "{}", String::from_utf8_lossy(&output.stderr));
    for (file, message) in [("wrong.cljc", ":a - failed: simple-symbol? in: [0] at: [:name] spec: :lib/bindings"), ("generate.cljc", "it does not have test.check")] {
        let output = run(&[file]);
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(message), "{error}");
    }
}

/// Syntax quote names core as Clojure does, in programs and in macros.
#[test]
fn syntax_quote_names_clojure_core_in_files_and_builds() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("deps.edn", "{:paths [\".\"]}");
    write("lib.cljc", "(ns lib) (defmacro core-name [] (str `inc)) (defmacro same? [x] (= `inc x)) (defmacro add [x] `(-> ~x inc (+ 1)))");
    write("app.cljc", "(ns app (:require [lib])) (defn -main [] (println `inc (= `inc 'clojure.core/inc) (lib/core-name) (lib/same? clojure.core/inc)
        (lib/add 1) (cljs.core/inc 1))
        (println (second (read-string \"`inc\")) (namespace (second (read-string \"`unknown\"))) (namespace (read-string \"::a\"))))");
    write("script.cljc", "(require 'app) (app/-main)");
    // A compiled program runs in the core namespace, as on the JVM, and a script in user.
    let printed = |namespace: &str| format!("clojure.core/inc true clojure.core/inc true 3 2\nclojure.core/inc {namespace} {namespace}\n");
    for (args, printed) in [
        (&["script.cljc"][..], printed("user") + "nil\n"),
        (&["compile", "app.cljc", "--main", "app", "--src", ".", "-o", "app.wasm"], String::new()),
        (&["run", "app.wasm"], printed("clojure.core")),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        if args[0] != "compile" { assert_eq!(String::from_utf8(output.stdout).unwrap(), printed, "{args:?}"); }
    }
}

/// JVM Clojure rejects this template.
#[test]
fn a_template_can_define_a_type_again() {
    let mut session = Session::new_repl().unwrap();
    session.set_operation_fuel(200_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    macros.set_operation_fuel(200_000_000);
    for source in ["(deftype Inner [v])", "(defmacro wrap [] `(do (deftype Inner [v# w#]) (Inner. 1 2)))", "(wrap)", "(wrap)"] {
        enter(&mut session, &mut macros, source);
    }
    assert_eq!(enter(&mut session, &mut macros, "[(= user.Inner Inner) (instance? user.Inner (->Inner 1 2))]"), "[true true]");
}

#[test]
fn macros_construct_types_of_their_own_namespace_in_files_and_builds() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("deps.edn", "{:paths [\".\"]}");
    write("shapes.cljc", "(ns shapes) (defrecord Point [x]) (deftype Pair [left right])
        (defmacro point [x] `(Point. ~x)) (defmacro right [x] `(.-right (new Pair 0 ~x))) (defmacro point? [x] `(instance? Point ~x))");
    write("app.cljc", "(ns app (:require [shapes :as s])) (defprotocol Area (area [x])) (extend-type shapes.Point Area (area [p] (:x p)))
        (println (s/right 5)) (defn -main [] (println (area (s/point 7)) (s/right 8) (s/point? (shapes.Point. 1)) (s/point? 1)))");
    for (args, printed) in [
        (&["app.cljc"][..], "5\n#'app/-main\n"),
        (&["compile", "app.cljc", "--main", "app", "--src", ".", "-o", "app.wasm"], ""),
        (&["run", "app.wasm"], "5\n7 8 true false\n"),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        if args[0] != "compile" { assert_eq!(String::from_utf8(output.stdout).unwrap(), printed, "{args:?}"); }
    }
}

#[test]
fn a_top_level_do_works_in_the_repl_and_in_builds() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("lib.cljc", "(ns lib) (do (defn- twice [x] (* 2 x)) (defmacro doubled [x] (twice x)))
        (defmacro constant [name value] `(defmacro ~name [] ~value)) (constant three 3) (def six (doubled 3))");
    // Macros that load a whole library run every form of its expansions once.
    write("effects.cljc", "(ns effects) (def log (atom []))
        (defmacro noted [name] `(do (defmacro ~name [] 1) (swap! log conj 1) (def ~'z 1))) (noted foo)
        (defmacro only-noted [] `(do (swap! log conj 2) (def ~'zz 1))) (only-noted)
        (do (swap! log conj 3) (defmacro read-log [] @log))");
    write("late.cljc", "(ns late) (do (def a 1) (require 'lib))");
    let options = SessionOptions { source_paths: vec![root.path().to_owned()], ..SessionOptions::default() };
    let mut session = Session::new_repl_with_options(options).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    for (source, expected) in [
        ("(do (defmacro one [] 1) (one))", "1"),
        ("(do (one) (defmacro two [] 2))", "#'user/two"),
        // Several forms in one input.
        ("(defmacro three [] 3) [(one) (two) (three)]", "[1 2 3]"),
        ("(do (require '[lib :as l]) [(l/doubled 4) (l/three) l/six])", "[8 3 6]"),
        ("(do (ns made) (def x 1) (do (in-ns 'user) (def y made/x)) [y (str *ns*)])", "[1 \"user\"]"),
        ("(ns uses-effects (:require [effects :as e]))", "nil"),
        ("(defmacro logged [] [@e/log e/z e/zz]) [(logged) (e/read-log)]", "[[[1 2 3] 1 1] [1 2 3]]"),
        // A function of that name is not Clojure's.
        ("(ns own (:refer-clojure :exclude [require]))", "nil"),
        ("(defn require [x] [:own x])", "#'own/require"),
        ("(do (def z 1) (require z))", "[:own 1]"),
        ("(ns user)", "nil"),
    ] {
        assert_eq!(enter(&mut session, &mut macros, source), expected, "{source}");
    }
    // Macros stop where a failed input did.
    for source in ["(def seen (atom []))", "(def at 0)", "(defmacro look [] [at @seen])",
        "(defmacro move-to [n] `(do (def ~'at ~n) (when (= ~n 2) (throw (ex-info \"stop\" {}))) (swap! seen conj ~n)))", "(move-to 1)"] {
        enter(&mut session, &mut macros, source);
    }
    assert!(suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, "(move-to 2)").is_err());
    assert_eq!(enter(&mut session, &mut macros, "[(look) at @seen]"), "[[2 [1]] 2 [1]]");
    enter(&mut session, &mut macros, "(move-to 3)");
    assert_eq!(enter(&mut session, &mut macros, "[(look) at @seen]"), "[[3 [1 3]] 3 [1 3]]");
    // Also when it defines a name or a method again later.
    enter(&mut session, &mut macros, "(defmulti size :k)");
    for (source, seen) in [
        ("(do (def at 4) (swap! seen conj 4) (/ 1 0) (def at 5) (swap! seen conj 5))", "[[4 [1 3 4]] 4 [1 3 4]]"),
        ("(do (defmethod size :a [_] 7) (/ 1 0) (defmethod size :a [_] 8))", "[[4 [1 3 4]] 4 [1 3 4]]"),
        ("(do (def fresh 1) (/ 1 0) (def fresh 2))", "[[4 [1 3 4]] 4 [1 3 4]]"),
    ] {
        assert!(suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source).is_err());
        assert_eq!(enter(&mut session, &mut macros, "[(look) at @seen]"), seen, "{source}");
    }
    enter(&mut session, &mut macros, "(defmacro again [] [fresh (size {:k :a})])");
    assert_eq!(enter(&mut session, &mut macros, "[(again) fresh (size {:k :a})]"), "[[1 7] 1 7]");
    // Later forms aren't evaluated, and their macros don't stay.
    for (source, message) in [
        ("(do (defmacro gone [] 1) (require 'missing.library) (gone))", "missing.library"),
        ("(do (defmacro gone [] 1) (unknown-name))", "unknown-name"),
        ("(gone)", "gone"),
        // A library declares what it needs in its `ns` form.
        ("(do (clojure.core/require 'late))", "require"),
    ] {
        let error = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source).err()
            .unwrap_or_else(|| panic!("{source} did not fail")).to_string();
        assert!(error.contains(message), "{source}: {error}");
    }
    write("app.cljc", "(ns app) (do (require '[clojure.string :as s]) (require '[lib :as l]))
        (defmacro use-as [name alias] `(require '[~name :as ~alias])) (use-as clojure.set sets)
        (do (defmacro loud [x] (s/upper-case x)) (def hi (loud \"hi\")))
        (defn -main [] (println hi (s/upper-case \"x\") l/six (l/three) (sets/union #{1} #{1})))");
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["compile", "app.cljc", "--main", "app", "--src", ".", "-o", "app.wasm"]);
    assert_eq!(run(&["run", "app.wasm"]), "HI X 6 3 #{1}\n");
}

/// A library can keep its tests beside its functions (#985).
#[test]
fn macros_use_libraries_that_contain_tests() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("lib.cljc"), "(ns lib (:require [clojure.test :as t :refer [are deftest deftest- is testing use-fixtures with-test]]))
        (def runs (atom 0))
        (use-fixtures :each (fn [test] (swap! runs inc) (test)))
        (defn helper [x] (* 2 x))
        (deftest doubles (testing \"numbers\" (is (= 4 (helper 2)))))
        (deftest- rows (are [x y] (= x y) 1 1 2 2))
        (with-test (defn three [] 3) (is (thrown? Exception (throw (ex-info \"x\" {})))))
        (defmacro four [] (helper 2))
        (defn tests [] (sort (map name (keep (fn [[name v]] (when (:test (meta v)) name)) (ns-interns 'lib)))))").unwrap();
    let options = SessionOptions { source_paths: vec![root.path().to_owned()], ..SessionOptions::default() };
    let mut session = Session::new_repl_with_options(options).unwrap();
    session.set_operation_fuel(200_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    macros.set_operation_fuel(200_000_000);
    for (source, expected) in [
        ("(require '[lib :as l] '[clojure.test :as t])", "nil"),
        ("(defmacro doubled [x] (+ (l/helper x) (l/three)))", "#'user/doubled"),
        ("[(doubled 4) (l/tests) @l/runs]", "[11 (\"doubles\" \"rows\" \"three\") 0]"),
        ("(select-keys (binding [t/report (fn [event] (when (#{:pass :fail :error} (:type event)) (t/inc-report-counter (:type event))))]
            (t/run-tests 'lib)) [:test :pass :fail :error])", "{:test 3, :pass 4, :fail 0, :error 0}"),
        ("(defmacro passed? [] (t/successful? {:fail 0})) (passed?)", "true"),
        // Neither the tests nor their fixtures run for macros.
        ("(defmacro macro-runs [] @l/runs) [(macro-runs) @l/runs]", "[0 3]"),
    ] {
        assert_eq!(enter(&mut session, &mut macros, source), expected, "{source}");
    }
    std::fs::write(root.path().join("app.cljc"), "(ns app (:require [lib :as l]))
        (defmacro doubled [x] (l/helper x)) (println (l/four)) (defn -main [] (println (doubled 21) (l/helper 1)))").unwrap();
    for args in [&["app.cljc"][..], &["compile", "app.cljc", "--main", "app", "--src", ".", "-o", "app.wasm"], &["run", "app.wasm"]] {
        std::fs::write(root.path().join("deps.edn"), "{:paths [\".\"]}").unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root.path()).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        if args[0] == "run" { assert_eq!(String::from_utf8(output.stdout).unwrap(), "4\n42 2\n"); }
    }
}

/// Evaluate one REPL input and return what the REPL shows.
fn enter(session: &mut Session, macros: &mut CompiledMacros, source: &str) -> String {
    suss_cli::portable_repl::evaluate_compiled(session, macros, source).unwrap()
}

#[test]
fn macro_helpers_follow_the_repl_and_are_evaluated_only_when_used() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("lib.cljc");
    std::fs::write(&file, "(ns lib) (def unused (throw (ex-info \"unused\" {})))
        (defn- step [x] (inc x)) (defmacro stepped [x] (step x))").unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    // At run time `unused` throws. Expansion must not get that far.
    let error = session.eval_with_macros("(require 'lib)", &mut macros).unwrap_err().to_string();
    assert!(!error.contains("macro"), "{error}");
    let safe = "(ns lib) (defn- step [x] (inc x)) (defmacro stepped [x] (step x)) (def at-load (stepped 1))";
    std::fs::write(&file, safe).unwrap();
    for (source, expected) in [
        ("(require 'lib :reload)", "nil"),
        ("[lib/at-load (lib/stepped 5)]", "[2 6]"),
        // Names entered at the REPL, with an alias and a referred name.
        ("(ns made)", "nil"),
        ("(defn text [s] [:text s])", "#'made/text"),
        ("(ns app (:require [made :as m :refer [text]] [clojure.string :as str :refer [join]]))", "nil"),
        ("(defmacro shout [s] (text (str/upper-case (join [s s]))))", "#'app/shout"),
        ("(shout \"a\")", "[:text \"AA\"]"),
        ("(in-ns 'made)", ""),
        ("(defn text [s] [:changed s])", "#'made/text"),
        ("(in-ns 'app)", ""),
        ("(shout \"a\")", "[:changed \"AA\"]"),
        ("(defmacro aliased [s] (m/text s))", "#'app/aliased"),
        ("(aliased \"b\")", "[:changed \"b\"]"),
    ] {
        let shown = enter(&mut session, &mut macros, source);
        assert!(expected.is_empty() || shown == expected, "{source}: {shown}");
    }
    // A rejected input leaves the earlier definition in use.
    for source in ["(do (defn text [s] :rejected) (absent))", "(do (defn text2 [s] :rejected) (absent))"] {
        assert!(suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source).is_err());
    }
    assert_eq!(enter(&mut session, &mut macros, "(shout \"a\")"), "[:changed \"AA\"]");
    std::fs::write(&file, safe.replace("inc", "dec")).unwrap();
    enter(&mut session, &mut macros, "(require 'lib :reload)");
    assert_eq!(enter(&mut session, &mut macros, "[lib/at-load (lib/stepped 5)]"), "[0 4]");
    for (source, message) in [
        ("(do (def config (atom nil)) (defn port [] (:port (or @config (throw (ex-info \"no config\" {}))))) (def fixed (port)))", "no config"),
        // It has no value, and is no name in Clojure either.
        ("(defmacro use-fixed [] fixed)", "Unresolved Macro name fixed"),
        ("(defmacro too-early [] (defined-later))", "Unresolved Macro name defined-later"),
    ] {
        let error = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source).unwrap_err();
        let error = suss_cli::portable_repl::error_display(&mut session, &error);
        assert!(error.contains(message), "{source}: {error}");
    }
}

/// A definition that macros can't use concerns only the macros that use it,
/// and a rejected one leaves the earlier definition in use (#962).
#[test]
fn unusable_definitions_leave_other_macros_alone() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("shapes.cljc");
    let source = "(ns shapes) (defmulti size identity) (defmethod size :a [_] 1) (defmacro sized [x] (size x))";
    std::fs::write(&file, source).unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    // `Err` is part of the message.
    for (source, expected) in [
        ("(def width 1)", Ok("#'user/width")),
        ("(defmacro width-of [] width)", Ok("#'user/width-of")),
        ("(defn unrelated [] :ok)", Ok("#'user/unrelated")),
        ("(defmacro other [] (unrelated))", Ok("#'user/other")),
        ("[(width-of) (other)]", Ok("[1 :ok]")),
        // Macros have their own atom, so this one fails for them only.
        ("(def box (atom nil))", Ok("#'user/box")),
        ("(reset! box 2)", Ok("2")),
        ("(def width (or @box (throw (ex-info \"empty\" {}))))", Ok("#'user/width")),
        ("(other)", Ok(":ok")),
        ("(width-of)", Err("user/width can't be used by a macro: ")),
        ("(def width 3)", Ok("#'user/width")),
        ("(width-of)", Ok("3")),
        ("(def width (throw (ex-info \"rejected\" {})))", Err("rejected")),
        ("[(width-of) (other)]", Ok("[3 :ok]")),
        // What an input redefined before it failed stays, for macros too.
        ("(do (def width 4) (throw (ex-info \"later\" {})))", Err("later")),
        ("[width (width-of)]", Ok("[4 4]")),
        // What it did not reach keeps its value, or has none.
        ("(do (throw (ex-info \"early\" {})) (def width 5))", Err("early")),
        ("(width-of)", Ok("4")),
        ("(defonce once (throw (ex-info \"first\" {})))", Err("first")),
        ("(defonce once 5)", Ok("#'user/once")),
        ("(defmulti kind (throw (ex-info \"first\" {})))", Err("first")),
        ("(defmulti kind identity)", Ok("#'user/kind")),
        ("(defmethod kind 1 [_] :one)", Ok("#object[suss.core.MultiFn 0x1 \"suss.core.MultiFn@1\"]")),
        ("(defmacro once-and-kind [] [once (kind 1)])", Ok("#'user/once-and-kind")),
        ("(once-and-kind)", Ok("[5 :one]")),
        // A parameter is not the definition of the same name, and the text of
        // an error doesn't look like Ctrl-C.
        ("(def width (or @box (throw (ex-info \"Interrupted\" {}))))", Ok("#'user/width")),
        ("(defmacro local-width [width] (inc width))", Ok("#'user/local-width")),
        ("(local-width 1)", Ok("2")),
        ("(width-of)", Err("user/width can't be used by a macro: ")),
        ("(def width 4)", Ok("#'user/width")),
        ("(width-of)", Ok("4")),
        // A method that macros can't use doesn't hide the others.
        ("(def limit (or @box (throw (ex-info \"empty\" {}))))", Ok("#'user/limit")),
        ("(defmulti rate identity)", Ok("#'user/rate")),
        ("(do (defmethod rate :a [_] 1) (defmethod rate :b [_] limit) :done)", Ok(":done")),
        ("(defmacro rated [x] (rate x))", Ok("#'user/rated")),
        ("(defn plain-rate [] (rate :a))", Ok("#'user/plain-rate")),
        ("(defmacro plain-rated [] (plain-rate))", Ok("#'user/plain-rated")),
        ("[(rated :a) (plain-rated)]", Ok("[1 1]")),
        ("(rated :b)", Err("user/limit can't be used by a macro: ")),
        ("(def limit 7)", Ok("#'user/limit")),
        ("[(rated :a) (rated :b) (plain-rated)]", Ok("[1 7 1]")),
        // Aliases and refers of the prompt, in templates too.
        ("(require '[clojure.set :as set :refer [union]])", Ok("nil")),
        ("(defn template [x] `[union set/union ::set/key ~x])", Ok("#'user/template")),
        ("(defmacro templated [x] (list 'quote (template x)))", Ok("#'user/templated")),
        ("(templated 1)", Ok("[clojure.set/union clojure.set/union :clojure.set/key 1]")),
        ("(require 'shapes)", Ok("nil")),
        ("(shapes/sized :a)", Ok("1")),
    ] {
        match (suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source), expected) {
            (Ok(shown), Ok(expected)) => assert_eq!(shown, expected, "{source}"),
            (Err(error), Err(expected)) => {
                let error = suss_cli::portable_repl::error_display(&mut session, &error);
                assert!(error.contains(expected), "{source}: {error}");
            }
            (shown, _) => panic!("{source}: {shown:?}"),
        }
    }
    // A failed reload keeps the methods that macros use.
    std::fs::write(&file, format!("{source} (absent)")).unwrap();
    assert!(suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, "(require 'shapes :reload)").is_err());
    std::fs::write(&file, format!("{source} (defmethod size :b [_] 2)")).unwrap();
    enter(&mut session, &mut macros, "(require 'shapes :reload)");
    assert_eq!(enter(&mut session, &mut macros, "[(shapes/sized :a) (shapes/sized :b)]"), "[1 2]");
}

/// A later namespace of a file uses the earlier ones, which have no file (#962).
#[test]
fn macros_use_earlier_namespaces_of_their_file() {
    let mut session = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    let shown = suss_cli::portable_repl::evaluate_script_compiled(&mut session, &mut macros, "
        (ns first.part)
        (defn step [x] (inc x))
        (defmacro stepped [x] (step x))
        (ns second.part (:require [first.part :as part :refer [step]]))
        (defn twice [x] (step (part/step x)))
        (defmacro both [x] [(twice x) (part/step x) (part/stepped 5) (list 'quote `step)])
        (both 1)", None).unwrap();
    assert_eq!(shown, "[3 2 6 first.part/step]");
}

/// Macros share one copy of a library, however they come to use it.
#[test]
fn macros_keep_the_state_of_a_library_they_used_in_parts() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("counter.cljc"), "(ns counter)
        (def seen (atom 0))
        (defn next! [] (swap! seen inc))
        (defn total [] @seen)
        (defmacro number [] (next!))").unwrap();
    std::fs::write(root.path().join("user_of.cljc"), "(ns user-of (:require [counter]))
        (defmacro totals [] [(counter/next!) (counter/total)])").unwrap();
    std::fs::write(root.path().join("registry.cljc"), "(ns registry)
        (def known (atom {}))
        (swap! known assoc :a 1)
        (defn find-known [k] (get @known k :none))").unwrap();
    std::fs::write(root.path().join("registry_user.cljc"), "(ns registry-user (:require [registry]))
        (defmacro found [k] (registry/find-known k))").unwrap();
    std::fs::write(root.path().join("plain.cljc"), "(ns plain) (defn answer [] 1)").unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    for (source, expected) in [
        ("(require 'counter 'plain)", "nil"),
        ("(counter/number)", "1"),
        ("(counter/number)", "2"),
        // This loads the whole library for macros.
        ("(require 'user-of)", "nil"),
        ("(user-of/totals)", "[3 3]"),
        ("(counter/number)", "4"),
        // A function of a library without macros, redefined.
        ("(defmacro answered [] (plain/answer))", "#'user/answered"),
        ("(answered)", "1"),
        ("(ns plain)", "nil"),
        ("(defn answer [] 2)", "#'plain/answer"),
        ("(ns user)", "nil"),
        ("(answered)", "2"),
        // Reloading runs the whole file for macros too.
        ("(require 'registry-user)", "nil"),
        ("(registry-user/found :a)", "1"),
        ("(require 'registry :reload)", "nil"),
        ("(registry-user/found :a)", "1"),
    ] {
        let shown = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source);
        assert_eq!(shown.map_err(|error| error.to_string()).as_deref(), Ok(expected), "{source}");
    }
    // Macros keep what the program has when a reload fails.
    std::fs::write(root.path().join("registry.cljc"), "(ns registry)
        (def known (atom {:a (/ 1 0)}))
        (defn find-known [k] :never)").unwrap();
    assert!(suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, "(require 'registry :reload)").is_err());
    let shown = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, "[(registry-user/found :b) (registry/find-known :b)]");
    assert_eq!(shown.unwrap(), "[:none :none]");
}

/// What macros use follows the program when an input or a reload fails. The
/// values are those of Clojure 1.12.6.
#[test]
fn macros_follow_the_program_when_inputs_fail() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
    write("registry.cljc", "(ns registry) (def known (atom {})) (swap! known assoc :a 1) (defn find-known [k] (get @known k :none))");
    write("registry_user.cljc", "(ns registry-user (:require [registry])) (defmacro found [k] (registry/find-known k))");
    write("shape.cljc", "(ns shape) (def ready 1) (defmulti area identity) (defmethod area :sq [_] :square)
        (defmacro area-of [k] (try (area k) (catch Throwable e :nomethod)))");
    // The third form fails only for macros, whose session has another `flag`.
    write("other.cljc", "(ns other) (def flag (atom false))");
    write("once.cljc", "(ns once (:require [other])) (def seen (atom 0)) (swap! seen inc)
        (def checked (when-not @other/flag (throw (ex-info \"no\" {})))) (defn total [] @seen) (defn one [] 1) (defmacro uno [] (one))");
    write("kept.cljc", "(ns kept) (defonce st (atom 0)) (swap! st inc) (defn look [] @st)");
    write("kept_user.cljc", "(ns kept-user (:require [kept])) (defmacro m [] (kept/look))");
    write("base.cljc", "(ns base) (def reg (atom {})) (defn add! [k v] (swap! reg assoc k v)) (defn look [] @reg)");
    write("plug.cljc", "(ns plug (:require [base])) (def v 1) (base/add! :p v)");
    write("base_user.cljc", "(ns base-user (:require [base] [plug])) (defmacro m [] (base/look))");
    write("broken.cljc", "(ns broken) (def q (/ 1 0))");
    write("once_user.cljc", "(ns once-user (:require [once])) (defmacro tot [] (once/total))");
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    let mut check = |cases: &[(&str, &str)]| for (source, expected) in cases {
        let shown = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, source);
        assert_eq!(shown.as_deref().unwrap_or("ERR"), *expected, "{source}");
    };
    check(&[
        // An input that fails after a reload does not cancel the reload.
        ("(require 'registry-user)", "nil"),
        ("(registry-user/found :a)", "1"),
        ("(require 'registry :reload)", "nil"),
        ("(/ 1 0)", "ERR"),
        ("(registry-user/found :a)", "1"),
        ("(require 'registry :reload)", "nil"),
        ("(no-such-name 1)", "ERR"),
        ("(registry-user/found :a)", "1"),
        // The effects of a file run once, also if a later form fails.
        ("(require 'other)", "nil"),
        ("(reset! other/flag true)", "true"),
        ("(require 'once)", "nil"),
        ("(once/uno)", "1"),
        ("(require 'once-user)", "nil"),
        ("[(once-user/tot) (once/total)]", "[1 1]"),
        // Defining an equal value again is progress, whatever the value is.
        ("(do (def w :a) (def n 1) (def s \"s\") (defmulti k identity))", "#'user/k"),
        ("(defmacro kk [x] (try (k x) (catch Throwable e :nomethod)))", "#'user/kk"),
        ("(do (def w :a) (defmethod k 1 [_] :one) (throw (ex-info \"x\" {})))", "ERR"),
        ("(do (def n 1) (defmethod k 2 [_] :two) (throw (ex-info \"x\" {})))", "ERR"),
        ("(do (def n (/ 1 0)) (defmethod k 3 [_] :three))", "ERR"),
        ("[(kk 1) (kk 2) (kk 3)]", "[:one :two :nomethod]"),
        // A temporary root is not a definition.
        ("(defmacro nn [] n)", "#'user/nn"),
        ("(do (with-redefs [n 2] nil) (/ 1 0) (def n 9))", "ERR"),
        ("[(nn) n]", "[1 1]"),
        // What a reload keeps is there for the forms after it.
        ("(require 'kept-user)", "nil"),
        ("(kept-user/m)", "1"),
        ("(require 'kept :reload)", "nil"),
        ("[(kept/look) (kept-user/m)]", "[2 2]"),
        ("(require 'base-user)", "nil"),
        ("(base-user/m)", "{:p 1}"),
        ("(require 'base :reload)", "nil"),
        ("(require 'plug :reload)", "nil"),
        ("(require 'shape)", "nil"),
        ("(shape/area-of :sq)", ":square"),
    ]);
    // A reload that fails before a method leaves the old one.
    write("shape.cljc", "(ns shape) (def ready (/ 1 0)) (defmulti area identity) (defmethod area :sq [_] :new)
        (defmacro area-of [k] (try (area k) (catch Throwable e :nomethod)))");
    // One that fails late has the effects from before that.
    write("registry.cljc", "(ns registry) (def known (atom {})) (swap! known assoc :a 2) (defn find-known [k] (get @known k :none)) (/ 1 0)");
    write("plug.cljc", "(ns plug (:require [base])) (def v (/ 1 0)) (base/add! :p v)");
    // This one does not begin, because a file that it needs now fails.
    write("kept.cljc", "(ns kept (:require [broken])) (def st (atom 10)) (defn look [] @st)");
    check(&[
        ("(require 'plug :reload)", "ERR"),
        ("[(base-user/m) (base/look)]", "[{:p 1} {:p 1}]"),
        ("(require 'kept :reload)", "ERR"),
        ("[(kept/look) (kept-user/m)]", "[2 2]"),
        ("(require 'shape :reload)", "ERR"),
        ("[(shape/area-of :sq) (shape/area :sq)]", "[:square :square]"),
        ("(require 'registry :reload)", "ERR"),
        ("[(registry-user/found :a) (registry/find-known :a)]", "[2 2]"),
    ]);
}

/// Collisions between referred names, core names and the namespace's own
/// definitions follow Clojure 1.12.6, which also prints a warning (#949).
#[test]
fn colliding_names_resolve_as_in_clojure() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("lib.cljc"), r#"(ns lib (:refer-clojure :exclude [first and cond]))
(def one 1)
(defn first [x] [:lib x])
(defn and [a b] [:and a b])
(defmacro cond [x] `[:cond ~x])
(defmacro twice [x] `(+ ~x ~x))
(defrecord Sq [a])
(deftype Pt [x])
"#).unwrap();
    std::fs::write(root.path().join("lib2.cljc"), "(ns lib2) (def one 33) (defn twice [x] [:fn2 x])").unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    for (inputs, expected) in [
        (&["(ns app (:use lib))", "(def one 2)", "one"][..], "2"),
        (&["(ns app (:use lib lib2))", "[one (twice 1)]"], "[33 [:fn2 1]]"),
        (&["(ns app (:use lib2 lib))", "[one (twice 1)]"], "[1 2]"),
        (&["(ns app (:require [lib :refer [one]] [lib2 :refer [one]]))", "one"], "33"),
        (&["(ns app)", "(def one 2)", "(require '[lib :refer [one]])", "one"], "2"),
        (&["(ns app)", "(defmacro twice [x] 7)", "(require '[lib :refer [twice]])", "(twice 1)"], "7"),
        (&["(ns app (:use lib))", "(def before (twice 2))", "(defn twice [x] 7)", "[before (twice 1)]"], "[4 7]"),
        (&["(ns app (:use lib))", "(defmacro twice [x] 7)", "(twice 1)"], "7"),
        (&["(ns app)", "(defmacro twice [x] 7)", "(defn twice [x] 8)", "(twice 1)"], "8"),
        (&["(ns app (:use lib))", "[(and 1 2) (cond 3) (first 4)]"], "[[:and 1 2] [:cond 3] [:lib 4]]"),
        (&["(ns app (:use [lib :exclude [first and]]))", "[(first [1]) (and 1 2) one]"], "[1 2 1]"),
        (&["(ns app (:use lib))", "(defrecord Sq [z])", "(deftype Pt [z])", "[(:z (->Sq 1)) (.-z (->Pt 2))]"], "[1 2]"),
        (&["(ns app)", "(use '[lib :only [one]] '[lib2 :only [twice]])", "[one (twice 1)]"], "[1 [:fn2 1]]"),
        (&["(ns app)", "(use 'lib :reload)", "(def one 3)", "[one (contains? (ns-refers 'app) 'one) (contains? (ns-refers 'app) 'Sq)]"], "[3 false false]"),
    ] {
        let mut session = Session::new_repl_with_options(SessionOptions {
            source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
        }).unwrap();
        let mut shown = String::new();
        for input in inputs {
            shown = suss_cli::portable_repl::evaluate_compiled(&mut session, &mut macros, input)
                .unwrap_or_else(|error| panic!("{inputs:?}: {error}"));
        }
        assert_eq!(shown, expected, "{inputs:?}");
        suss_cli::portable_repl::reset_compiled(&mut session, &mut macros).unwrap();
    }
}
