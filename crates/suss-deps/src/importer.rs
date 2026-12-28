//! Data-only project import. Never load a namespace, run tasks or follow foreign hooks.
use super::*;
use Value::{Keyword, List, Map, Symbol, Vector};
use std::collections::BTreeSet;
use suss_reader::forms::{self, Form, Kind};

fn kw(s: &str) -> Value {
    Value::keyword(s)
}
fn show(v: &Value) -> Result<String, String> {
    edn::print(v).map_err(|e| e.to_string())
}
fn put(out: &mut Manifest, key: Value, value: Value) -> Result<(), String> {
    if let Some(old) = out.get(&key) {
        if old != &value {
            return Err(format!(
                "conflicting setting {}, deps.edn or an earlier setting has {} and the import has {}",
                show(&key)?,
                show(old)?,
                show(&value)?
            ));
        }
    }
    out.insert(key, value);
    Ok(())
}

fn position(source: &str, offset: usize) -> String {
    let prefix = &source[..offset];
    format!(
        "{}:{}",
        prefix.bytes().filter(|b| *b == b'\n').count() + 1,
        prefix.rsplit('\n').next().unwrap().chars().count() + 1
    )
}
fn dynamic(v: &Value) -> bool {
    match v {
        List(_) => true,
        Vector(items) => items.iter().any(dynamic),
        Map(items) => items.iter().any(|(k, v)| dynamic(k) || dynamic(v)),
        Value::Set(items) => items.iter().any(dynamic),
        Value::Meta(inner, _) => dynamic(inner),
        _ => false,
    }
}
fn location(source: &str, form: &Form) -> String {
    position(source, form.span.start)
}

// Positions of settings by their path from the project root. Vector items use
// their own value as the last step.
type Locations = BTreeMap<Vec<Value>, String>;
type Notes = Vec<(Vec<Value>, String)>;

fn locate(source: &str, form: &Form, path: &[Value], out: &mut Locations) -> Result<(), String> {
    let (forms, step) = match &form.kind {
        Kind::Map(parts) => (parts.as_slice(), 2),
        Kind::Vector(items) => (items.as_slice(), 1),
        _ => return Ok(()),
    };
    for entry in forms.chunks_exact(step) {
        let key = edn::read_one(&source[entry[0].span.clone()], &edn::Options::default())
            .map_err(|e| e.to_string())?;
        let path = [path, &[key]].concat();
        out.entry(path.clone())
            .or_insert_with(|| location(source, &entry[0]));
        // Project settings, their entries and the options of each entry.
        if step == 2 && path.len() < 3 {
            locate(source, &entry[1], &path, out)?;
        }
    }
    Ok(())
}

fn project(source: &str, lein: bool) -> Result<(Manifest, Locations), String> {
    // EDN decoding rejects reader eval, unquotes and unknown tagged literals.
    let data = edn::read_one(source, &edn::Options::default()).map_err(|e| e.to_string())?;
    let syntax = forms::read_forms(source).map_err(|e| e.to_string())?;
    let [top] = syntax.as_slice() else {
        return Err("expected a single project form".into());
    };
    let (root, parts) = match (data, &top.kind) {
        (Map(root), Kind::Map(parts)) if !lein => (root, parts.as_slice()),
        (List(items), Kind::List(parts)) if lein => {
            let [Symbol(head), Symbol(_), Value::String(_), tail @ ..] = items.as_slice() else {
                return Err("expected literal defproject name and version at 1:1".into());
            };
            if head.namespace.is_some()
                || head.name != "defproject"
                || tail.len() % 2 != 0
                || parts.len() != items.len()
            {
                return Err("expected literal defproject key/value pairs at 1:1".into());
            }
            let mut root = Manifest::new();
            for (pair, syntax) in tail.chunks_exact(2).zip(parts[3..].chunks_exact(2)) {
                if !matches!(pair[0], Keyword(_)) || dynamic(&pair[1]) {
                    return Err(format!(
                        "{}: dynamic Leiningen form is unsupported",
                        location(source, &syntax[1])
                    ));
                }
                put(&mut root, pair[0].clone(), pair[1].clone())?;
            }
            (root, &parts[3..])
        }
        _ => return Err("expected a static configuration map or literal defproject at 1:1".into()),
    };
    let mut locations = Locations::new();
    for pair in parts.chunks_exact(2) {
        let key = edn::read_one(&source[pair[0].span.clone()], &edn::Options::default())
            .map_err(|e| e.to_string())?;
        let path = [key];
        locations.insert(path.to_vec(), location(source, &pair[0]));
        locate(source, &pair[1], &path, &mut locations)?;
    }
    Ok((root, locations))
}

