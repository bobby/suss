//! Suss does not read `.cljs` files (#1000).
use super::{Command, jvm_only::publish};
use std::fs;

#[test]
fn clojurescript_files_are_not_source() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let repository = root.join("repository");
    publish(&repository, "browser", "", &[("demo/browser.cljs", "(ns demo.browser) (js/alert 1)"), ("LICENSE", "text"), ("data_readers.cljc", "{}")]);
    fs::write(root.join("deps.edn"), format!(
        "{{:paths [\"src\" \"test\"] :mvn/repos {{\"central\" {{:url \"file://{}\"}}}} :deps {{org.demo/browser {{:mvn/version \"1\"}}}}}}",
        repository.display())).unwrap();
    for (path, text) in [
        // The .cljs files here fail to compile, so each of them must be left alone.
        ("src/app/main.cljc", "(ns app.main (:require [app.both :as both]))\n(defn -main [& _] (println both/value))\n"),
        ("src/app/both.cljc", "(ns app.both) (def value 42)"),
        ("src/app/both.cljs", "(ns app.both) (def value js/window)"),
        ("src/app/only.cljs", "(ns app.only) (def value 1)"),
        ("src/app/wrong.cljc", "(ns app.wrong (:require [app.only]))"),
        ("src/app/two.clj", "(ns app.two)"),
        ("src/app/two.cljs", "(ns app.two)"),
        ("src/app/library.cljc", "(ns app.library (:require [demo.browser]))"),
        ("test/app/main_test.cljc", "(ns app.main-test (:require [clojure.test :refer [deftest is]] [app.both :as both]))\n(deftest value (is (= 42 both/value)))\n"),
        ("test/app/browser_test.cljs", "(ns app.browser-test (:require [cljs.test :refer [deftest is]]))\n(deftest fails (is false))\n"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let suss = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root)
            .env("SUSS_GIT_DIR", root.join("cache")).arg("-Srepro").args(args).output().unwrap();
        (output.status.success(), String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
    };

    let run = suss(&["-M", "-m", "app.main"]);
    assert_eq!(run.1, "42\n", "{run:?}");
    let test = suss(&["test"]);
    assert!(test.0 && test.1.contains("Ran 1 tests containing 1 assertions"), "{test:?}");

    for (namespace, message) in [
        ("app.wrong", "No source for namespace app.only that Suss can compile."),
        ("app.wrong", "has only app/only.cljs, which is ClojureScript source. Require it in a :cljs branch, or supply a .cljc or .sus file"),
        ("app.two", "has only app/two.clj and app/two.cljs, which are JVM and ClojureScript source. Require it in a :clj or :cljs branch"),
        ("app.library", "org.demo/browser has only demo/browser.cljs, which is ClojureScript source."),
    ] {
        let failed = suss(&["-e", &format!("(require '{namespace})")]);
        assert!(!failed.0 && failed.2.contains(message), "{failed:?}");
    }
    for args in [&["src/app/only.cljs"][..], &["compile", "src/app/only.cljs", "--main", "app.only", "--src", "src", "-o", "only.wasm"]] {
        let direct = suss(args);
        assert!(!direct.0 && direct.2.contains("Suss doesn't compile ClojureScript source. Use a .cljc or .sus file"), "{args:?}: {direct:?}");
    }

    let listed = suss(&["deps", "list"]);
    assert_eq!(listed.1, "org.demo/browser 1 (no portable source)\n", "{listed:?}");
    // Earlier versions extracted every file of such a JAR, and a cache must still match.
    let jars = fs::read_dir(root.join("cache/jars")).unwrap().flatten().map(|entry| entry.path()).find(|path| path.is_dir()).unwrap();
    assert!(jars.join("src/LICENSE").is_file() && jars.join("src/demo/browser.cljs").is_file(), "{jars:?}");

    let report: serde_json::Value = serde_json::from_str(&suss(&["compatibility", "-n", "app.library"]).1).unwrap();
    assert_eq!(report["problem"]["kind"], "cljs-only-namespace", "{report}");
    assert!(report["problem"]["cljsSource"].as_str().unwrap().ends_with("demo/browser.cljs"), "{report}");
}
