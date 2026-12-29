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
use suss_compile::{portable_macros::CompiledMacros, portable_repl, portable_session::{Session, SessionError}};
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
            ":apropos" if found.public && found.name.contains(query) => results.push(qualified),
            ":source" | ":doc" if found.name == query => {
                results.push(if command == ":source" {
                    format!("{}\n{}", heading(namespace, &found), found.source)
                } else {
                    describe(namespace, found)
                });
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

fn heading(namespace: &str, found: &Definition) -> String {
    format!("{namespace}/{} ({}:{}, {})", found.name, found.path.display(), found.line, found.revision)
}

fn describe(namespace: &str, found: Definition) -> String {
    let mut lines = vec![heading(namespace, &found)];
    lines.extend(found.arguments);
    lines.push(found.doc.unwrap_or_else(|| "No docstring".into()));
    lines.join("\n")
}

/// Every definition in the selected source files and bundled libraries.
fn every(basis: &suss_deps::Basis) -> Result<Vec<(String, Definition)>, String> {
    let mut names = BTreeSet::from(["suss.core".to_owned()]);
    names.extend(LIBRARIES.iter().map(|name| name.to_string()));
    for root in basis.paths().iter().filter(|root| root.is_dir()) {
        namespaces(root, root, "", &mut names)?;
    }
    let mut results = Vec::new();
    for namespace in names {
        // One unreadable file must not hide matches in the others.
        let found = definitions(basis, &namespace).unwrap_or_default();
        results.extend(found.into_iter().map(|d| (namespace.clone(), d)));
    }
    Ok(results)
}

/// Matching definitions in every selected source file and bundled library.
fn apropos(basis: &suss_deps::Basis, query: &str) -> Result<String, String> {
    if query.is_empty() {
        return Err(":apropos expects part of a name".into());
    }
    let matches = every(basis)?.into_iter().filter(|(_, d)| d.public && d.name.contains(query));
    Ok(matches.map(|(namespace, d)| format!("{namespace}/{}", d.name)).collect::<Vec<_>>().join("\n"))
}

/// The name of a `clojure.repl` helper that a lone form calls: qualified,
/// referred, or neither, unless the session defines the name itself.
fn helper<'a>(session: &Session, forms: &'a [Form]) -> Option<(&'a str, &'a Form, &'a [Form])> {
    let [form] = forms else { return None };
    let Kind::List(items) = &form.kind else {
        return None;
    };
    let (head, arguments) = items.split_first()?;
    let Kind::Symbol(name) = &head.kind else {
        return None;
    };
    let known = matches!(name.name.as_str(), "apropos" | "dir" | "doc" | "find-doc" | "pst" | "source");
    let ours = match session.qualify(name) {
        Some((namespace, _)) => matches!(namespace.as_str(), "clojure.repl" | "cljs.repl"),
        None => true,
    };
    (known && ours).then_some((name.name.as_str(), head, arguments))
}

/// Answer `(doc x)`, `(source x)`, `(dir x)`, `(apropos "x")` and
/// `(find-doc "x")` from the sources. `None` leaves the form to be evaluated,
/// which finds Vars defined at the prompt.
pub fn answer(basis: &suss_deps::Basis, session: &Session, forms: &[Form]) -> Result<Option<String>, String> {
    let Some((command, _, [argument])) = helper(session, forms) else {
        return Ok(None);
    };
    match (command, &argument.kind) {
        ("apropos", Kind::String(text)) => {
            lookup(basis, ":apropos", &String::from_utf16_lossy(text)).map(Some)
        }
        ("find-doc", Kind::String(text)) => find_doc(basis, &String::from_utf16_lossy(text)).map(Some),
        ("dir", Kind::Symbol(name)) if name.namespace.is_none() => {
            let member = suss_reader::Symbol { namespace: Some(name.name.clone()), name: "_".into() };
            let namespace = session.qualify(&member).map_or_else(|| name.name.clone(), |(namespace, _)| namespace);
            let Ok(found) = definitions(basis, &namespace) else {
                return Ok(None);
            };
            // The Vars of a loaded namespace include those that macros defined.
            if found.iter().any(|d| session.defines(&namespace, &d.name)) && namespace != "suss.core" {
                return Ok(None);
            }
            let names: BTreeSet<_> = found.into_iter().filter(|d| d.public).map(|d| d.name).collect();
            Ok(Some(names.into_iter().collect::<Vec<_>>().join("\n")))
        }
        ("doc" | "source", Kind::Symbol(name)) => {
            let (namespace, name) = session.qualify(name).ok_or_else(|| {
                format!("no source for {name}. It is undefined, or built into the compiler as defn and -> are")
            })?;
            match lookup(basis, &format!(":{command}"), &format!("{namespace}/{name}")) {
                Err(_) if namespace != "suss.core" && session.defines(&namespace, &name) => match command {
                    "doc" => Ok(None),
                    _ => Err(format!("no source for {namespace}/{name}. It is not in a source file, so it was probably defined at the prompt")),
                },
                found => found.map(Some),
            }
        }
        _ => Ok(None),
    }
}

/// The source to evaluate for a helper that needs no `require` first, as in
/// Clojure's `user` namespace, once `clojure.repl` is loaded.
fn qualified(session: &Session, source: &str, forms: &[Form]) -> Option<String> {
    let (_, head, _) = helper(session, forms)?;
    let Kind::Symbol(name) = &head.kind else { return None };
    if name.namespace.is_some() || session.qualify(name).is_some() {
        return None;
    }
    let (before, after) = source.split_at(head.span.start);
    Some(format!("{before}clojure.repl/{after}"))
}

/// Load `clojure.repl` for a helper used without requiring it, and return the
/// source to evaluate.
pub fn prepare(session: &mut Session, macros: &mut CompiledMacros, source: &str) -> Result<Option<String>, SessionError> {
    let forms = memory::read_forms(source, None).unwrap_or_default();
    let Some(source) = qualified(session, source, &forms) else {
        return Ok(None);
    };
    portable_repl::evaluate_compiled(session, macros, "(require 'clojure.repl)")?;
    Ok(Some(source))
}

/// Definitions whose name or docstring contains the text.
fn find_doc(basis: &suss_deps::Basis, query: &str) -> Result<String, String> {
    if query.is_empty() {
        return Err("find-doc expects some text".into());
    }
    let found = every(basis)?.into_iter().filter(|(_, d)| {
        d.public && d.doc.as_ref().is_some_and(|doc| doc.contains(query) || d.name.contains(query))
    });
    Ok(found.map(|(namespace, d)| describe(&namespace, d)).collect::<Vec<_>>().join("\n\n"))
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
    /// Not `defn-`, nor marked `^:private`.
    pub public: bool,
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

/// Whether metadata is `^:private` or a map with a true `:private`.
fn private(form: &Form) -> bool {
    let key = |form: &Form| matches!(&form.kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "private");
    match &form.kind {
        Kind::Map(entries) => entries.chunks_exact(2).any(|pair| key(&pair[0]) && matches!(pair[1].kind, Kind::Bool(true))),
        _ => key(form),
    }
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
        let public = head.name != "defn-" && !metadata.iter().any(private);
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
                public,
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