// A browser build with one module, the only shape a single world can express.
fn module(opts: &Manifest) -> Option<(&Value, &Value, &Manifest)> {
    let mut groups = opts
        .iter()
        .filter(|(k, _)| [kw("modules"), kw("chunks")].contains(k));
    let (key, Map(modules)) = groups.next()? else {
        return None;
    };
    if groups.next().is_some() || modules.len() != 1 {
        return None;
    }
    let (name, Map(options)) = modules.iter().next()? else {
        return None;
    };
    Some((key, name, options))
}

fn entry(opts: &Manifest) -> Option<Value> {
    if opts.contains_key(&kw("modules")) || opts.contains_key(&kw("chunks")) {
        return entry(module(opts)?.2);
    }
    // Every setting that names an entry must agree on a single namespace.
    let mut found = BTreeSet::new();
    if let Some(main) = opts.get(&kw("main")) {
        found.insert(main.unmeta().clone());
    }
    match opts.get(&kw("entries")).map(Value::unmeta) {
        Some(Vector(entries)) => found.extend(entries.iter().map(|e| e.unmeta().clone())),
        Some(_) => return None,
        None => (),
    }
    match opts.get(&kw("init-fn")).map(Value::unmeta) {
        Some(Symbol(f)) => {
            let ns = suss_reader::Symbol::parse(f.namespace.as_deref()?);
            found.insert(Symbol(ns));
        }
        Some(_) => return None,
        None => (),
    }
    match (found.pop_first(), found.is_empty()) {
        (Some(Symbol(ns)), true) => Some(Symbol(ns)),
        _ => None,
    }
}

fn build(
    name: &Value,
    opts: &Manifest,
    world: Option<&str>,
    out: &mut Manifest,
    notes: &mut Notes,
) -> Result<(), String> {
    if !matches!(name, Keyword(_)) {
        return Err("build name must be a keyword".into());
    }
    let Some(ns) = entry(opts) else {
        notes.push((
            vec![name.clone()],
            format!("{} needs one explicit entry namespace", show(name)?),
        ));
        return Ok(());
    };
    notes.push((
        vec![name.clone()],
        format!("{} entry {}", show(name)?, show(&ns)?),
    ));
    let (at, options) = match module(opts) {
        Some((group, module, options)) => {
            let at = vec![name.clone(), group.clone(), module.clone()];
            for key in options.keys() {
                if ![kw("entries"), kw("init-fn")].contains(key) {
                    notes.push((
                        [at.as_slice(), &[key.clone()]].concat(),
                        format!("unsupported {} module setting {}", show(name)?, show(key)?),
                    ));
                }
            }
            (at, options)
        }
        None => (vec![name.clone()], opts),
    };
    if let Some(init) = options.get(&kw("init-fn")) {
        notes.push((
            [at.as_slice(), &[kw("init-fn")]].concat(),
            format!(
                "Suss does not call {} on load, export and call it from the page",
                show(init)?
            ),
        ));
    }
    let Some(world) = world else {
        notes.push((
            vec![name.clone()],
            "select --world to supply WIT and exports for a named build".into(),
        ));
        return Ok(());
    };
    let mut settings = Manifest::from([
        (kw("world"), kw(world)),
        (kw("namespace"), ns),
        (kw("target"), kw("browser")),
    ]);
    if let Some(Value::String(dir)) = opts.get(&kw("output-dir")) {
        settings.insert(kw("output"), Value::String(dir.clone()));
    }
    put(out, name.clone(), Map(settings))
}

