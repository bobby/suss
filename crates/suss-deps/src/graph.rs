//! Breadth-first dependency expansion. A local library has one immutable
//! identity for resolution (its canonical project root) but mutable contents.
use super::{Basis, Layers, Manifest, Root, Value, edn, parse, physical};
use crate::git::{Cache, Checkout, Pin};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

type Exclusions = BTreeSet<Value>;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct Library {
    /// Declared Git source, so a transitive selection stays traceable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Project directory inside the Git checkout, when not its root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deps_root: Option<PathBuf>,
    pub root: PathBuf,
    pub manifest: PathBuf,
    pub revision: Option<String>,
    pub digest: Option<String>,
    pub paths: Vec<PathBuf>,
    /// Dependencies of a JVM-only library that Suss could not resolve, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
}

impl Library {
    /// Whether a source root holds anything Suss can use. A JVM-only library
    /// resolves, so that a project can share its deps.edn with the JVM.
    pub fn usable(&self) -> bool {
        fn any(directory: &Path) -> bool {
            let Ok(entries) = std::fs::read_dir(directory) else { return false };
            entries.flatten().any(|entry| {
                let path = entry.path();
                // This file only names the readers of tags.
                if entry.file_name() == "data_readers.cljc" { return false; }
                match path.extension().and_then(|extension| extension.to_str()) {
                    Some("cljc" | "sus" | "wit" | "wasm") => true,
                    _ => path.is_dir() && !path.is_symlink() && any(&path),
                }
            })
        }
        self.paths.iter().any(|path| any(path))
    }
}

#[derive(Debug, Serialize)]
pub struct Decision {
    pub path: Vec<String>,
    pub parent: Option<String>,
    pub library: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub reason: &'static str,
}

#[derive(Debug, Default)]
pub struct Graph {
    pub libraries: BTreeMap<String, Library>,
    pub trace: Vec<Decision>,
    pub(crate) roots: Vec<Root>,
    pub inputs: BTreeMap<PathBuf, String>,
}

fn entries<'a>(data: &'a Manifest, key: &str) -> Result<Option<&'a Manifest>, String> {
    match data.get(&Value::keyword(key)).map(Value::unmeta) {
        Some(Value::Map(entries)) => Ok(Some(entries)),
        None => Ok(None),
        _ => Err(format!(":{key} must be a map")),
    }
}

fn name(key: &Value) -> Result<String, String> {
    if !matches!(key.unmeta(), Value::Symbol(_)) {
        return Err(":deps requires library symbols".into());
    }
    edn::print(key).map_err(|e| e.to_string())
}

#[derive(Debug, Clone)]
struct Selection {
    jar: Option<crate::maven::Source>,
    root: PathBuf,
    checkout: Option<Checkout>,
}

/// What one request asked for, as reported in the trace.
#[derive(Default)]
struct Declared {
    revision: Option<String>,
    url: Option<String>,
    tag: Option<String>,
}

impl Selection {
    fn declared(&self) -> Declared {
        match (&self.checkout, &self.jar) {
            (Some(git), _) => Declared {
                revision: Some(git.revision.clone()),
                url: Some(git.remote.clone()),
                tag: git.tag.clone(),
            },
            (None, Some(jar)) => Declared {
                revision: jar.version.clone(),
                ..Default::default()
            },
            _ => Declared::default(),
        }
    }

