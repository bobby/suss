//! Source navigation reads selected forms without loading or running a library.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use suss_compile::portable::{memory, resolve::locate_source_with_root};
use suss_reader::forms::{Form, Kind, resolve_conditionals};

pub fn lookup(basis: &suss_deps::Basis, command: &str, argument: &str) -> Result<String, String> {
    if command == ":complete" && !argument.contains('/') {
        let mut names = BTreeSet::new();
        for root in basis.paths() {
            if root.is_dir() {
                namespaces(&root, &root, argument, &mut names)?;
            }
        }
        return Ok(names.into_iter().collect::<Vec<_>>().join("\n"));
    }
    let (namespace, query) = argument
        .split_once('/')
        .ok_or_else(|| format!("{command} expects namespace/name"))?;
    let mut results = Vec::new();
    for found in definitions(basis, namespace)? {
        let qualified = format!("{namespace}/{}", found.name);
        match command {
            ":complete" if found.name.starts_with(query) => results.push(qualified),
            ":apropos" if found.name.contains(query) => results.push(qualified),
            ":source" | ":doc" if found.name == query => {
                let content = if command == ":source" {
                    found.source
                } else {
                    found.doc.unwrap_or_else(|| "No docstring".into())
                };
                results.push(format!(
                    "{qualified} ({}:{}, {})\n{content}",
                    found.path.display(),
                    found.line,
                    found.revision
                ));
            }
            _ => (),
        }
    }
    if results.is_empty() && matches!(command, ":source" | ":doc") {
        return Err(format!("no source definition for {argument}"));
    }
    Ok(results.join("\n"))
}

pub struct Definition {
    pub name: String,
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    /// The Git commit, or `local`.
    pub revision: String,
    pub source: String,
    pub doc: Option<String>,
    pub arguments: Vec<String>,
}

/// The selected top-level forms of a namespace and where they came from.
fn read(
    basis: &suss_deps::Basis,
    namespace: &str,
) -> Result<(suss_deps::Source, String, Vec<Form>), String> {
    let found = locate_source_with_root(namespace, &basis.paths(), 0..0).map_err(|e| e.message)?;
    let origin = basis.origin_at(found.root_index, &found.relative_path)?;
    let path = origin.root.path.join(&origin.relative_path);
    let source = memory::read_source(&path).map_err(|e| e.to_string())?;
    let forms = memory::read_forms(&source, None)
        .and_then(resolve_conditionals)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((origin, source, forms))
}

pub fn definitions(basis: &suss_deps::Basis, namespace: &str) -> Result<Vec<Definition>, String> {
    let (origin, source, forms) = read(basis, namespace)?;
    let mut found = Vec::new();
    for form in forms {
        let Kind::List(items) = &form.kind else {
            continue;
        };
        let [head, name, rest @ ..] = items.as_slice() else {
            continue;
        };
        let (Kind::Symbol(head), Kind::Symbol(name)) = (&head.kind, &name.kind) else {
            continue;
        };
        if !matches!(
            head.name.as_str(),
            "def" | "defn" | "defn-" | "defmacro" | "defonce" | "defprotocol" | "defrecord"
        ) {
            continue;
        }
        let doc = match rest {
            [text, _, ..] => match &text.kind {
                Kind::String(text) => Some(String::from_utf16_lossy(text)),
                _ => None,
            },
            _ => None,
        };
        let text = |form: &Form| source[form.span.clone()].to_owned();
        let arguments = if matches!(head.name.as_str(), "defn" | "defn-" | "defmacro") {
            match rest.iter().find(|f| matches!(f.kind, Kind::Vector(_))) {
                Some(only) => vec![text(only)],
                None => rest
                    .iter()
                    .filter_map(|f| match &f.kind {
                        Kind::List(arity) => arity.first(),
                        _ => None,
                    })
                    .filter(|f| matches!(f.kind, Kind::Vector(_)))
                    .map(text)
                    .collect(),
            }
        } else {
            Vec::new()
        };
        let before = &source[..form.span.start];
        found.push(Definition {
            name: name.name.clone(),
            path: origin.root.path.join(&origin.relative_path),
            line: 1 + before.bytes().filter(|c| *c == b'\n').count(),
            column: 1 + before.rsplit('\n').next().unwrap_or("").chars().count(),
            revision: origin.root.revision.clone().unwrap_or("local".into()),
            source: text(&form),
            doc,
            arguments,
        });
    }
    Ok(found)
}

/// Aliases and referred names in a namespace's `ns` form, each mapped to the
/// namespace that provides it.
pub fn requires(
    basis: &suss_deps::Basis,
    namespace: &str,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>), String> {
    let (_, _, forms) = read(basis, namespace)?;
    let (mut aliases, mut referred) = (BTreeMap::new(), BTreeMap::new());
    let clauses = forms.iter().find_map(|form| match &form.kind {
        Kind::List(items) if matches!(&items.first()?.kind, Kind::Symbol(s) if s.name == "ns") => {
            Some(items)
        }
        _ => None,
    });
    for clause in clauses.into_iter().flatten() {
        let Kind::List(clause) = &clause.kind else {
            continue;
        };
        for spec in clause {
            let Kind::Vector(spec) = &spec.kind else {
                continue;
            };
            let Some(Kind::Symbol(target)) = spec.first().map(|f| &f.kind) else {
                continue;
            };
            for option in spec[1..].chunks_exact(2) {
                let Kind::Keyword(key) = &option[0].kind else {
                    continue;
                };
                match (key.name.as_str(), &option[1].kind) {
                    ("as" | "as-alias", Kind::Symbol(alias)) => {
                        aliases.insert(alias.name.clone(), target.name.clone());
                    }
                    ("refer", Kind::Vector(names)) => {
                        for name in names {
                            if let Kind::Symbol(name) = &name.kind {
                                referred.insert(name.name.clone(), target.name.clone());
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
    }
    Ok((aliases, referred))
}

fn namespaces(
    root: &Path,
    dir: &Path,
    prefix: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), String> {
    for item in dir.read_dir().map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let ty = item.file_type().map_err(|e| e.to_string())?;
        let path = item.path();
        if ty.is_dir() {
            namespaces(root, &path, prefix, out)?;
        }
        if !ty.is_file()
            || !matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("sus" | "cljc" | "cljs")
            )
        {
            continue;
        }
        let name = path
            .strip_prefix(root)
            .unwrap()
            .with_extension("")
            .iter()
            .map(|p| p.to_string_lossy().replace('_', "-"))
            .collect::<Vec<_>>()
            .join(".");
        if name.starts_with(prefix) && !name.chars().any(char::is_control) {
            out.insert(name);
        }
    }
    Ok(())
}
