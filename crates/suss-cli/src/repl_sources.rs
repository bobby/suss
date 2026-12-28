//! Source navigation reads selected forms without loading or running a library.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use suss_compile::portable::{
    memory,
    resolve::locate_source_with_root,
    stdlib::{LIBRARIES, bundled},
};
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
    if command == ":apropos" && !argument.contains('/') {
        return apropos(basis, argument);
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
                    let mut lines = found.arguments;
                    lines.push(found.doc.unwrap_or_else(|| "No docstring".into()));
                    lines.join("\n")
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
        let core = matches!(namespace, "suss.core" | "clojure.core" | "cljs.core");
        return Err(if core {
            format!(
                "no source for {argument}. Core macros such as when are built into the compiler"
            )
        } else {
            format!("no source definition for {argument}")
        });
    }
    Ok(results.join("\n"))
}

/// Matching definitions in every selected source file and bundled library.
fn apropos(basis: &suss_deps::Basis, query: &str) -> Result<String, String> {
    if query.is_empty() {
        return Err(":apropos expects part of a name".into());
    }
    let mut names = BTreeSet::from(["suss.core".to_owned()]);
    names.extend(LIBRARIES.iter().map(|name| name.to_string()));
    for root in basis.paths().iter().filter(|root| root.is_dir()) {
        namespaces(root, root, "", &mut names)?;
    }
    let mut results = Vec::new();
    for namespace in names {
        // One unreadable file must not hide matches in the others.
        let found = definitions(basis, &namespace).unwrap_or_default();
        let matches = found.into_iter().filter(|d| d.name.contains(query));
        results.extend(matches.map(|d| format!("{namespace}/{}", d.name)));
    }
    Ok(results.join("\n"))
}

/// `(doc name)`, `(source name)` or `(apropos "text")`, alone or qualified with
/// `clojure.repl`, as a command and its argument.
fn form(forms: &[Form]) -> Option<(&'static str, &suss_reader::Symbol, Argument<'_>)> {
    let [form] = forms else { return None };
    let Kind::List(items) = &form.kind else {
        return None;
    };
    let [head, argument] = items.as_slice() else {
        return None;
    };
    let Kind::Symbol(head) = &head.kind else {
        return None;
    };
    if !matches!(
        head.namespace.as_deref(),
        None | Some("clojure.repl" | "cljs.repl")
    ) {
        return None;
    }
    let argument = match &argument.kind {
        Kind::Symbol(name) => Argument::Name(name),
        Kind::String(text) => Argument::Text(String::from_utf16_lossy(text)),
        _ => return None,
    };
    let command = match (head.name.as_str(), &argument) {
        ("doc", Argument::Name(_)) => ":doc",
        ("source", Argument::Name(_)) => ":source",
        ("apropos", Argument::Text(_)) => ":apropos",
        _ => return None,
    };
    Some((command, head, argument))
}

enum Argument<'a> {
    Name(&'a suss_reader::Symbol),
    Text(String),
}

/// Answer `(doc x)`, `(source x)` and `(apropos "x")` from the sources, unless
/// the session defines the name itself.
pub fn answer(
    basis: &suss_deps::Basis,
    session: &suss_compile::portable_session::Session,
    forms: &[Form],
) -> Result<Option<String>, String> {
    let Some((command, head, argument)) = form(forms) else {
        return Ok(None);
    };
    if head.namespace.is_none() && session.qualify(head).is_some() {
        return Ok(None);
    }
    let argument = match argument {
        Argument::Text(text) => text,
        Argument::Name(name) => {
            let (namespace, name) = session
                .qualify(name)
                .ok_or_else(|| {
                    format!("no source for {name}. It is undefined, or built into the compiler as defn and -> are")
                })?;
            format!("{namespace}/{name}")
        }
    };
    lookup(basis, command, &argument).map(Some)
}

#[derive(Clone)]
pub struct Definition {
    pub name: String,
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    /// The Git commit, `local` or `bundled`.
    pub revision: String,
    pub source: String,
    pub doc: Option<String>,
    pub arguments: Vec<String>,
}

/// The selected top-level forms of a namespace and where they came from.
fn read(
    basis: &suss_deps::Basis,
    namespace: &str,
) -> Result<(PathBuf, String, String, Vec<Form>), String> {
    let located = locate_source_with_root(namespace, &basis.paths(), 0..0);
    let (path, revision, source) = match (located, bundled(namespace).first()) {
        (Err(_), Some(&(path, text))) => (path.into(), "bundled".into(), text.to_owned()),
        (located, _) => {
            let found = located.map_err(|e| e.message)?;
            let origin = basis.origin_at(found.root_index, &found.relative_path)?;
            let path = origin.root.path.join(&origin.relative_path);
            let source = memory::read_source(&path).map_err(|e| e.to_string())?;
            (path, origin.root.revision.unwrap_or("local".into()), source)
        }
    };
    let forms = memory::read_forms(&source, None)
        .and_then(resolve_conditionals)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((path, revision, source, forms))
}