    /// Whether this version replaces the other. None when the two have no
    /// version order, such as local projects.
    fn supersedes(&self, other: &Self) -> Result<Option<bool>, String> {
        if let (Some(a), Some(b)) = (&self.checkout, &other.checkout) {
            if a.revision == b.revision {
                return Err(format!(
                    "conflicting :deps/root {} and {} at Git revision {}",
                    self.root.display(),
                    other.root.display(),
                    a.revision
                ));
            }
            if a.descends_from(b)? {
                return Ok(Some(true));
            }
            if b.descends_from(a)? {
                return Ok(Some(false));
            }
            return Err(format!(
                "divergent Git revisions {} and {}",
                a.revision, b.revision
            ));
        }
        let (Some(a), Some(b)) = (&self.jar, &other.jar) else {
            return Ok(None);
        };
        let numeric = |jar: &crate::maven::Source| {
            let version = jar.version.as_ref()?;
            let parts = version.split('.').map(|part| part.parse::<u64>().ok());
            let mut parts = parts.collect::<Option<Vec<_>>>()?;
            // Maven orders 1.0 and 1.0.0 as the same release.
            while parts.last() == Some(&0) {
                parts.pop();
            }
            Some(parts)
        };
        match (numeric(a), numeric(b)) {
            (Some(a), Some(b)) => Ok(Some(a > b)),
            _ => {
                Err("conflicting Maven versions require numeric releases or :override-deps".into())
            }
        }
    }
}

#[derive(Default)]
struct Resolver<'a> {
    cache: Option<&'a Cache>,
    pins: BTreeMap<Pin, Checkout>,
    // One commit reached through two URL spellings is still one source.
    commits: BTreeMap<(String, String), Checkout>,
    previous: BTreeMap<String, Selection>,
    selected: BTreeMap<String, Selection>,
    // Versions kept even when only a superseded version leads to them.
    kept: BTreeMap<String, Selection>,
    // Paths and accumulated exclusions that last requested each version.
    requests: BTreeMap<(String, PathBuf), (usize, Vec<Request>)>,
    order: BTreeMap<String, usize>,
    pass: usize,
}

type Request = (Vec<String>, Exclusions);

