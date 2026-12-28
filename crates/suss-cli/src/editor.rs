//! Versioned editor projection over the compiler's selected HIR. Walk child
//! slots only, so quoted maps and discarded branches cannot become references.
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, path::Path, process::Command};
use suss_compile::{
    portable::resolve::locate_source_with_root,
    portable_analyze::{Emit, analyze_with_imports},
};
use suss_deps::Basis;
use suss_reader::{
    Symbol,
    edn::{self, Value},
};

fn field<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Map(m) = node.unmeta() else {
        return None;
    };
    m.get(&Value::keyword(key)).map(Value::unmeta)
}

/// A map field looked up by symbol, as namespace environments are keyed.
fn entry<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    let Value::Map(m) = node.unmeta() else {
        return None;
    };
    let found = |k: &Value| matches!(k.unmeta(), Value::Symbol(s) if s.namespace.is_none() && s.name == name);
    m.iter().find(|(k, _)| found(k)).map(|(_, v)| v.unmeta())
}

fn symbol(form: &Value) -> Option<&Symbol> {
    match form.unmeta() {
        Value::Symbol(symbol) => Some(symbol),
        _ => None,
    }
}

/// Vars that an intrinsic form defines or names without a `:var` child.
fn intrinsic(node: &Value, doc: &Value) -> Vec<(&'static str, String, String)> {
    let (Some(Value::Symbol(name)), Some(Value::List(form))) =
        (field(node, "intrinsic"), field(node, "form"))
    else {
        return Vec::new();
    };
    let Some(ns) = field(node, "env")
        .and_then(|env| field(env, "ns"))
        .and_then(symbol)
        .map(|s| s.name.clone())
    else {
        return Vec::new();
    };
    let form: Vec<_> = form.iter().collect();
    let Some(target) = form.get(1) else {
        return Vec::new();
    };
    let define = |name: &str| (":def", ns.clone(), name.to_owned());
    let refer = |form: &Value| {
        let name = symbol(form)?;
        let scope = field(doc, "global-env")
            .and_then(|env| field(env, "namespaces"))
            .and_then(|all| entry(all, &ns))?;
        let within = |key: &str, name: &str| field(scope, key).and_then(|m| entry(m, name));
        let (owner, var) = match &name.namespace {
            Some(alias) => {
                let owner = within("aliases", alias).and_then(symbol);
                (owner.map_or(alias, |s| &s.name).clone(), &name.name)
            }
            None => match within("refers", &name.name).and_then(symbol) {
                Some(var) => (var.namespace.clone()?, &var.name),
                None if within("defs", &name.name).is_some() => (ns.clone(), &name.name),
                None => ("suss.core".to_owned(), &name.name),
            },
        };
        Some((":var", owner, var.clone()))
    };
    match name.name.as_str() {
        "defprotocol" => {
            let methods = form[2..].iter().filter_map(|form| match form.unmeta() {
                Value::List(method) => method.iter().next().and_then(symbol),
                _ => None,
            });
            symbol(target)
                .into_iter()
                .chain(methods)
                .map(|s| define(&s.name))
                .collect()
        }
        "deftype" => symbol(target).map_or(Vec::new(), |s| {
            vec![define(&s.name), define(&format!("->{}", s.name))]
        }),
        // Its constructors are ordinary definitions in the expansion.
        "defrecord*" => symbol(target).map_or(Vec::new(), |s| vec![define(&s.name)]),
        "var" => refer(target).into_iter().collect(),
        "binding" => match target.unmeta() {
            Value::Vector(pairs) => pairs.iter().step_by(2).filter_map(refer).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn visit(
    node: &Value,
    doc: &Value,
    entries: &mut Vec<Json>,
    targets: &mut BTreeMap<String, Option<suss_deps::Source>>,
    basis: &Basis,
) -> Result<(), String> {
    if let Value::Vector(items) = node {
        for item in items {
            visit(item, doc, entries, targets, basis)?;
        }
        return Ok(());
    }
    let Value::Map(m) = node.unmeta() else {
        return Ok(());
    };
    let mut found = intrinsic(node, doc);
    if let (Some(Value::Keyword(op)), Some(Value::Symbol(var))) =
        (field(node, "op"), field(node, "var"))
    {
        if let Some(ns) = &var.namespace {
            let op = if op.name == "def" { ":def" } else { ":var" };
            found.push((op, ns.clone(), var.name.clone()));
        }
    }
    for (op, ns, name) in found {
        {
            if !targets.contains_key(&ns) {
                let source = locate_source_with_root(&ns, &basis.paths(), 0..0)
                    .ok()
                    .map(|located| basis.origin_at(located.root_index, &located.relative_path))
                    .transpose()?;
                targets.insert(ns.clone(), source);
            }
            let mut span = Json::Null;
            if let Some(source) = field(node, "suss/source") {
                for key in ["start", "end", "line", "column", "end-line", "end-column"] {
                    if let Some(n) = field(source, key) {
                        let number = edn::print(n)
                            .map_err(|e| e.to_string())?
                            .parse::<u64>()
                            .map_err(|_| format!("invalid position {key}"))?;
                        span[key] = json!(number);
                    }
                }
            }
            entries.push(json!({"op":op,"namespace":ns,"name":name,"span":span}));
        }
    }
    if let Some(Value::Vector(keys)) = field(node, "children") {
        for k in keys {
            if let Some(child) = m.get(k) {
                visit(child, doc, entries, targets, basis)?;
            }
        }
    }
    Ok(())
}

pub fn index(
    basis: &Basis,
    file: Option<&str>,
    ns: Option<&str>,
    fuel: Option<u64>,
    imports: &[Symbol],
    bindings: Vec<Json>,
    json: bool,
) -> Result<(), String> {
    let doc = analyze_with_imports(
        file.map(Path::new),
        ns,
        &basis.paths(),
        Emit::Hir,
        fuel,
        imports,
    )?;
    let mut targets = BTreeMap::new();
    let mut entries = Vec::new();
    visit(
        field(&doc, "asts").ok_or("missing analyzer ASTs")?,
        &doc,
        &mut entries,
        &mut targets,
        basis,
    )?;
    let Some(Value::String(path)) = field(&doc, "file") else {
        return Err("missing analysis file".into());
    };
    let report = json!({"version":1,"bindings":bindings,"file":path,"roots":basis.roots,"targets":targets,"entries":entries});
    println!(
        "{}",
        if json {
            report.to_string()
        } else {
            edn::to_string(&report).map_err(|e| e.to_string())?
        }
    );
    Ok(())
}

pub fn lint(basis: &Basis, tool: &str, file: &str) -> Result<(), String> {
    let path = Path::new(file)
        .canonicalize()
        .map_err(|e| format!("{file}: {e}"))?;
    if !path.is_file() {
        return Err("lint requires one regular file".into());
    }
    let root = basis
        .project_root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", basis.project_root.display()))?;
    // Tools run in the project root, so a relative path is enough. The prefix
    // keeps a file name such as -a.cljc from being an option.
    let path = path
        .strip_prefix(&root)
        .map(|path| Path::new(".").join(path))
        .unwrap_or(path);
    let mut cmd = Command::new(tool);
    cmd.current_dir(&root);
    match tool {
        "clj-kondo" => cmd.args(["--lang", "cljc", "--lint"]),
        "cljfmt" => cmd.args(["check", "--file-pattern", r"\.(clj[cs]?|sus)$"]),
        "clojure-lsp" => {
            if path.extension().is_some_and(|ext| ext == "sus") {
                return Err("clojure-lsp skips .sus files. Use analyze --index json or lint --tool clj-kondo".into());
            }
            // It splits --filenames at these and then reports no diagnostics.
            let text = path.to_string_lossy();
            if text.contains([',', ':']) || text.contains(char::is_whitespace) {
                return Err(format!(
                    "clojure-lsp cannot check {text}: its path contains a comma, colon or space. Use lint --tool clj-kondo"
                ));
            }
            // It also reports nothing for a file outside its source paths.
            let selected = basis
                .paths()
                .iter()
                .filter_map(|source| source.canonicalize().ok())
                .any(|source| {
                    root.join(&path)
                        .canonicalize()
                        .is_ok_and(|p| p.starts_with(source))
                });
            if !selected {
                return Err(format!(
                    "clojure-lsp cannot check {text}: it is outside the selected source paths. Select the alias that adds its directory, or use lint --tool clj-kondo"
                ));
            }
            let roots = edn::to_string(&basis.paths()).map_err(|e| e.to_string())?;
            cmd.args([
                "diagnostics",
                "--raw",
                "--settings",
                &format!("{{:source-paths {roots} :project-specs []}}"),
                "--filenames",
            ])
        }
        _ => return Err("expected --tool clj-kondo|clojure-lsp|cljfmt".into()),
    };
    let status = cmd
        .arg(path)
        .status()
        .map_err(|e| format!("cannot start {tool}: {e}. Install {tool} on PATH"))?;
    if !status.success() {
        return Err(format!("{tool} exited with {status}"));
    }
    Ok(())
}