fn tasks(data: &Manifest, aliases: &mut Manifest, notes: &mut Notes) -> Result<(), String> {
    for (key, task) in data {
        let at = vec![key.clone()];
        let Symbol(name) = key else {
            notes.push((at, format!("unsupported task setting {}", show(key)?)));
            continue;
        };
        let task = match task {
            Map(opts) if opts.keys().all(|k| k == &kw("task") || k == &kw("doc")) => {
                opts.get(&kw("task"))
            }
            other => Some(other),
        };
        let call = match task {
            Some(List(call)) => call.as_slice(),
            _ => &[],
        };
        if let [Symbol(f), Map(args)] = call {
            if f.namespace.is_some()
                && !dynamic(&call[1])
                && !matches!(
                    f.namespace.as_deref(),
                    Some("babashka.tasks" | "clojure.java.shell" | "babashka.process")
                )
            {
                put(
                    aliases,
                    kw(&name.name),
                    Map(Manifest::from([
                        (kw("exec-fn"), Symbol(f.clone())),
                        (kw("exec-args"), Map(args.clone())),
                    ])),
                )?;
                continue;
            }
        }
        notes.push((
            at,
            format!(
                "unsupported task {name}, use a portable qualified function and literal argument map"
            ),
        ));
    }
    Ok(())
}