impl Resolver<'_> {
    fn acquire(
        &mut self,
        lib: &str,
        data: &Manifest,
        base: &Path,
        coord: &Manifest,
        parent: Option<&Checkout>,
    ) -> Result<Selection, String> {
        let maven = crate::maven::Context {
            data,
            cache: self.cache,
        };
        let pom = coord.get(&Value::keyword("deps/manifest")) == Some(&Value::keyword("pom"));
        if let Some(manifest) = coord.get(&Value::keyword("deps/manifest")) {
            if !pom && *manifest != Value::keyword("deps") {
                return Err("unsupported :deps/manifest, expected :deps or :pom".into());
            }
        }
        let select = |source: crate::maven::Source| Selection {
            root: source.root.clone(),
            checkout: None,
            jar: Some(source),
        };
        let is_git = ["git/url", "git/sha", "git/tag", "sha", "tag"]
            .iter()
            .any(|k| coord.contains_key(&Value::keyword(k)));
        let local = coord.get(&Value::keyword("local/root"));
        if let Some(Value::String(version)) = coord.get(&Value::keyword("mvn/version")) {
            if is_git
                || local.is_some()
                || coord.keys().any(|k| {
                    !["mvn/version", "deps/manifest", "exclusions"]
                        .iter()
                        .any(|opt| *k == Value::keyword(opt))
                })
            {
                return Err("unsupported Maven options or conflicting coordinate kinds".into());
            }
            return Ok(select(maven.acquire(lib, version)?));
        }
        if (is_git && local.is_some()) || coord.contains_key(&Value::keyword("mvn/version")) {
            return Err("unsupported or conflicting dependency coordinate kinds".into());
        }
        let (mut root, checkout) = if is_git {
            let pin = Pin::parse(lib, coord)?;
            if parent.is_some()
                && (pin.url.starts_with("file:") || Path::new(&pin.url).is_absolute())
            {
                return Err("Git dependency cannot request a host file repository".into());
            }
            let checkout = match self.pins.get(&pin) {
                Some(existing) => existing.clone(),
                None => {
                    let fetched = self
                        .cache
                        .ok_or("missing Git cache directory")?
                        .acquire(&pin)?;
                    let mut fetched = self
                        .commits
                        .entry((lib.to_owned(), fetched.revision.clone()))
                        .or_insert(fetched)
                        .clone();
                    // Report the coordinate this request declared.
                    fetched.remote = pin.url.clone();
                    fetched.tag = pin.tag.clone();
                    self.pins.insert(pin, fetched.clone());
                    fetched
                }
            };
            (checkout.root.clone(), Some(checkout))
        } else if let Some(Value::String(path)) = local {
            let root = physical(&base.join(path))?;
            if let Some(parent) = parent {
                if Path::new(path).is_absolute() || !root.starts_with(&parent.root) {
                    return Err(":local/root escapes Git checkout".into());
                }
            }
            (root, parent.cloned())
        } else {
            return Err("unresolved dependency, expected :local/root or :git/sha".into());
        };
        if let Some(sub) = coord.get(&Value::keyword("deps/root")) {
            let Value::String(sub) = sub else {
                return Err(":deps/root must be a relative path".into());
            };
            let child = physical(&root.join(sub))?;
            if !Path::new(sub).is_relative() || !child.starts_with(&root) {
                return Err(":deps/root escapes dependency".into());
            }
            root = child;
        }
        if root.is_file() && root.extension().is_some_and(|e| e == "jar") {
            return Ok(select(maven.local(&root)?));
        }
        if pom {
            if checkout.is_some() {
                return Err("Git-hosted :pom source paths unsupported, use a source JAR".into());
            }
            return Ok(select(maven.pom(root)?));
        }
        if !root.is_dir() {
            return Err(format!(
                "expected a project directory at {}",
                root.display()
            ));
        }
        Ok(Selection {
            root,
            checkout,
            jar: None,
        })
    }

    fn select(&mut self, lib: &str, candidate: Selection) -> Result<Selection, String> {
        let winner = self
            .selected
            .entry(lib.into())
            .or_insert_with(|| self.kept.get(lib).unwrap_or(&candidate).clone());
        if winner.root != candidate.root {
            match candidate.supersedes(winner)? {
                Some(true) => *winner = candidate.clone(),
                Some(false) => (),
                None => {
                    return Err(format!(
                        "conflicting local roots {} and {}",
                        candidate.root.display(),
                        winner.root.display()
                    ));
                }
            }
        }
        // Expand a single version per pass. Rebuilding from the top whenever
        // the selected version changes drops dependencies of superseded pins.
        Ok(self.previous.entry(lib.into()).or_insert(candidate).clone())
    }
}

struct Edge {
    ancestors: Vec<String>,
    base: PathBuf,
    key: Value,
    coord: Value,
    excluded: Exclusions,
    checkout: Option<Checkout>,
    kept: Option<Selection>,
}

