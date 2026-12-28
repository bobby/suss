//! Machine-readable evidence from the ordinary reader, analyzer and compiled test runner.
use lexopt::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;
use suss_compile::{
    build_cache::inputs,
    portable_analyze::{Emit, analyze_located},
};
use suss_deps::Basis;
use suss_reader::edn::{self, Value};

mod problem;

#[derive(Debug)]
pub struct Request {
    name: String,
    tests: bool,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
}

pub fn parse(parser: &mut lexopt::Parser) -> Result<Request, lexopt::Error> {
    let (mut name, mut tests, mut fuel) = (None, false, None);
    let mut compile_fuel = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Short('n') | Long("namespace") if name.is_none() => {
                name = Some(parser.value()?.string()?)
            }
            Long("test") => tests = true,
            Long("compile-fuel") if compile_fuel.is_none() => {
                compile_fuel = Some(parser.value()?.parse()?)
            }
            Long("fuel") if fuel.is_none() => fuel = Some(parser.value()?.parse()?),
            other => return Err(other.unexpected()),
        }
    }
    let name = name.ok_or("compatibility requires -n NAMESPACE")?;
    if !crate::test_runner::simple(&name) {
        return Err("invalid namespace".into());
    }
    Ok(Request {
        name,
        tests,
        fuel,
        compile_fuel,
    })
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    if let Value::Map(m) = value.unmeta() {
        if let Some(v) = m.get(&Value::keyword(key)) {
            return Ok(v);
        }
    }
    Err(format!("missing analyzer field :{key}"))
}

fn definitions(document: &Value) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let Value::Map(envs) = field(field(document, "global-env")?, "namespaces")? else {
        return Err("invalid analyzer namespaces".into());
    };
    for env in envs.values() {
        let Value::Map(defs) = field(env, "defs")? else {
            return Err("invalid analyzer declarations".into());
        };
        for def in defs.values() {
            names.insert(edn::print(field(def, "var")?).map_err(|e| e.to_string())?);
        }
    }
    Ok(names)
}

