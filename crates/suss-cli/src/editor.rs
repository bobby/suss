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

fn visit(
    node: &Value,
    entries: &mut Vec<Json>,
    targets: &mut BTreeMap<String, Option<suss_deps::Source>>,
    basis: &Basis,
) -> Result<(), String> {
    if let Value::Vector(items) = node {
        for item in items {
            visit(item, entries, targets, basis)?;
        }
        return Ok(());
    }
    let Value::Map(m) = node.unmeta() else {
        return Ok(());
    };
    if let (Some(op), Some(Value::Symbol(var))) = (field(node, "op"), field(node, "var")) {
        if let Some(ns) = &var.namespace {
            if !targets.contains_key(ns) {
                let source = locate_source_with_root(ns, &basis.paths(), 0..0)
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
            entries.push(json!({"op":edn::print(op).map_err(|e|e.to_string())?,"namespace":ns,"name":var.name,"span":span}));
        }
    }
    if let Some(Value::Vector(keys)) = field(node, "children") {
        for k in keys {
            if let Some(child) = m.get(k) {
                visit(child, entries, targets, basis)?;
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
        &mut entries,
        &mut targets,
        basis,
    )?;
    let Some(Value::String(path)) = field(&doc, "file") else {
        return Err("missing analysis file".into());
    };
    let report =
        json!({"version":1,"bindings":bindings,"file":path,"roots":basis.roots,"targets":targets,"entries":entries});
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
    let mut cmd = Command::new(tool);
    cmd.current_dir(&basis.project_root);
    match tool {
        "clj-kondo" => cmd.args(["--lang", "cljc", "--lint"]),
        "cljfmt" => cmd.args(["check", "--file-pattern", r"\.(clj[cs]?|sus)$"]),
        "clojure-lsp" => {
            if path.extension().is_some_and(|ext| ext == "sus") {
                return Err("clojure-lsp skips .sus files. Use analyze --index json or lint --tool clj-kondo".into());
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
