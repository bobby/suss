//! Source selection and presentation. The compiled clojure.test library
//! executes every fixture, assertion and test body.
use lexopt::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use suss_compile::build_cache::inputs;
use suss_reader::edn::{self, Value as Data};

#[derive(Debug, Default)]
pub struct Request {
    namespaces: BTreeSet<String>,
    focus: BTreeSet<String>,
    include: BTreeSet<String>,
    exclude: BTreeSet<String>,
    seed: Option<u32>,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
    junit: Option<PathBuf>,
    watch: bool,
    pub roots: Vec<PathBuf>,
    pub build: Option<String>,
    pub graph: Option<std::sync::Arc<crate::live::Graph>>,
}

pub(crate) fn simple(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-?!*+".contains(&c))
        && !name.contains("..")
        && !name.ends_with('.')
        && !matches!(name, "nil" | "true" | "false")
}

pub fn parse(parser: &mut lexopt::Parser) -> Result<Request, lexopt::Error> {
    let mut req = Request::default();
    while let Some(arg) = parser.next()? {
        match arg {
            Short('n') | Long("namespace") => {
                let ns = parser.value()?.string()?;
                if !simple(&ns) {
                    return Err("expected test namespace".into());
                }
                req.namespaces.insert(ns);
            }
            Short('v') | Long("var") => {
                let v = parser.value()?.string()?;
                let (ns, name) = v.split_once('/').ok_or("--var requires namespace/name")?;
                // The runner compares names as data, so any Var name is safe.
                if !simple(ns)
                    || name.is_empty()
                    || name.contains(|c: char| c.is_whitespace() || "()[]{}\"`~@^;,\\".contains(c))
                {
                    return Err("invalid test Var".into());
                }
                req.namespaces.insert(ns.into());
                req.focus.insert(v);
            }
            Long(option @ ("include" | "exclude")) => {
                let include = option == "include";
                let arg = parser.value()?.string()?;
                let key = arg.strip_prefix(':').unwrap_or(&arg);
                if !simple(key) {
                    return Err("expected a metadata keyword".into());
                }
                if include {
                    req.include.insert(key.into());
                } else {
                    req.exclude.insert(key.into());
                }
            }
            Long("fuel") if req.fuel.is_none() => req.fuel = Some(parser.value()?.parse()?),
            Long("compile-fuel") if req.compile_fuel.is_none() => {
                req.compile_fuel = Some(parser.value()?.parse()?)
            }
            Long("seed") if req.seed.is_none() => req.seed = Some(parser.value()?.parse()?),
            Long("build") if req.build.is_none() => req.build = Some(parser.value()?.string()?),
            Long("watch") => req.watch = true,
            Long("junit") if req.junit.is_none() => {
                let out = PathBuf::from(parser.value()?);
                if out.extension().is_none_or(|ext| ext != "xml") {
                    return Err("--junit requires a .xml output path".into());
                }
                req.junit = Some(out);
            }
            other => return Err(other.unexpected()),
        }
    }
    if req.watch && req.build.is_some() {
        return Err("restart test --build after changing providers".into());
    }
    if !req.include.is_disjoint(&req.exclude) {
        return Err("conflicting metadata filters".into());
    }
    Ok(req)
}

type Snapshot = BTreeSet<PathBuf>;

fn scan(path: &Path, files: &mut Snapshot) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            scan(&path, files)?;
        } else if ty.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("sus" | "cljc" | "cljs")
            )
        {
            files.insert(path);
        }
    }
    Ok(())
}