pub fn preview(path: &Path, world: Option<&str>) -> Result<(String, Vec<String>), String> {
    let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let lein = path.file_name().is_some_and(|n| n == "project.clj");
    let (input, locations) = project(&source, lein)?;
    let existing = path.with_file_name("deps.edn");
    if existing == path {
        return Err("choose a foreign project manifest".into());
    }
    let mut output = match fs::read_to_string(existing) {
        Ok(text) => parse(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Manifest::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut section = |key: &str| match output.remove(&kw(key)) {
        Some(Map(m)) => Ok(m),
        None => Ok(Manifest::new()),
        _ => Err(format!("expected :{key} map")),
    };
    let mut deps = section("deps")?;
    let mut aliases = section("aliases")?;
    let mut builds = section("suss/builds")?;
    let mut notes = Notes::new();
    let mut origins = vec![];
    let world = world.map(|s| s.trim_start_matches(':'));
    if let Some(w) = world {
        if !matches!(output.get(&kw("suss/worlds")),Some(Map(m)) if m.contains_key(&kw(w))) {
            return Err(format!(
                "declare :suss/worlds :{w} in deps.edn before importing browser settings"
            ));
        }
    }
    let mut paths = BTreeSet::new();
    for (key, value) in &input {
        // Leiningen projects annotate plain literals, as in ^:skip-aot.
        let value = value.unmeta();
        let printed = show(key)?;
        match (printed.as_str(), value) {
            (":paths" | ":source-paths" | ":resource-paths", Vector(entries))
                if entries.iter().all(|v| matches!(v, Value::String(_))) =>
            {
                paths.extend(entries.iter().cloned());
            }
            (":deps", Map(m)) => {
                for (lib, coord) in m {
                    if matches!(lib, Symbol(_))
                        && matches!(coord,Map(c) if c.contains_key(&kw("local/root")) || c.contains_key(&kw("git/sha")) || c.contains_key(&kw("mvn/version")))
                        && !dynamic(coord)
                    {
                        put(&mut deps, lib.clone(), coord.clone())?
                    } else {
                        notes.push((
                            vec![lib.clone()],
                            format!("unsupported dependency {}", show(lib)?),
                        ))
                    }
                }
            }
            (":dependencies", Vector(items)) => {
                for item in items {
                    if let Vector(pair) = item.unmeta() {
                        if let [Symbol(lib), Value::String(version)] = pair.as_slice() {
                            let id = if lib.namespace.is_none() {
                                Symbol(suss_reader::Symbol::parse(&format!("{lib}/{lib}")))
                            } else {
                                pair[0].clone()
                            };
                            put(
                                &mut deps,
                                id,
                                Map(Manifest::from([(
                                    kw("mvn/version"),
                                    Value::String(version.clone()),
                                )])),
                            )?;
                            continue;
                        }
                    }
                    notes.push((
                        vec![item.clone()],
                        format!("unsupported dependency {}", show(item)?),
                    ))
                }
            }
            (":tasks", Map(m)) => tasks(m, &mut aliases, &mut notes)?,
            (":builds", Map(m)) => {
                for (id, v) in m {
                    let Map(opts) = v else {
                        return Err("expected build map".into());
                    };
                    if opts.get(&kw("target")) != Some(&kw("browser")) {
                        notes.push((
                            vec![id.clone(), kw("target")],
                            format!("unsupported target for {}", show(id)?),
                        ));
                        continue;
                    }
                    build(id, opts, world, &mut builds, &mut notes)?;
                    for k in opts.keys() {
                        if !matches!(
                            show(k)?.as_str(),
                            ":target"
                                | ":entries"
                                | ":main"
                                | ":init-fn"
                                | ":modules"
                                | ":chunks"
                                | ":output-dir"
                        ) {
                            notes.push((
                                vec![id.clone(), k.clone()],
                                format!("unsupported {} setting {}", show(id)?, show(k)?),
                            ))
                        }
                    }
                }
            }
            (":main", Symbol(ns)) if lein => put(
                &mut aliases,
                kw("run"),
                Map(Manifest::from([(
                    kw("main-opts"),
                    Vector(vec![
                        Value::String("-m".into()),
                        Value::String(ns.to_string()),
                    ]),
                )])),
            )?,
            (":main", Symbol(_)) => build(&kw("app"), &input, world, &mut builds, &mut notes)?,
            (":output-dir", Value::String(_)) if input.contains_key(&kw("main")) => (),
            _ => notes.push((
                vec![],
                format!("unsupported {printed}, preserved in original file"),
            )),
        }
        if notes.is_empty() {
            notes.push((vec![], format!("read {printed}")))
        }
        for (at, note) in notes.drain(..) {
            // An absent option, such as a missing :target, uses its parent.
            let at = [&[key.clone()], at.as_slice()].concat();
            let place = (1..=at.len())
                .rev()
                .find_map(|len| locations.get(&at[..len]))
                .ok_or("missing source position")?;
            origins.push(format!("{}:{place}: {note}", path.display()))
        }
    }
    if !paths.is_empty() {
        let ordered = ["source-paths", "paths", "resource-paths"]
            .iter()
            .filter_map(|k| input.get(&kw(k)))
            .filter_map(|v| {
                if let Vector(entries) = v.unmeta() {
                    Some(entries)
                } else {
                    None
                }
            })
            .flatten()
            .filter(|v| paths.remove(*v))
            .cloned()
            .collect();
        put(&mut output, kw("paths"), Vector(ordered))?;
    }
    for (k, m) in [
        ("aliases", aliases),
        ("deps", deps),
        ("suss/builds", builds),
    ] {
        if !m.is_empty() {
            output.insert(kw(k), Map(m));
        }
    }
    let result = edn::print_pretty(&Map(output.clone())).map_err(|e| e.to_string())?;
    if parse(&result)? != output {
        return Err("imported data failed round trip".into());
    }
    Ok((result, origins))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn static_imports_keep_inputs_and_explain_foreign_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let prior =
            r#"{:custom/key 9 :suss/worlds {:app {:namespace app :wit "app.wit" :output "dist"}}}"#;
        fs::write(root.join("deps.edn"), prior).unwrap();
        for (file, source, expected, warning) in [
            (
                "shadow-cljs.edn",
                r#"{:source-paths ["z" "a"] :builds {:web {:target :browser :modules {:main {:entries [app]}} :output-dir "public" :devtools {}}}}"#,
                ":web",
                ":devtools",
            ),
            (
                "build.edn",
                r#"{:main app :output-dir "dist" :optimizations :advanced}"#,
                ":namespace app",
                ":optimizations",
            ),
            (
                "deps.cljs",
                r#"{:foreign-libs [{:file "one.js"}] :npm-deps {"one" "1"}}"#,
                ":custom/key",
                ":npm-deps",
            ),
            (
                "bb.edn",
                r#"{:tasks {package (build/pack {:target :web}) danger (shell "touch ran")} :deps {org/lib {:local/root "lib"}}}"#,
                ":exec-fn build/pack",
                "danger",
            ),
            (
                "project.clj",
                r#"(defproject sample "0" :dependencies ^:replace [[org/lib "1"]] :source-paths ["src"] :main ^:skip-aot app :hooks [danger])"#,
                ":mvn/version",
                ":hooks",
            ),
        ] {
            let path = root.join(file);
            fs::write(&path, source).unwrap();
            let result = preview(&path, Some("app")).unwrap();
            assert_eq!(preview(&path, Some("app")).unwrap(), result);
            let (edn, notes) = result;
            if file == "project.clj" {
                assert!(
                    edn.contains("[\"-m\" \"app\"]") && edn.contains("org/lib"),
                    "{edn}"
                );
            }
            assert!(
                edn.contains(expected) && edn.contains(":custom/key"),
                "{edn}"
            );
            assert!(
                notes
                    .iter()
                    .any(|n| n.contains(warning) && n.contains(":1:")),
                "{notes:?}"
            );
            assert_eq!(fs::read_to_string(path).unwrap(), source);
            assert_eq!(fs::read_to_string(root.join("deps.edn")).unwrap(), prior);
            assert!(!root.join("ran").exists());
        }
    }

    #[test]
    fn unsupported_settings_report_their_own_positions() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = r#"{:suss/worlds {:app {:namespace app :wit "app.wit" :output "dist"}}}"#;
        fs::write(dir.path().join("deps.edn"), manifest).unwrap();
        // Every unsupported setting starts its own line.
        for (file, source, expected) in [
            (
                "shadow-cljs.edn",
                r#"{:source-paths ["src"]
 :dependencies [[reagent "1.2.0"]
  [org/lib "1" :exclusions [org/other]]]
 :npm-deps {:install false}
 :dev-http {8080 "public"}
 :builds {:web {:target :browser :asset-path "/js"
   :js-options {:resolve {"react" {:target :global :global "React"}}}
   :compiler-options {:optimizations :advanced}
   :build-hooks [(app.build/hook)]
   :modules {:main {:init-fn app/start :prepend-js ";"}}}
  :server {:main server/start
   :target :node-script}
  :many {:target :browser :modules {:a {:entries [a]} :b {:entries [b]}}}}}"#,
                &[
                    (3, "unsupported dependency [org/lib"),
                    (4, "unsupported :npm-deps"),
                    (5, "unsupported :dev-http"),
                    (6, "unsupported :web setting :asset-path"),
                    (7, "unsupported :web setting :js-options"),
                    (8, "unsupported :web setting :compiler-options"),
                    (9, "unsupported :web setting :build-hooks"),
                    (10, "unsupported :web module setting :prepend-js"),
                    (12, "unsupported target for :server"),
                    (13, ":many needs one explicit entry"),
                ][..],
            ),
            (
                "build.edn",
                r#"{:main app
 :optimizations :advanced
 :target :nodejs
 :externs ["react.ext.js"]
 :closure-defines {goog.DEBUG false}
 :foreign-libs [{:file "a.js" :provides ["a"]}]
 :install-deps true
 :watch-fn app.build/changed}"#,
                &[
                    (2, "unsupported :optimizations"),
                    (3, "unsupported :target"),
                    (4, "unsupported :externs"),
                    (5, "unsupported :closure-defines"),
                    (6, "unsupported :foreign-libs"),
                    (7, "unsupported :install-deps"),
                    (8, "unsupported :watch-fn"),
                ],
            ),
            (
                "deps.cljs",
                r#"{:foreign-libs [{:file "a.js" :provides ["a"]}]
 :externs ["a.ext.js"]
 :npm-deps {"react" "19"}}"#,
                &[
                    (1, "unsupported :foreign-libs"),
                    (2, "unsupported :externs"),
                    (3, "unsupported :npm-deps"),
                ],
            ),
            (
                "bb.edn",
                r#"{:deps {org/lib {:mvn/version "1"}
  org/bad {:url "x"}}
 :pods {org/pod {:version "1"}}
 :min-bb-version "1.0"
 :tasks {:requires ([babashka.fs :as fs])
  build (app.build/run {:target :web})
  clean (shell "rm -rf target")
  spawn (babashka.process/process {:cmd "ls"})
  all {:depends [clean] :task (app.build/run {})}
  local (app.build/run {:dir (System/getenv "HOME")})}}"#,
                &[
                    (2, "unsupported dependency org/bad"),
                    (3, "unsupported :pods"),
                    (4, "unsupported :min-bb-version"),
                    (5, "unsupported task setting :requires"),
                    (7, "unsupported task clean"),
                    (8, "unsupported task spawn"),
                    (9, "unsupported task all"),
                    (10, "unsupported task local"),
                ],
            ),
            (
                "project.clj",
                r#"(defproject org/sample "0"
 :dependencies [[org/lib "1"]
  [org/native "1" :classifier "linux"]]
 :plugins [[lein-cljsbuild "1.1.8"]]
 :hooks [app.hooks]
 :middleware [app.plugin/middleware]
 :java-source-paths ["java"]
 :jvm-opts ["-Xmx1g"]
 :aot [app]
 :profiles {:dev {:source-paths ["dev"]}}
 :aliases {"ci" ["do" "test"]})"#,
                &[
                    (3, "unsupported dependency [org/native"),
                    (4, "unsupported :plugins"),
                    (5, "unsupported :hooks"),
                    (6, "unsupported :middleware"),
                    (7, "unsupported :java-source-paths"),
                    (8, "unsupported :jvm-opts"),
                    (9, "unsupported :aot"),
                    (10, "unsupported :profiles"),
                    (11, "unsupported :aliases"),
                ],
            ),
        ] {
            let path = dir.path().join(file);
            fs::write(&path, source).unwrap();
            let (output, notes) = preview(&path, Some("app")).unwrap();
            for (line, message) in expected {
                let origin = format!("{}:{line}:", path.display());
                assert!(
                    notes
                        .iter()
                        .any(|n| n.starts_with(&origin) && n.contains(message)),
                    "{file}:{line} {message}: {notes:#?}"
                );
            }
            // No unsupported setting is dropped silently or carried over.
            let unsupported = notes
                .iter()
                .filter(|n| n.contains("unsupported") || n.contains("needs one"));
            assert_eq!(unsupported.count(), expected.len(), "{notes:#?}");
            for foreign in ["npm", "foreign", "hooks", "shell", "advanced", "native"] {
                assert!(!output.contains(foreign), "{output}");
            }
        }
        // Reject code and host reader syntax in every position.
        let path = dir.path().join("project.clj");
        for value in [
            "~(slurp \"version\")",
            "[(System/getenv \"HOME\")]",
            "{:a #=(spit \"ran\" 1)}",
            "[#\"regex\"]",
        ] {
            fs::write(&path, format!("(defproject a \"0\"\n :jvm-opts {value})")).unwrap();
            assert!(preview(&path, None).is_err(), "{value}");
            assert!(!dir.path().join("ran").exists());
        }
    }

    #[test]
    fn annotated_paths_and_every_entry_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project.clj");
        fs::write(
            &path,
            "(defproject a \"1\" :source-paths ^:replace [\"cljc\"] :resource-paths [\"res\"])",
        )
        .unwrap();
        let (output, _) = preview(&path, None).unwrap();
        assert!(output.contains(r#":paths ["cljc" "res"]"#), "{output}");
        let path = dir.path().join("shadow-cljs.edn");
        for (module, single) in [
            (":entries [app.core] :init-fn app.core/init", true),
            (":entries [^:dev/always app.core] :init-fn app.core/init", true),
            (":entries [app.preload app.core] :init-fn app.core/init", false),
            (":entries [app.extra] :init-fn app.core/init", false),
        ] {
            let source = format!("{{:builds {{:app {{:target :browser :modules {{:main {{{module}}}}}}}}}}}");
            fs::write(&path, source).unwrap();
            let (_, notes) = preview(&path, None).unwrap();
            let entry = if single { "entry app.core" } else { "needs one explicit entry" };
            assert!(notes.iter().any(|n| n.contains(entry)), "{module}: {notes:#?}");
        }
    }

    #[test]
    fn dynamic_and_conflicting_imports_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project.clj");
        fs::write(
            &path,
            "(defproject sample \"0\"\n :source-paths (system/get-property \"dir\"))",
        )
        .unwrap();
        assert!(preview(&path, None).unwrap_err().contains("2:16: dynamic"));
        fs::write(&path, "(defproject sample \"0\" :source-paths [\"src\"])").unwrap();
        fs::write(dir.path().join("deps.edn"), "{:paths [\"other\"]}").unwrap();
        assert!(
            preview(&path, None)
                .unwrap_err()
                .contains("conflicting setting :paths, deps.edn or an earlier setting has [\"other\"] and the import has [\"src\"]")
        );
        fs::write(&path, "#=(spit \"ran\" \"bad\")").unwrap();
        assert!(preview(&path, None).is_err());
    }
}
