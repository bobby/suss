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
            return Err(format!("conflicting setting {}", show(&key)?));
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

fn project(source: &str, lein: bool) -> Result<(Manifest, BTreeMap<Value, String>), String> {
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
    let mut locations = BTreeMap::new();
    for pair in parts.chunks_exact(2) {
        let key = edn::read_one(&source[pair[0].span.clone()], &edn::Options::default())
            .map_err(|e| e.to_string())?;
        locations.insert(key, location(source, &pair[0]));
    }
    Ok((root, locations))
}

fn entry(opts: &Manifest) -> Option<Value> {
    if let Some(Symbol(ns)) = opts.get(&kw("main")) {
        return Some(Symbol(ns.clone()));
    }
    if let Some(Vector(entries)) = opts.get(&kw("entries")) {
        if let [Symbol(ns)] = entries.as_slice() {
            return Some(Symbol(ns.clone()));
        }
    }
    if let Some(Symbol(f)) = opts.get(&kw("init-fn")) {
        return f
            .namespace
            .as_deref()
            .map(|n| Symbol(suss_reader::Symbol::parse(n)));
    }
    None
}

fn build(
    name: &Value,
    opts: &Manifest,
    world: Option<&str>,
    out: &mut Manifest,
    notes: &mut Vec<String>,
) -> Result<(), String> {
    if !matches!(name, Keyword(_)) {
        return Err("build name must be a keyword".into());
    }
    let Some(ns) = entry(opts) else {
        notes.push(format!(
            "{} needs one explicit entry namespace",
            show(name)?
        ));
        return Ok(());
    };
    notes.push(format!("{} entry {}", show(name)?, show(&ns)?));
    let Some(world) = world else {
        notes.push("select --world to supply WIT and exports for a named build".into());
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

fn tasks(data: &Manifest, aliases: &mut Manifest, notes: &mut Vec<String>) -> Result<(), String> {
    for (name, task) in data {
        let Symbol(name) = name else {
            notes.push(format!("unsupported task setting {}", show(name)?));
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
        notes.push(format!(
            "unsupported task {name}, use a portable qualified function and literal argument map"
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
    let mut notes = vec![];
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
        let start = notes.len();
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
                        notes.push(format!("unsupported dependency {}", show(lib)?))
                    }
                }
            }
            (":dependencies", Vector(items)) => {
                for item in items {
                    if let Vector(pair) = item {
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
                    notes.push(format!("unsupported dependency {}", show(item)?))
                }
            }
            (":tasks", Map(m)) => tasks(m, &mut aliases, &mut notes)?,
            (":builds", Map(m)) => {
                for (id, v) in m {
                    let Map(opts) = v else {
                        return Err("expected build map".into());
                    };
                    if opts.get(&kw("target")) != Some(&kw("browser")) {
                        notes.push(format!("unsupported target for {}", show(id)?));
                        continue;
                    }
                    build(id, opts, world, &mut builds, &mut notes)?;
                    for k in opts.keys() {
                        if !matches!(
                            show(k)?.as_str(),
                            ":target" | ":entries" | ":main" | ":output-dir"
                        ) {
                            notes.push(format!("unsupported {} setting {}", show(id)?, show(k)?))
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
            _ => notes.push(format!("unsupported {printed}, preserved in original file")),
        }
        if notes.len() == start {
            notes.push(format!("read {printed}"))
        }
        for note in &mut notes[start..] {
            *note = format!(
                "{}:{}: {note}",
                path.display(),
                locations.get(key).ok_or("missing source position")?
            )
        }
    }
    if !paths.is_empty() {
        let ordered = ["source-paths", "paths", "resource-paths"]
            .iter()
            .filter_map(|k| input.get(&kw(k)))
            .filter_map(|v| {
                if let Vector(entries) = v {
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
    Ok((result, notes))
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
                r#"{:source-paths ["z" "a"] :builds {:web {:target :browser :entries [app] :output-dir "public" :devtools {}}}}"#,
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
                r#"(defproject sample "0" :dependencies [[org/lib "1"]] :source-paths ["src"] :main app :hooks [danger])"#,
                ":mvn/version",
                ":hooks",
            ),
        ] {
            let path = root.join(file);
            fs::write(&path, source).unwrap();
            let result = preview(&path, Some("app")).unwrap();
            assert_eq!(preview(&path, Some("app")).unwrap(), result);
            let (edn, notes) = result;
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
                .contains("conflicting setting :paths")
        );
        fs::write(&path, "#=(spit \"ran\" \"bad\")").unwrap();
        assert!(preview(&path, None).is_err());
    }
}