impl Resolver<'_> {
    // tools.deps replaces a superseded version in place and keeps the winner,
    // even if the superseded version supplied the only path to it. Rebuilding
    // from the top loses that path and alternates between the two versions.
    // Keep one library at a time, the first discovered. Later ones may only
    // alternate because of it.
    fn keep_alternating(&mut self, cycle: &[BTreeMap<String, Selection>]) -> Result<bool, String> {
        let libs = cycle.iter().flat_map(|s| s.keys()).collect::<BTreeSet<_>>();
        let mut libs = libs.into_iter().collect::<Vec<_>>();
        libs.sort_by_key(|lib| self.order.get(*lib));
        for lib in libs {
            let mut versions = cycle.iter().filter_map(|state| state.get(lib));
            let Some(mut newest) = versions.next() else {
                continue;
            };
            let mut alternates = false;
            for version in versions {
                if version.root == newest.root {
                    continue;
                }
                if let Some(newer) = version.supersedes(newest)? {
                    alternates = true;
                    if newer {
                        newest = version;
                    }
                }
            }
            if alternates && self.kept.get(lib).is_none_or(|k| k.root != newest.root) {
                self.kept.insert(lib.clone(), newest.clone());
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Graph {
    pub(crate) fn resolve(basis: &Basis, cache: Option<&Cache>) -> Result<Self, String> {
        let mut resolver = Resolver {
            cache,
            ..Default::default()
        };
        let mut states: Vec<BTreeMap<String, Selection>> = vec![];
        loop {
            resolver.pass += 1;
            let graph = Self::expand(basis, &mut resolver);
            let next = std::mem::take(&mut resolver.selected);
            if next.iter().all(|(k, v)| {
                resolver
                    .previous
                    .get(k)
                    .is_some_and(|old| old.root == v.root)
            }) {
                return graph;
            }
            let same = |state: &BTreeMap<String, Selection>| {
                state.len() == next.len()
                    && state
                        .iter()
                        .all(|(k, v)| next.get(k).is_some_and(|n| n.root == v.root))
            };
            let repeated = states.iter().position(same);
            if resolver.pass > 128
                || match repeated {
                    Some(start) => !resolver.keep_alternating(&states[start..])?,
                    None => false,
                }
            {
                return Err(format!(
                    "dependency selection did not converge, pin one of {} directly",
                    next.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            let mut next = next;
            if repeated.is_some() {
                states.clear();
                for (lib, version) in &resolver.kept {
                    if next.contains_key(lib) {
                        next.insert(lib.clone(), version.clone());
                    }
                }
            }
            states.push(next.clone());
            resolver.previous = next;
        }
    }

    fn expand(basis: &Basis, resolver: &mut Resolver<'_>) -> Result<Self, String> {
        let mut graph = Self::default();
        let Some(direct) = entries(&basis.data, "deps")? else {
            return Ok(graph);
        };
        let overrides = entries(&basis.args, "override-deps")?;
        let defaults = entries(&basis.args, "default-deps")?;
        let mut queue: VecDeque<_> = direct
            .iter()
            .map(|(k, v)| Edge {
                ancestors: vec![],
                base: basis.project_root.clone(),
                key: k.clone(),
                coord: v.clone(),
                excluded: Exclusions::new(),
                checkout: None,
                kept: None,
            })
            .collect();
        let mut expanded = BTreeMap::<String, (Vec<Exclusions>, Manifest)>::new();
        // A later edge can supersede an earlier pin. Only errors on the
        // converged graph are authoritative, including missing children.
        let mut failure = None;
        // Expand a kept winner from the paths that chose it, only when no live
        // path requests it. Those paths carry their own exclusions.
        let mut superseded = BTreeMap::<String, Vec<Edge>>::new();
        loop {
            if queue.is_empty() {
                while let Some((lib, edges)) = superseded.pop_first() {
                    if !graph.libraries.contains_key(&lib) {
                        queue.extend(edges);
                        break;
                    }
                }
            }
            let Some(edge) = queue.pop_front() else {
                break;
            };
            if let Some(parent) = edge.ancestors.last().filter(|_| edge.kept.is_none()) {
                if resolver
                    .selected
                    .get(parent)
                    .is_some_and(|winner| winner.root != edge.base)
                {
                    continue;
                }
            }
            let result = (|| -> Result<(), String> {
                let lib = name(&edge.key)?;
                let position = resolver.order.len();
                resolver.order.entry(lib.clone()).or_insert(position);
                let mut path = edge.ancestors.clone();
                path.push(lib.clone());
                let mut record = |reason, source: Declared| {
                    graph.trace.push(Decision {
                        path: path.clone(),
                        parent: edge.ancestors.last().cloned(),
                        library: lib.clone(),
                        revision: source.revision,
                        url: source.url,
                        tag: source.tag,
                        reason,
                    })
                };
                if edge.excluded.contains(&edge.key) {
                    record("excluded", Declared::default());
                    return Ok(());
                }
                if !edge.ancestors.is_empty() && direct.contains_key(&edge.key) {
                    record("use-top", Declared::default());
                    return Ok(());
                }
                let context = |message: String| {
                    format!(":deps {lib} (from {}): {message}", edge.base.display())
                };
                let (coord, base, reason) = if let Some(v) = overrides
                    .and_then(|m| m.get(&edge.key))
                    .filter(|v| **v != Value::Nil)
                {
                    (v, &basis.project_root, "override")
                } else if edge.coord == Value::Nil {
                    let value = defaults
                        .and_then(|m| m.get(&edge.key))
                        .ok_or_else(|| context("missing default coordinate".into()))?;
                    (value, &basis.project_root, "default")
                } else {
                    (
                        &edge.coord,
                        &edge.base,
                        if edge.ancestors.is_empty() {
                            "new-top-dep"
                        } else {
                            "new-dep"
                        },
                    )
                };
                let Value::Map(coord) = coord.unmeta() else {
                    return Err(context("expected coordinate map".into()));
                };
                let parent = if matches!(reason, "default" | "override") {
                    None
                } else {
                    edge.checkout.as_ref()
                };
                if matches!(
                    lib.as_str(),
                    "org.clojure/clojure" | "org.clojure/clojurescript"
                ) {
                    let Some(Value::String(version)) = coord.get(&Value::keyword("mvn/version"))
                    else {
                        return Err(context("reserved platform library identity".into()));
                    };
                    if coord.len() != 1 || version.is_empty() {
                        return Err(context("platform libraries require only a version".into()));
                    }
                    record(
                        "platform-provided",
                        Declared {
                            revision: Some(version.clone()),
                            ..Default::default()
                        },
                    );
                    return Ok(());
                }
                let forced = edge.kept.is_some();
                let mut excluded = edge.excluded.clone();
                // A kept request already includes its own coordinate's exclusions.
                if let Some(values) = coord.get(&Value::keyword("exclusions")).filter(|_| !forced) {
                    let mut exclude = |item: &Value| {
                        name(item).map_err(context)?;
                        excluded.insert(item.clone());
                        Ok::<(), String>(())
                    };
                    match values.unmeta() {
                        Value::List(v) | Value::Vector(v) => v.iter().try_for_each(&mut exclude)?,
                        Value::Set(v) => v.iter().try_for_each(&mut exclude)?,
                        Value::Nil => (),
                        _ => {
                            return Err(context(
                                ":exclusions must be a collection of symbols".into(),
                            ));
                        }
                    }
                }
                let (selection, reason, declared) = if let Some(winner) = &edge.kept {
                    (winner.clone(), "newer-version", winner.declared())
                } else {
                    let candidate = resolver
                        .acquire(&lib, &basis.data, base, coord, parent)
                        .map_err(context)?;
                    let requested = candidate.clone();
                    let pass = resolver.pass;
                    let requests = resolver
                        .requests
                        .entry((lib.clone(), requested.root.clone()))
                        .or_insert((pass, vec![]));
                    if requests.0 != pass {
                        *requests = (pass, vec![]);
                    }
                    requests.1.push((edge.ancestors.clone(), excluded.clone()));
                    let winner = resolver.select(&lib, candidate).map_err(context)?;
                    if winner.root != requested.root {
                        record("older-version", requested.declared());
                        if resolver
                            .kept
                            .get(&lib)
                            .is_some_and(|k| k.root == winner.root)
                        {
                            let request = (lib.clone(), winner.root.clone());
                            superseded.entry(lib.clone()).or_insert_with(|| {
                                let requests = resolver.requests.get(&request);
                                requests
                                    .into_iter()
                                    .flat_map(|(_, requests)| requests)
                                    .map(|(ancestors, excluded)| Edge {
                                        ancestors: ancestors.clone(),
                                        base: edge.base.clone(),
                                        key: edge.key.clone(),
                                        coord: edge.coord.clone(),
                                        excluded: excluded.clone(),
                                        checkout: None,
                                        kept: Some(winner.clone()),
                                    })
                                    .collect()
                            });
                        }
                        return Ok(());
                    }
                    (winner, reason, requested.declared())
                };
                let revision = selection.declared().revision;
                let Selection {
                    root,
                    checkout,
                    jar,
                } = selection;
                if let Some(prev) = graph.libraries.get(&lib) {
                    if prev.root != root {
                        return Err(context(format!(
                            "conflicting local roots {} and {}",
                            prev.root.display(),
                            root.display()
                        )));
                    }
                    let (prior, _) = expanded.get_mut(&lib).expect("selected library");
                    // Keep actual incoming paths. Intersecting exclusions can
                    // admit a grandchild that no individual path permits.
                    if prior.iter().any(|seen| seen.is_subset(&excluded)) {
                        record("same-version", declared);
                        return Ok(());
                    }
                    prior.retain(|seen| !excluded.is_subset(seen));
                    prior.push(excluded.clone());
                    record("newly-included", declared);
                } else {
                    let (path, source) =
                        if let Some(model) = jar.as_ref().and_then(|j| j.pom.as_ref()) {
                            (root.join("pom.xml"), model.manifest.clone())
                        } else {
                            let path = root.join("deps.edn");
                            let source = fs::read_to_string(&path)
                                .map_err(|e| context(format!("{}: {e}", path.display())))?;
                            (path, source)
                        };
                    let layer =
                        parse(&source).map_err(|e| context(format!("{}: {e}", path.display())))?;
                    let data = Layers {
                        project: layer,
                        ..Default::default()
                    }
                    .resolve(&[])
                    .map_err(context)?
                    .data;
                    if let Some(prep) = super::prep::Preparation::read(&data).map_err(context)? {
                        prep.verify(&root).map_err(context)?;
                    }
                    let paths = super::project_paths(&root, &data).map_err(context)?;
                    if let Some(tree) = &checkout {
                        for path in &paths {
                            let relative = path
                                .strip_prefix(&tree.root)
                                .map_err(|_| context(":paths escapes Git checkout".into()))?;
                            let mut depth = 0;
                            for component in relative.components() {
                                match component {
                                    std::path::Component::Normal(_) => depth += 1,
                                    std::path::Component::CurDir => (),
                                    std::path::Component::ParentDir if depth > 0 => depth -= 1,
                                    _ => return Err(context(":paths escapes Git checkout".into())),
                                }
                            }
                        }
                    }
                    let mut project = Basis::project(&root, Some(&path), paths).map_err(context)?;
                    let children = entries(&data, "deps")
                        .map_err(context)?
                        .cloned()
                        .unwrap_or_default();
                    graph.libraries.insert(
                        lib.clone(),
                        Library {
                            url: checkout.as_ref().map(|c| c.remote.clone()),
                            tag: checkout.as_ref().and_then(|c| c.tag.clone()),
                            deps_root: checkout
                                .as_ref()
                                .and_then(|c| root.strip_prefix(&c.root).ok())
                                .filter(|p| !p.as_os_str().is_empty())
                                .map(Path::to_owned),
                            root: root.clone(),
                            manifest: path.clone(),
                            revision: revision.clone(),
                            digest: checkout
                                .as_ref()
                                .map(|c| c.digest.clone())
                                .or_else(|| jar.as_ref()?.digest.clone()),
                            paths: project.paths(),
                            skipped: match data.get(&Value::keyword("suss/skipped")) {
                                Some(Value::Vector(items)) => items.iter().filter_map(|item| match item {
                                    Value::String(text) => Some(text.clone()),
                                    _ => None,
                                }).collect(),
                                _ => vec![],
                            },
                        },
                    );
                    for item in &mut project.roots {
                        item.library = Some(lib.clone());
                        item.revision = revision.clone();
                    }
                    graph.roots.extend(project.roots);
                    let observed = jar
                        .as_ref()
                        .and_then(|j| j.pom.as_ref())
                        .map_or(source, |pom| pom.xml.clone());
                    graph.inputs.insert(path, observed);
                    expanded.insert(lib.clone(), (vec![excluded.clone()], children));
                    record(reason, declared);
                }
                for (key, value) in &expanded[&lib].1 {
                    queue.push_back(Edge {
                        ancestors: path.clone(),
                        base: root.clone(),
                        key: key.clone(),
                        coord: value.clone(),
                        excluded: excluded.clone(),
                        checkout: checkout.clone(),
                        kept: None,
                    });
                }
                Ok(())
            })();
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project(dir: &Path, name: &str, source: &str) {
        fs::create_dir_all(dir.join(name).join("src")).unwrap();
        fs::write(dir.join(name).join("deps.edn"), source).unwrap();
    }
    #[test]
    fn tools_deps_local_diamond_cycle_and_conflict() {
        // CLI 1.12.6.1673 create-basis, comparing only demo/* source roots.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        project(
            dir,
            "a",
            r#"{:deps {demo/c {:local/root "../c" :exclusions [demo/d]}}}"#,
        );
        project(dir, "b", r#"{:deps {demo/c {:local/root "../c"}}}"#);
        project(dir, "c", r#"{:deps {demo/d {:local/root "../d"}}}"#);
        project(dir, "d", r#"{:deps {demo/a {:local/root "../a"}}}"#);
        project(dir, "e", r#"{:deps {demo/c {:local/root "../d"}}}"#);
        let load = |names: &str| {
            let deps = names
                .split_whitespace()
                .map(|n| format!("demo/{n} {{:local/root \"{n}\"}}"))
                .collect::<Vec<_>>()
                .join(" ");
            Basis::from_edn(
                &dir.join("deps.edn"),
                &format!("{{:paths [] :deps {{{deps}}}}}"),
            )
        };
        for (names, expect) in [("a", "a c"), ("a b", "a b c d"), ("a e c", "a c e d")] {
            let basis = load(names).unwrap();
            let roots = basis
                .roots
                .iter()
                .map(|r| r.library.as_deref().unwrap().trim_start_matches("demo/"))
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(roots, expect);
        }
        assert!(load("a e").unwrap_err().contains("conflicting local roots"));
        let diamond = load("a b").unwrap();
        assert!(
            diamond
                .graph
                .trace
                .iter()
                .any(|d| d.reason == "newly-included")
        );
        assert!(diamond.graph.trace.iter().any(|d| d.reason == "excluded"));
        fs::write(dir.join("d/src/core.cljc"), "(ns core)").unwrap();
        let source = diamond.origin(&dir.join("d/src/core.cljc")).unwrap();
        assert_eq!(source.root.library.as_deref(), Some("demo/d"));
        assert!(diamond.render(Some(&source), false).is_ok());
        project(dir, "c", "{:deps []}");
        let error = load("a b").unwrap_err();
        assert!(
            error.contains("demo/c") && error.contains(":deps must be a map"),
            "{error}"
        );
    }
    #[test]
    fn exclusions_cannot_be_combined_into_a_nonexistent_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        project(
            dir,
            "a",
            r#"{:deps {demo/c {:local/root "../c" :exclusions [demo/d]}}}"#,
        );
        project(
            dir,
            "b",
            r#"{:deps {demo/c {:local/root "../c" :exclusions [demo/e]}}}"#,
        );
        project(dir, "c", r#"{:deps {demo/d {:local/root "../d"}}}"#);
        project(dir, "d", r#"{:deps {demo/e {:local/root "../e"}}}"#);
        let basis = Basis::from_edn(
            &dir.join("deps.edn"),
            r#"{:deps {demo/a {:local/root "a"} demo/b {:local/root "b"}}}"#,
        )
        .unwrap();
        let edge = basis
            .graph
            .trace
            .iter()
            .find(|e| e.library == "demo/d" && e.reason == "new-dep")
            .unwrap();
        assert_eq!(edge.path, ["demo/b", "demo/c", "demo/d"]);
        assert!(!basis.graph.libraries.contains_key("demo/e"));
    }

    #[test]
    fn nil_overrides_keep_declared_coordinates_and_exclusion_collections() {
        let tmp = tempfile::tempdir().unwrap();
        project(tmp.path(), "a", r#"{:deps {demo/c {:local/root "../c"}}}"#);
        project(tmp.path(), "c", "{}");
        for exclusions in ["[demo/c]", "#{demo/c}", "(demo/c)", "[]"] {
            for selected in [vec![], vec![Value::keyword("x")]] {
                let project = parse(
                    &r#"{:deps {demo/a {:local/root "a" :exclusions EXCLUSIONS}}
                    :aliases {:x {:override-deps {demo/a nil}}}}"#
                        .replace("EXCLUSIONS", exclusions),
                )
                .unwrap();
                let (basis, _) = Basis::from_layers(
                    tmp.path(),
                    None,
                    Layers {
                        project,
                        ..Default::default()
                    },
                    &selected,
                )
                .unwrap();
                assert_eq!(
                    basis.graph.libraries.contains_key("demo/c"),
                    exclusions == "[]"
                );
            }
        }
    }

    #[test]
    fn lookup_resources_and_reject_escaping_subprojects() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        project(&dir, "library", r#"{:paths ["src" "resources"]}"#);
        fs::create_dir(dir.join("library/resources")).unwrap();
        fs::write(dir.join("library/resources/marker"), "test").unwrap();
        let load = |source| Basis::from_edn(&dir.join("deps.edn"), source);
        let basis = load(r#"{:deps {demo/lib {:local/root "library"}}}"#).unwrap();
        assert_eq!(
            basis
                .resource(Path::new("marker"))
                .unwrap()
                .root
                .library
                .as_deref(),
            Some("demo/lib")
        );
        assert!(basis.resource(Path::new("../deps.edn")).is_err());
        assert!(
            load(r#"{:deps {demo/lib {:local/root "library" :deps/root ".."}}}"#)
                .unwrap_err()
                .contains("escapes")
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("library"), dir.join("duplicate")).unwrap();
            let alias = load(
                r#"{:deps {demo/a {:local/root "library"} demo/b {:local/root "duplicate"}}}"#,
            )
            .unwrap();
            assert_eq!(alias.paths(), basis.paths());
            std::os::unix::fs::symlink(
                dir.join("library/deps.edn"),
                dir.join("library/resources/outside"),
            )
            .unwrap();
            assert!(basis.resource(Path::new("outside")).is_err());
        }
    }
    #[test]
    fn nested_project_root_and_top_level_coordinate_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        project(
            dir,
            "mono/lib",
            r#"{:deps {demo/other {:local/root "absent"}} :aliases {:test {:extra-deps {bad/lib {}}}}}"#,
        );
        project(dir, "other", "{}");
        let layers=Layers{project:parse(r#"{:deps {demo/lib nil}
        :aliases {:dev {:default-deps {demo/lib {:local/root "mono" :deps/root "lib" :deps/manifest :deps}}
                        :override-deps {demo/other {:local/root "other"}}}}}"#).unwrap(),..Default::default()};
        let (basis, _) = Basis::from_layers(dir, None, layers, &[Value::keyword("dev")]).unwrap();
        assert_eq!(basis.graph.libraries.len(), 2);
        assert_eq!(
            basis.graph.libraries["demo/other"].root,
            dir.join("other").canonicalize().unwrap()
        );
        fs::remove_file(dir.join("other/deps.edn")).unwrap();
        assert!(
            Basis::from_edn(
                &dir.join("deps.edn"),
                r#"{:deps {demo/other {:local/root "other"}}}"#
            )
            .unwrap_err()
            .contains("other/deps.edn")
        );
    }
}
