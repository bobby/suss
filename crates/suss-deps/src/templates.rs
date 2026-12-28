//! Generate one new child of the current directory. No writes to existing projects.
use super::*;
use std::io::Write;
fn segment(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !s.ends_with('-')
        && !s.contains("--")
        && !matches!(s, "nil" | "true" | "false" | "con" | "aux" | "prn" | "nul")
        && !(s.len() == 4
            && (s.starts_with("com") || s.starts_with("lpt"))
            && s.ends_with(|c: char| c.is_ascii_digit()))
}

pub fn create(root: &Path, template: &str, qualified: &str) -> Result<PathBuf, String> {
    let (group, project) = qualified
        .split_once('/')
        .ok_or("expected a qualified project name like demo/hello")?;
    if !group.split('.').all(segment)
        || !segment(project)
        || matches!(group.split('.').next(), Some("suss" | "clojure" | "cljs"))
    {
        return Err("use lowercase, hyphen-separated names with one group/project separator".into());
    }
    if !matches!(
        template,
        "app" | "lib" | "portable" | "component" | "browser"
    ) {
        return Err("expected app, lib, portable, component or browser".into());
    }
    let ns = format!("{group}.{project}");
    let file = ns.replace('.', "/").replace('-', "_");
    let mut source = format!("(ns {ns})\n\n(defn answer [] 42)\n");
    let mut aliases = String::from(":test {:extra-paths [\"test\"]}");
    let mut settings = String::new();
    let mut files = BTreeMap::<String, String>::new();
    let mut readme = format!(
        "# {qualified}\n\nRun `suss -Srepro -A:test test` to exercise the shared CLJC source.\n"
    );
    match template {
        "app" => {
            source.push_str("\n(defn -main [& args] (println (answer)))\n");
            aliases.push_str(&format!(
                "\n           :run {{:main-opts [\"-m\" \"{ns}\"]}}"
            ));
            readme.push_str("Run `suss -M:run` to print 42.\n");
        }
        "browser" | "component" => {
            let (target, output) = if template == "browser" {
                ("browser", "dist")
            } else {
                ("wasi", "target/app.wasm")
            };
            files.insert(
                "api.wit".into(),
                format!("package demo:example-{project};\nworld api {{ export answer: func() -> u32; }}\n"),
            );
            settings = format!(
                "\n :suss/worlds {{:api {{:namespace {ns} :wit \"api.wit\" :wit-world \"api\"\n                     :exports {{\"answer\" {ns}/answer}} :output \"{output}\"}}}}\n :suss/builds {{:app {{:world :api :target :{target}}}}}\n :suss/build :app"
            );
            readme.push_str("Run `suss check --build app` then `suss compile --build app`.\n");
            if template == "browser" {
                files.insert(
                    "index.html".into(),
                    r#"<!doctype html>
<meta charset="utf-8">
<title>Component answer</title>
<output>Loading…</output>
<script type="module">
import {initialize} from "./dist/index.js";
const app = await initialize();
try { document.querySelector("output").textContent = app.answer(); }
finally { app._util.stop(); }
</script>
"#
                    .into(),
                );
                readme.push_str("Serve this project over HTTP and open index.html to see 42. Deploy index.html with dist/.\n");
            } else {
                readme.push_str("Run `suss run target/app.wasm --invoke answer` to call the WIT export. Deliver target/app.wasm. A consumer can bind the answer import to this provider.\n");
                files.insert("provider.edn".into(),format!("{{:suss/wit {{{qualified} {{:local/root \"api.wit\"}}}}\n :suss/components {{{qualified} {{:local/root \"target/app.wasm\" :wit {qualified} :wit-world \"api\"}}}}}}\n"));
            }
        }
        "portable" => {
            aliases.push_str(&format!(
                r#"
           :jvm {{:extra-paths ["test"]
                 :main-opts ["-m" "{ns}-runner"]}}
           :cljs {{:extra-paths ["test"]
                  :extra-deps {{org.clojure/clojurescript {{:mvn/version "1.12.145"}}}}
                  :main-opts ["-m" "cljs.main" "-re" "node" "-m" "{ns}-runner"]}}"#
            ));
            files.insert(format!("test/{file}_runner.clj"),format!("(ns {ns}-runner\n  (:require [clojure.test :as t] [{ns}-test]))\n\n(defn -main [& _]\n  (when-not (t/successful? (t/run-tests '{ns}-test))\n    (System/exit 1)))\n"));
            files.insert(format!("test/{file}_runner.cljs"),format!("(ns {ns}-runner\n  (:require [cljs.test :as t :include-macros true] [{ns}-test]))\n\n(defmethod t/report [::t/default :end-run-tests] [summary]\n  ;; cljs.main reports an uncaught error, but not the exit code of its\n  ;; Node process.\n  (when-not (t/successful? summary)\n    (throw (ex-info \"Tests failed\" {{}}))))\n\n(defn -main [& _] (t/run-tests '{ns}-test))\n"));
            readme.push_str("For CI, run `clojure -Srepro -M:jvm`, `clojure -Srepro -M:cljs` with Node and `suss -Srepro -A:test test`. Each should report one passing assertion. Pin the toolchain versions in CI.\n");
        }
        _ => (),
    }
    files.insert(format!("src/{file}.cljc"), source);
    files.insert(format!("test/{file}_test.cljc"),format!("(ns {ns}-test\n  (:require [clojure.test :refer [deftest is]]\n            [{ns} :as subject]))\n\n(deftest example\n  (is (= 42 (subject/answer))))\n"));
    let manifest = format!("{{:paths [\"src\"]\n :aliases {{{aliases}}}{settings}}}\n");
    parse(&manifest)?;
    files.insert("deps.edn".into(), manifest);
    readme.push_str(&format!("\nInspect source resolution with `suss compatibility -n {ns}`. Choose a license before distribution. For a source release, include src/, deps.edn and your license.\n"));
    files.insert("README.md".into(), readme);
    files.insert(
        ".gitignore".into(),
        "/target/\n/dist/\n/.cpcache/\n/.cljs_node_repl/\n".into(),
    );
    let dir = root.join(project);
    fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (name, text) in files {
        let path = dir.join(name);
        let written = fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| fs::File::create_new(&path)?.write_all(text.as_bytes()));
        if let Err(e) = written {
            // This call created the directory, so a retry can start clean.
            let _ = fs::remove_dir_all(&dir);
            return Err(format!("{}: {e}", path.display()));
        }
    }
    Ok(dir)
}

#[test]
fn scaffold_never_overwrites_and_validates_all_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "plain",
        "x/../bad",
        "a.b/",
        "a//b",
        "/abs",
        "../escape",
        "a/b.c",
        "a/nul",
        "suss/core",
        "clojure.test/foo",
        "a/b\\c",
        "a/true",
    ] {
        assert!(create(root, "app", name).is_err(), "{name}")
    }
    assert!(root.read_dir().unwrap().next().is_none());
    for kind in ["app", "lib", "component", "browser", "portable"] {
        let name = format!("org.example/demo-{kind}");
        let dir = create(root, kind, &name).unwrap();
        let manifest = dir.join("deps.edn");
        let basis = Basis::load(&manifest).unwrap();
        assert!(
            basis.paths()[0]
                .join(format!("org/example/demo_{kind}.cljc"))
                .exists()
        );
        if matches!(kind, "component" | "browser") {
            basis.contracts(true).unwrap();
        }
        fs::write(&manifest, "keep").unwrap();
        assert!(create(root, kind, &name).is_err());
        assert_eq!(fs::read_to_string(manifest).unwrap(), "keep");
    }
}