fn snapshot(paths: &[PathBuf]) -> Result<Snapshot, String> {
    let mut files = Snapshot::new();
    for path in paths {
        if path.try_exists().map_err(|e| e.to_string())? {
            scan(path, &mut files).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(files)
}

impl Request {
    fn discover(&self, files: &Snapshot) -> Result<BTreeSet<String>, String> {
        if !self.namespaces.is_empty() {
            return Ok(self.namespaces.clone());
        }
        let mut names = BTreeSet::new();
        for file in files {
            if !file
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().ends_with("_test"))
            {
                continue;
            }
            let Some(rel) = self
                .roots
                .iter()
                .filter_map(|root| file.strip_prefix(root).ok())
                .min_by_key(|p| p.components().count())
            else {
                continue;
            };
            let ns = rel
                .with_extension("")
                .iter()
                .map(|s| s.to_string_lossy().replace('_', "-"))
                .collect::<Vec<_>>()
                .join(".");
            if !simple(&ns) {
                return Err(format!("invalid test namespace path {}", file.display()));
            }
            names.insert(ns);
        }
        Ok(names)
    }

    fn script(&self, names: &BTreeSet<String>) -> Result<String, String> {
        let requires = names
            .iter()
            .map(|n| format!("[{n}]"))
            .collect::<Vec<_>>()
            .join(" ");
        let names = names.iter().cloned().collect::<Vec<_>>().join(" ");
        let keywords =
            |keys: &BTreeSet<String>| Data::Vector(keys.iter().map(|s| Data::keyword(s)).collect());
        let focus = Data::Set(self.focus.iter().cloned().map(Data::String).collect());
        let print = |data| edn::print(&data).map_err(|e| e.to_string());
        Ok(format!(
            "(ns user (:require [clojure.test :as t] {requires}))\n{}\n(run-suite '[{names}] {} {} {} {})",
            include_str!("test_runner.sus"),
            print(focus)?,
            print(keywords(&self.include))?,
            print(keywords(&self.exclude))?,
            self.seed
                .map(|n| n.to_string())
                .unwrap_or_else(|| "nil".into())
        ))
    }
}

type Case = (String, u64, Vec<(String, String)>);

type Suite = (Vec<Case>, String);

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| *c >= ' ' || matches!(c, '\n' | '\r' | '\t'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn report((cases, output): &Suite, junit: Option<&Path>) -> Result<i32, String> {
    let (mut passed, mut failures, mut errors) = (0, 0, 0);
    let (mut failed_cases, mut error_cases) = (0, 0);
    let mut xml = String::new();
    for (id, count, problems) in cases {
        let (ns, name) = id
            .split_once('/')
            .ok_or("invalid clojure.test Var identity")?;
        passed += count;
        println!("Testing {id}");
        xml.push_str(&format!(
            "<testcase classname=\"{}\" name=\"{}\">",
            escape(ns),
            escape(name)
        ));
        for (kind, message) in problems {
            let tag = match kind.as_str() {
                "fail" => {
                    failures += 1;
                    "failure"
                }
                "error" => {
                    errors += 1;
                    "error"
                }
                _ => return Err("unexpected clojure.test result".into()),
            };
            println!("{} in {id}: {message}", kind.to_uppercase());
            xml.push_str(&format!("<{tag}>{}</{tag}>", escape(message)));
        }
        if problems.iter().any(|(k, _)| k == "error") {
            error_cases += 1
        } else if !problems.is_empty() {
            failed_cases += 1
        }
        xml.push_str("</testcase>\n");
    }
    if !output.is_empty() {
        print!("{output}");
        xml.push_str(&format!("<system-out>{}</system-out>\n", escape(output)));
    }
    let tests = count(cases);
    println!(
        "Ran {tests} tests containing {} assertions.\n{failures} failures, {errors} errors.",
        passed + failures + errors
    );
    if let Some(path) = junit {
        let result = format!(
            "<testsuite name=\"suss\" tests=\"{tests}\" failures=\"{failed_cases}\" errors=\"{error_cases}\">\n{xml}</testsuite>\n"
        );
        fs::write(path, result).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(if failures + errors > 0 {
        1
    } else if tests == 0 {
        2
    } else {
        0
    })
}

/// Tests that ran. `(fixtures)` and `(namespace)` rows report problems outside
/// tests.
pub fn count(cases: &[Case]) -> usize {
    cases.iter().filter(|(id, _, _)| !id.contains("/(")).count()
}

fn execute(
    req: &Request,
    paths: &[PathBuf],
    names: &BTreeSet<String>,
    started: Option<super::Started<'_>>,
) -> Result<Suite, String> {
    if names.is_empty() {
        return Ok(Suite::default());
    }
    let source = req.script(names)?;
    // As for a script, only what the user asks for limits a test's evaluation.
    let compile_fuel = req.compile_fuel.or(req.fuel).or(Some(suss_compile::portable::DEFAULT_COMPILE_FUEL));
    let result = super::evaluate_source(
        paths.to_vec(),
        &source,
        None,
        req.fuel.or(Some(u64::MAX)),
        compile_fuel,
        None,
        true,
        req.graph.as_deref(),
        started,
        None,
    )?;
    edn::from_str(&result).map_err(|e| format!("invalid test results: {e}"))
}

fn failed(name: &str, error: String) -> Suite {
    let row = (
        format!("{name}/(namespace)"),
        0,
        vec![("error".into(), error)],
    );
    (vec![row], String::new())
}

/// Run every namespace in one session. If one cannot load, or exhausts its
/// fuel, run them separately so the others still report their results.
fn execute_all(req: &Request, paths: &[PathBuf], names: &BTreeSet<String>) -> Suite {
    let error = match execute(req, paths, names, None) {
        Ok(suite) => return suite,
        Err(error) => error,
    };
    if let Some(only) = names.first().filter(|_| names.len() == 1) {
        return failed(only, error);
    }
    let mut suite = Suite::default();
    for name in names {
        let (rows, output) = execute(req, paths, &BTreeSet::from([name.clone()]), None)
            .unwrap_or_else(|error| failed(name, error));
        suite.0.extend(rows);
        suite.1.push_str(&output);
    }
    suite
}

fn selection(req: &Request) -> Result<BTreeSet<String>, String> {
    if !req.namespaces.is_empty() {
        return Ok(req.namespaces.clone());
    }
    req.discover(&snapshot(&req.roots)?)
}

#[derive(Default)]
struct Watch {
    runs: BTreeMap<String, (inputs::Recorded, Result<Suite, String>)>,
    initialized: bool,
}

impl Watch {
    fn refresh(
        &mut self,
        names: &BTreeSet<String>,
        mut run: impl FnMut(&str) -> Result<Suite, String>,
    ) -> bool {
        let mut changed = !self.initialized || self.runs.len() != names.len();
        self.initialized = true;
        self.runs.retain(|name, _| names.contains(name));
        for name in names {
            if self
                .runs
                .get(name)
                .is_some_and(|(observed, _)| crate::watch::unchanged(observed))
            {
                continue;
            }
            let (result, observed) = inputs::record(|| run(name));
            self.runs.insert(name.clone(), (observed, result));
            changed = true;
        }
        changed
    }
}

pub fn run(req: Request, paths: Vec<PathBuf>) -> Result<i32, String> {
    if !req.watch {
        let suite = execute_all(&req, &paths, &selection(&req)?);
        for name in &req.focus {
            if !suite.0.iter().any(|(id, _, _)| id == name) {
                eprintln!("Warning: --var {name} did not run");
            }
        }
        return report(&suite, req.junit.as_deref());
    }
    // Record the actual resolution probes and reads from each compiled test
    // namespace. This includes macro inputs and missing source candidates.
    let mut watch = Watch::default();
    loop {
        let names = selection(&req)?;
        let changed = watch.refresh(&names, |name| {
            eprintln!("Running {name}");
            execute(&req, &paths, &BTreeSet::from([name.to_string()]), None)
        });
        if changed {
            let mut suite = Suite::default();
            for (name, (_, result)) in &watch.runs {
                let (rows, output) = match result {
                    Ok(suite) => suite.clone(),
                    Err(error) => failed(name, error.clone()),
                };
                suite.0.extend(rows);
                suite.1.push_str(&output);
            }
            report(&suite, req.junit.as_deref())?;
            eprintln!("Watching source roots for changes");
        }
        crate::watch::poll();
    }
}

#[test]
fn interrupts_end_a_test_that_never_returns() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("endless.cljc"),
        "(ns endless (:require [clojure.test :refer [deftest]])) (deftest t (loop [] (recur)))",
    )
    .unwrap();
    let result = probe(
        &[dir.path().into()],
        "endless",
        Some(u64::MAX / 4),
        None,
        None,
        Some(&|handles| {
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    handles.iter().for_each(|h| h.interrupt());
                }
            });
            true
        }),
    );
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn watch_tracks_dependencies_and_removed_tests() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = Watch::default();
    let mut names = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
    let dependency = dir.path().join("dep.cljc");
    fs::write(&dependency, "v1").unwrap();
    for ns in &names {
        fs::write(dir.path().join(ns), "v1").unwrap();
    }
    let mut refresh = |names: &BTreeSet<String>| {
        let mut ran = Vec::new();
        let changed = state.refresh(names, |ns| {
            ran.push(ns.to_string());
            let path = dir.path().join(ns);
            inputs::file(&path, &fs::read(&path).unwrap());
            if ns == "a" {
                inputs::file(&dependency, &fs::read(&dependency).unwrap());
            }
            Ok(Suite::default())
        });
        (changed, ran)
    };
    assert_eq!(refresh(&names).1, ["a", "b"]);
    assert!(!refresh(&names).0);
    fs::write(dependency.clone(), "v2").unwrap();
    assert_eq!(refresh(&names).1, ["a"]);
    fs::write(dir.path().join("b"), "v2").unwrap();
    assert_eq!(refresh(&names).1, ["b"]);
    names.remove("a");
    assert_eq!(refresh(&names), (true, vec![]));
    assert!(!state.runs.contains_key("a"));
}

pub(crate) fn probe(
    paths: &[PathBuf],
    ns: &str,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
    graph: Option<std::sync::Arc<crate::live::Graph>>,
    started: Option<super::Started<'_>>,
) -> Result<Suite, String> {
    let request = Request {
        graph,
        fuel,
        compile_fuel,
        ..Request::default()
    };
    execute(&request, paths, &BTreeSet::from([ns.to_string()]), started)
}
