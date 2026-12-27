//! Source selection and presentation. The compiled clojure.test library
//! executes every fixture, assertion and test body.
use lexopt::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use suss_reader::edn::{self, Value as Data};

#[derive(Debug, Default)]
pub struct Request {
    namespaces: BTreeSet<String>,
    focus: BTreeSet<String>,
    include: BTreeSet<String>,
    exclude: BTreeSet<String>,
    seed: Option<u32>,
    compile_fuel: Option<u64>,
    junit: Option<PathBuf>,
    watch: bool,
    pub roots: Vec<PathBuf>,
}

fn simple(name: &str) -> bool {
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
                if !simple(ns) || !simple(name) {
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
            Long("compile-fuel") if req.compile_fuel.is_none() => {
                req.compile_fuel = Some(parser.value()?.parse()?)
            }
            Long("seed") if req.seed.is_none() => req.seed = Some(parser.value()?.parse()?),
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
    if !req.include.is_disjoint(&req.exclude) {
        return Err("conflicting metadata filters".into());
    }
    Ok(req)
}

type Snapshot = BTreeMap<PathBuf, [u8; 32]>;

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
                Some("sus" | "cljc" | "clj")
            )
        {
            files.insert(path.clone(), Sha256::digest(fs::read(path)?).into());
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
        for file in files.keys() {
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

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| *c >= ' ' || matches!(c, '\n' | '\r' | '\t'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn report(cases: &[Case], junit: Option<&Path>) -> Result<i32, String> {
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
    let tests = cases.len();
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
    Ok(if tests == 0 {
        2
    } else if failures + errors == 0 {
        0
    } else {
        1
    })
}

pub fn run(req: Request, paths: Vec<PathBuf>) -> Result<i32, String> {
    let mut previous = None;
    loop {
        let files = snapshot(&paths)?;
        if previous.as_ref() != Some(&files) {
            let result = (|| {
                let names = req.discover(&files)?;
                if names.is_empty() {
                    return report(&[], req.junit.as_deref());
                }
                let source = req.script(&names)?;
                let result =
                    super::evaluate_source(paths.clone(), &source, None, None, req.compile_fuel)?;
                let cases: Vec<Case> =
                    edn::from_str(&result).map_err(|e| format!("invalid test results: {e}"))?;
                report(&cases, req.junit.as_deref())
            })();
            if !req.watch {
                return result;
            }
            if let Err(e) = result {
                eprintln!("Test error: {e}")
            }
            previous = Some(files);
            eprintln!("Watching source roots for changes");
        }
        std::thread::sleep(std::time::Duration::from_millis(750));
    }
}
