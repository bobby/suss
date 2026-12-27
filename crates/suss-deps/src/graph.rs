//! Breadth-first dependency expansion. A local library has one immutable
//! identity for resolution (its canonical project root) but mutable contents.
use super::{Basis, Layers, Manifest, Root, Value, edn, parse, physical};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

type Exclusions = BTreeSet<Value>;

#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Library {
    pub root: PathBuf,
    pub manifest: PathBuf,
    pub revision: Option<String>,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Decision {
    pub parent: Option<String>,
    pub library: String,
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

fn local(base: &Path, coord: &Manifest) -> Result<PathBuf, String> {
    let Some(Value::String(path)) = coord.get(&Value::keyword("local/root")) else {
        return Err("unresolved dependency, expected :local/root".into());
    };
    if ["git/url", "git/sha", "mvn/version"]
        .iter()
        .any(|key| coord.contains_key(&Value::keyword(key)))
    {
        return Err("conflicting dependency coordinate kinds".into());
    }
    if let Some(manifest) = coord.get(&Value::keyword("deps/manifest")) {
        if *manifest != Value::keyword("deps") {
            return Err("unsupported :deps/manifest, expected :deps".into());
        }
    }
    let root = physical(&base.join(path))?;
    let root = match coord.get(&Value::keyword("deps/root")) {
        None => root,
        Some(Value::String(sub)) if Path::new(sub).is_relative() => {
            let child = physical(&root.join(sub))?;
            if !child.starts_with(&root) {
                return Err(":deps/root escapes dependency".into());
            }
            child
        }
        _ => return Err(":deps/root must be a relative path".into()),
    };
    if !root.is_dir() {
        return Err(format!(
            "expected a local project directory at {}",
            root.display()
        ));
    }
    Ok(root)
}

struct Edge {
    parent: Option<String>,
    base: PathBuf,
    key: Value,
    coord: Value,
    excluded: Exclusions,
}

impl Graph {
    pub(crate) fn resolve(basis: &Basis) -> Result<Self, String> {
        let mut graph = Self::default();
        let Some(direct) = entries(&basis.data, "deps")? else {
            return Ok(graph);
        };
        let overrides = entries(&basis.args, "override-deps")?;
        let defaults = entries(&basis.args, "default-deps")?;
        let mut queue: VecDeque<_> = direct
            .iter()
            .map(|(k, v)| Edge {
                parent: None,
                base: basis.project_root.clone(),
                key: k.clone(),
                coord: v.clone(),
                excluded: Exclusions::new(),
            })
            .collect();
        let mut expanded = BTreeMap::<String, (Exclusions, Manifest)>::new();
        while let Some(edge) = queue.pop_front() {
            let lib = name(&edge.key)?;
            let mut record = |reason| {
                graph.trace.push(Decision {
                    parent: edge.parent.clone(),
                    library: lib.clone(),
                    reason,
                })
            };
            if edge.excluded.contains(&edge.key) {
                record("excluded");
                continue;
            }
            if edge.parent.is_some() && direct.contains_key(&edge.key) {
                record("use-top");
                continue;
            }
            let context =
                |message: String| format!(":deps {lib} (from {}): {message}", edge.base.display());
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
                    if edge.parent.is_none() {
                        "new-top-dep"
                    } else {
                        "new-dep"
                    },
                )
            };
            let Value::Map(coord) = coord.unmeta() else {
                return Err(context("expected coordinate map".into()));
            };
            let root = local(base, coord).map_err(context)?;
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
                // Revisit children only when some exclusion no longer applies on
                // all incoming paths. This also terminates cycles.
                if prior.is_subset(&excluded) {
                    record("same-version");
                    continue;
                }
                prior.retain(|key| excluded.contains(key));
                excluded = prior.clone();
                record("newly-included");
            } else {
                let path = root.join("deps.edn");
                let source = fs::read_to_string(&path)
                    .map_err(|e| context(format!("{}: {e}", path.display())))?;
                let layer =
                    parse(&source).map_err(|e| context(format!("{}: {e}", path.display())))?;
                let data = Layers {
                    project: layer,
                    ..Default::default()
                }
                .resolve(&[])
                .map_err(context)?
                .data;
                if data.contains_key(&Value::keyword("deps/prep-lib")) {
                    return Err(context(
                        "unsupported :deps/prep-lib, prepare explicitly".into(),
                    ));
                }
                let paths = super::project_paths(&root, &data).map_err(context)?;
                let mut project = Basis::project(&root, Some(&path), paths).map_err(context)?;
                graph.libraries.insert(
                    lib.clone(),
                    Library {
                        root: root.clone(),
                        manifest: path.clone(),
                        revision: None,
                        paths: project.paths(),
                    },
                );
                for item in &mut project.roots {
                    item.library = Some(lib.clone());
                }
                graph.roots.extend(project.roots);
                graph.inputs.insert(path, source);
                let children = entries(&data, "deps")
                    .map_err(context)?
                    .cloned()
                    .unwrap_or_default();
                expanded.insert(lib.clone(), (excluded.clone(), children));
                record(reason);
            }
            for (key, value) in &expanded[&lib].1 {
                queue.push_back(Edge {
                    parent: Some(lib.clone()),
                    base: root.clone(),
                    key: key.clone(),
                    coord: value.clone(),
                    excluded: excluded.clone(),
                });
            }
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