fn shipped(namespace: &str) -> Vec<Definition> {
    let mut found = Vec::new();
    for (path, text) in bundled(namespace) {
        let forms = memory::read_forms(text, None)
            .and_then(resolve_conditionals)
            .expect("readable bundled source");
        found.extend(select(path.into(), "bundled".into(), text, forms));
    }
    // A library's macro source can repeat its functions.
    let mut seen = BTreeSet::new();
    found.retain(|d| seen.insert(d.name.clone()));
    found
}

/// Bundled clojure.core definitions, read once.
pub fn core() -> &'static [Definition] {
    static CORE: std::sync::OnceLock<Vec<Definition>> = std::sync::OnceLock::new();
    CORE.get_or_init(|| shipped("suss.core"))
}

pub fn definitions(basis: &suss_deps::Basis, namespace: &str) -> Result<Vec<Definition>, String> {
    if !bundled(namespace).is_empty()
        && locate_source_with_root(namespace, &basis.paths(), 0..0).is_err()
    {
        return Ok(match namespace {
            "suss.core" | "clojure.core" | "cljs.core" => core().to_vec(),
            _ => shipped(namespace),
        });
    }
    let (path, revision, source, forms) = read(basis, namespace)?;
    Ok(select(path, revision, &source, forms))
}

fn string(form: &Form) -> Option<String> {
    match &form.kind {
        Kind::String(text) => Some(String::from_utf16_lossy(text)),
        _ => None,
    }
}

/// The `:doc` entry of a metadata or attribute map.
fn documented(form: &Form) -> Option<String> {
    let Kind::Map(entries) = &form.kind else {
        return None;
    };
    entries
        .chunks_exact(2)
        .find_map(|pair| match &pair[0].kind {
            Kind::Keyword(key) if key.namespace.is_none() && key.name == "doc" => string(&pair[1]),
            _ => None,
        })
}

fn select(path: PathBuf, revision: String, source: &str, forms: Vec<Form>) -> Vec<Definition> {
    let mut found = Vec::new();
    for form in forms {
        let Kind::List(items) = &form.kind else {
            continue;
        };
        let [head, name, rest @ ..] = items.as_slice() else {
            continue;
        };
        let metadata = &name.metadata;
        let (Kind::Symbol(head), Kind::Symbol(name)) = (&head.kind, &name.kind) else {
            continue;
        };
        if !matches!(
            head.name.as_str(),
            "def"
                | "defn"
                | "defn-"
                | "defmacro"
                | "defmulti"
                | "defonce"
                | "defprotocol"
                | "defrecord"
                | "deftype"
        ) {
            continue;
        }
        // `(defn f "doc" ...)`, `(defn f {:doc "doc"} ...)` or `^{:doc "doc"} f`.
        let written = match rest {
            [text, _, ..] => string(text).or_else(|| documented(text)),
            _ => None,
        };
        let doc = written.or_else(|| metadata.iter().find_map(documented));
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
        let define = |name: &str, form: &Form, doc, arguments| {
            let before = &source[..form.span.start];
            Definition {
                name: name.to_owned(),
                path: path.clone(),
                line: 1 + before.bytes().filter(|c| *c == b'\n').count(),
                column: 1 + before.rsplit('\n').next().unwrap_or("").chars().count(),
                revision: revision.clone(),
                source: text(form),
                doc,
                arguments,
            }
        };
        found.push(define(&name.name, &form, doc, arguments));
        if head.name != "defprotocol" {
            continue;
        }
        for method in rest {
            let Kind::List(parts) = &method.kind else {
                continue;
            };
            let Some(Kind::Symbol(name)) = parts.first().map(|f| &f.kind) else {
                continue;
            };
            let arities = parts.iter().filter(|f| matches!(f.kind, Kind::Vector(_)));
            let doc = parts.last().and_then(string);
            found.push(define(&name.name, method, doc, arities.map(text).collect()));
        }
    }
    found
}

/// Aliases and referred names in a namespace's `ns` form, each mapped to the
/// namespace that provides it.
pub fn requires(
    basis: &suss_deps::Basis,
    namespace: &str,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>), String> {
    let (_, _, _, forms) = read(basis, namespace)?;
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