impl Request {
    pub fn run(&self, basis: Result<Basis, String>) -> Result<(), String> {
        let mut report = json!({
            "schema":1, "namespace":self.name, "libraries":null,
            "resolution":"pending", "reading":"not-run", "analysis":"not-run",
            "compilation":"not-run","execution":"not-run","tests":null,
            "discoveredNamespaces":null,"analyzedRuntimeDefinitions":null,
            "emittedRuntimeDefinitions":null
        });
        let mut stage = "resolution";
        let result: Result<(), String> = (|| {
            let basis = basis?;
            report["libraries"] = json!(basis.graph.libraries);
            basis.check_dependencies()?;
            let paths = basis.paths();
            let located =
                suss_compile::portable::resolve::locate_source_with_root(&self.name, &paths, 0..0)
                    .map_err(|e| e.to_string())?;
            let source = basis.origin_at(located.root_index, &located.relative_path)?;
            let selected_path = source.root.path.join(&source.relative_path);
            report["source"] = json!(source);
            report[stage] = json!("passed");
            stage = "reading";
            // Only read here. Turning forms into data rejects `::name`, whose
            // namespace is unknown until analysis.
            let text = suss_compile::portable::memory::read_source(&selected_path)
                .map_err(|e| e.to_string())?;
            suss_compile::portable::memory::read_forms(&text, None).map_err(|e| e.to_string())?;
            report[stage] = json!("passed");
            stage = "analysis";
            let (doc, observations) = inputs::record(|| {
                analyze_located(
                    None,
                    Some(&self.name),
                    &paths,
                    Emit::Hir,
                    self.compile_fuel.or(self.fuel),
                    &[],
                )
            });
            let mut namespaces = BTreeSet::from([self.name.clone()]);
            let mut files = vec![];
            let mut warnings = missing_bodies(&text, &source)?;
            for (path, digest) in observations.files {
                if !matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("cljc" | "cljs" | "sus")
                ) {
                    continue;
                }
                if let Ok(origin) = basis.origin(&path) {
                    let name = origin
                        .relative_path
                        .with_extension("")
                        .iter()
                        .map(|v| v.to_string_lossy().replace('_', "-"))
                        .collect::<Vec<_>>()
                        .join(".");
                    namespaces.insert(name);
                    if origin.relative_path != source.relative_path
                        || origin.root.path != source.root.path
                    {
                        if let Ok(text) = suss_compile::portable::memory::read_source(&path) {
                            if let Ok(missing) = missing_bodies(&text, &origin) {
                                warnings.extend(missing);
                            }
                        }
                    }
                    files.push(json!({"origin":origin,"sha256":digest}));
                }
            }
            report["discoveredNamespaces"] = json!(namespaces);
            report["sources"] = json!(files);
            report["warnings"] = json!(warnings);
            let doc = doc.map_err(|failure| {
                report["problem"] = problem::describe(&failure, &basis);
                failure.message
            })?;
            let definitions = definitions(&doc)?;
            report["analyzedRuntimeDefinitions"] = json!(definitions);
            report["counts"] = json!({"discoveredNamespaces":namespaces.len(), "analyzedRuntimeDefinitions":definitions.len(), "emittedRuntimeDefinitions":null});
            report[stage] = json!("passed");
            if self.tests {
                stage = "testRun";
                report["compilation"] = json!("unknown");
                report["execution"] = json!("unknown");
                let (cases, output) =
                    crate::test_runner::probe(&paths, &self.name, self.fuel, self.compile_fuel, None, None)?;
                report["compilation"] = json!("passed");
                report["execution"] = json!("passed");
                let mut passes = 0;
                let mut failures = 0;
                let mut errors = 0;
                for (_, n, problems) in &cases {
                    passes += n;
                    for (kind, _) in problems {
                        match kind.as_str() {
                            "fail" => failures += 1,
                            "error" => errors += 1,
                            _ => return Err("unknown clojure.test result".into()),
                        }
                    }
                }
                let count = crate::test_runner::count(&cases);
                report["tests"] = json!({"count":count,"assertions":passes+failures+errors,"failures":failures,"errors":errors,"cases":cases,"output":output});
                if count == 0 && failures + errors == 0 {
                    return Err("empty test selection".into());
                }
                if failures + errors > 0 {
                    return Err("tests failed".into());
                }
                report[stage] = json!("passed");
            }
            Ok(())
        })();
        if let Err(error) = &result {
            report[stage] = json!("failed");
            report["diagnostic"] = json!(error);
            if matches!(stage, "reading" | "analysis") && report["problem"].is_null() {
                report["guidance"] = json!(
                    "Use :suss or :default implementations. Move JVM or JavaScript APIs behind reader conditionals and supply portable compiled macros."
                );
            }
        }
        println!("{report}");
        result
    }
}

// Ordinary conditional omission is valid. Only warn when the entire value
// or single-arity implementation consists of an omitted conditional.
fn missing_bodies(
    text: &str,
    origin: &suss_deps::Source,
) -> Result<Vec<serde_json::Value>, String> {
    use suss_reader::forms::{Kind, resolve_conditionals};
    let mut warnings = vec![];
    let forms =
        suss_compile::portable::memory::read_forms(text, None).map_err(|e| e.to_string())?;
    for form in forms {
        let Kind::List(parts) = &form.kind else {
            continue;
        };
        let [head, name, rest @ ..] = parts.as_slice() else {
            continue;
        };
        let (Kind::Symbol(head), Kind::Symbol(name)) = (&head.kind, &name.kind) else {
            continue;
        };
        if !matches!(
            head.namespace.as_deref(),
            None | Some("clojure.core" | "suss.core")
        ) {
            continue;
        }
        let body = match head.name.as_str() {
            "def"
                if rest.len() == 1
                    || (rest.len() == 2 && matches!(rest[0].kind, Kind::String(_))) =>
            {
                rest.last()
            }
            "defn" | "defn-" | "defmacro" => rest
                .iter()
                .position(|x| matches!(x.kind, Kind::Vector(_)))
                .filter(|i| i + 2 == rest.len())
                .and_then(|_| rest.last()),
            _ => None,
        };
        let Some(body) = body else { continue };
        if !matches!(body.kind, Kind::Conditional(_))
            || !resolve_conditionals(vec![body.clone()])
                .map_err(|e| e.to_string())?
                .is_empty()
        {
            continue;
        }
        warnings.push(
            json!({"origin":origin, "definition":name.name,"bytes":[body.span.start,body.span.end],
            "line":1 + text[..body.span.start].bytes().filter(|c|*c == b'\n').count(),
            "message":"No selected implementation. Supply a portable :suss or :default branch."}),
        );
    }
    Ok(warnings)
}
