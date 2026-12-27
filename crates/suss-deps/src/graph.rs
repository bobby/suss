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
    #[serde(skip)]
    pub(crate) remote: Option<String>,
    pub root: PathBuf,
    pub manifest: PathBuf,
    pub revision: Option<String>,
    pub digest: Option<String>,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Decision {
    pub path: Vec<String>,
    pub parent: Option<String>,
    pub library: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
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

#[derive(Default)]
struct Resolver<'a> {
    cache: Option<&'a Cache>,
    pins: BTreeMap<Pin, Checkout>,
    previous: BTreeMap<String, Selection>,
    selected: BTreeMap<String, Selection>,
}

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
            .or_insert_with(|| candidate.clone());
        if winner.root != candidate.root {
            match (&candidate.checkout, &winner.checkout) {
                (Some(a), Some(b)) if a.revision != b.revision => {
                    if a.descends_from(b)? {
                        *winner = candidate.clone()
                    } else if !b.descends_from(a)? {
                        return Err(format!(
                            "divergent Git revisions {} and {}",
                            a.revision, b.revision
                        ));
                    }
                }
                _ if candidate.jar.is_some() && winner.jar.is_some() => {
                    let numeric = |s: &Selection| {
                        s.jar.as_ref().and_then(|j|j.version.as_ref()).and_then(|v|v.split('.').map(|part|part.parse::<u64>().ok()).collect::<Option<Vec<_>>>()).ok_or("conflicting Maven versions require numeric releases or :override-deps")
                    };
                    if numeric(&candidate)? > numeric(winner)? {
                        *winner = candidate.clone()
                    }
                }
                _ => {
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
}

impl Graph {
    pub(crate) fn resolve(basis: &Basis, cache: Option<&Cache>) -> Result<Self, String> {
        let mut resolver = Resolver {
            cache,
            ..Default::default()
        };
        let mut states = BTreeSet::new();
        loop {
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
            let state = next
                .iter()
                .map(|(k, v)| (k.clone(), v.root.clone()))
                .collect::<Vec<_>>();
            if !states.insert(state) || states.len() > 128 {
                return Err("Git dependency selection did not converge".into());
            }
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
            })
            .collect();
        let mut expanded = BTreeMap::<String, (Vec<Exclusions>, Manifest)>::new();
        // A later edge can supersede an earlier pin. Only errors on the
        // converged graph are authoritative, including missing children.
        let mut failure = None;
        while let Some(edge) = queue.pop_front() {
            if let Some(parent) = edge.ancestors.last() {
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
                let mut path = edge.ancestors.clone();
                path.push(lib.clone());
                let mut record = |reason, revision| {
                    graph.trace.push(Decision {
                        path: path.clone(),
                        parent: edge.ancestors.last().cloned(),
                        library: lib.clone(),
                        revision,
                        reason,
                    })
                };
                if edge.excluded.contains(&edge.key) {
                    record("excluded", None);
                    return Ok(());
                }
                if !edge.ancestors.is_empty() && direct.contains_key(&edge.key) {
                    record("use-top", None);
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
                    record("platform-provided", Some(version.clone()));
                    return Ok(());
                }
                let candidate = resolver
                    .acquire(&lib, &basis.data, base, coord, parent)
                    .map_err(context)?;
                let revision = candidate
                    .checkout
                    .as_ref()
                    .map(|c| c.revision.clone())
                    .or_else(|| candidate.jar.as_ref()?.version.clone());
                let requested = candidate.root.clone();
                let Selection {
                    root,
                    checkout,
                    jar,
                } = resolver.select(&lib, candidate).map_err(context)?;
                if root != requested {
                    record("older-version", revision);
                    return Ok(());
                }
                let mut excluded = edge.excluded;
                if let Some(values) = coord.get(&Value::keyword("exclusions")) {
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
                        record("same-version", revision);
                        return Ok(());
                    }
                    prior.retain(|seen| !excluded.is_subset(seen));
                    prior.push(excluded.clone());
                    record("newly-included", revision);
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
                            remote: checkout.as_ref().map(|c| c.remote.clone()),
                            root: root.clone(),
                            manifest: path.clone(),
                            revision: revision.clone(),
                            digest: checkout
                                .as_ref()
                                .map(|c| c.digest.clone())
                                .or_else(|| jar.as_ref()?.digest.clone()),
                            paths: project.paths(),
                        },
                    );
                    for item in &mut project.roots {
                        item.library = Some(lib.clone());
                        item.revision = revision.clone();
                    }
                    graph.roots.extend(project.roots);
                    let observed = jar.as_ref().and_then(|j| j.pom.as_ref())
                        .map_or(source, |pom| pom.xml.clone());
                    graph.inputs.insert(path, observed);
                    expanded.insert(lib.clone(), (vec![excluded.clone()], children));
                    record(reason, revision);
                }
                for (key, value) in &expanded[&lib].1 {
                    queue.push_back(Edge {
                        ancestors: path.clone(),
                        base: root.clone(),
                        key: key.clone(),
                        coord: value.clone(),
                        excluded: excluded.clone(),
                        checkout: checkout.clone(),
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
