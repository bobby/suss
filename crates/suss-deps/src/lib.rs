//! Native project discovery and source identity. No compiler or runtime dependency.
pub mod contracts;
pub mod exec;
pub mod git;
mod graph;
mod maven;
mod lock;
pub mod migration;
pub mod importer;
pub mod readers;
pub mod prep;
pub mod templates;
pub use graph::{Decision, Graph, Library};
mod layers;
pub use layers::{Effective, Layers};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use suss_reader::edn::{self, Value};

#[derive(Debug)]
pub enum Project {
    Edn(PathBuf),
    Legacy(PathBuf),
    Defaults(PathBuf),
}

impl Project {
    pub fn discover(cwd: &Path, explicit: Option<&Path>) -> Result<Self, String> {
        let cwd = physical(cwd)?;
        if let Some(path) = explicit {
            let path = manifest_path(&cwd.join(path))?;
            return Ok(if path.extension().is_some_and(|ext| ext == "edn") {
                Self::Edn(path)
            } else {
                Self::Legacy(path)
            });
        }
        for dir in cwd.ancestors() {
            for name in ["deps.edn", "deps.sus"] {
                let candidate = dir.join(name);
                if candidate
                    .try_exists()
                    .map_err(|e| format!("{}: {e}", candidate.display()))?
                {
                    return Self::discover(&cwd, Some(&candidate));
                }
            }
        }
        Ok(Self::Defaults(cwd))
    }
}

// Resolve the directory, preserving the selected filename and parser even
// when a project links to a manifest stored under a different name.
fn manifest_path(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or("expected a project filename")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let selected = physical(parent)?.join(name);
    fs::metadata(&selected).map_err(|e| format!("{}: {e}", selected.display()))?;
    Ok(selected)
}

fn physical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub type Manifest = BTreeMap<Value, Value>;

pub fn parse(source: &str) -> Result<Manifest, String> {
    let form = edn::read_one(source, &edn::Options::default()).map_err(|e| e.to_string())?;
    match form.unmeta() {
        Value::Map(map) => Ok(map.clone()),
        _ => Err("expected an EDN map".into()),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct Root {
    pub path: PathBuf,
    pub local_root: PathBuf,
    pub manifest: Option<PathBuf>,
    pub library: Option<String>,
    pub revision: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Source {
    pub root: Root,
    pub relative_path: PathBuf,
}

#[derive(Debug)]
pub struct Basis {
    artifact_cache: Option<git::Cache>,
    pub project_root: PathBuf,
    pub manifest: Option<PathBuf>,
    pub data: Manifest,
    pub args: Manifest,
    pub selected: Vec<Value>,
    pub roots: Vec<Root>,
    pub graph: Graph,
}

fn project_paths(base: &Path, data: &Manifest) -> Result<Vec<PathBuf>, String> {
    let paths = match data.get(&Value::keyword("paths")).map(Value::unmeta) {
        None => vec![base.join("src")],
        Some(Value::Vector(paths)) => paths
            .iter()
            .enumerate()
            .map(|(index, item)| match item {
                Value::String(s) => Ok(base.join(s)),
                _ => Err(format!(":paths[{index}] must be a string")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(":paths must be a vector".into()),
    };
    Ok(paths)
}

impl Basis {
    pub fn load(path: &Path) -> Result<Self, String> {
        let path = manifest_path(path)?;
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_edn(&path, &source).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn from_edn(path: &Path, source: &str) -> Result<Self, String> {
        let data = parse(source)?;
        let base = path.parent().ok_or("missing manifest directory")?;
        Self::from_layers(
            base,
            Some(path),
            Layers {
                project: data,
                ..Default::default()
            },
            &[],
        )
        .map(|(basis, _)| basis)
    }

    pub fn from_layers(
        base: &Path,
        path: Option<&Path>,
        layers: Layers,
        selected: &[Value],
    ) -> Result<(Self, Vec<String>), String> {
        Self::from_layers_with_cache(base, path, layers, selected, None)
    }

    pub fn from_layers_with_cache(
        base: &Path,
        path: Option<&Path>,
        layers: Layers,
        selected: &[Value],
        cache: Option<&git::Cache>,
    ) -> Result<(Self, Vec<String>), String> {
        let Effective {
            data,
            args,
            warnings,
        } = layers.resolve(selected)?;
        if let Some(aliases) = data.get(&Value::keyword("aliases")) {
            if !matches!(aliases.unmeta(), Value::Map(_)) {
                return Err(":aliases must be a map".into());
            }
        }
        let paths = project_paths(base, &data)?;
        let mut basis = Self::project(base, path, paths)?;
        basis.artifact_cache = cache.cloned();
        basis.data = data;
        basis.args = args;
        basis.selected = selected.to_vec();
        basis.graph = Graph::resolve(&basis, cache)?;
        basis.append_libraries();
        Ok((basis, warnings))
    }

    pub fn project(
        base: &Path,
        manifest: Option<&Path>,
        paths: Vec<PathBuf>,
    ) -> Result<Self, String> {
        let mut result = Self {
            artifact_cache: None,
            project_root: base.into(),
            manifest: manifest.map(Path::to_owned),
            data: Manifest::new(),
            args: Manifest::new(),
            selected: vec![],
            roots: vec![],
            graph: Graph::default(),
        };
        result.replace_paths(paths)?;
        Ok(result)
    }

    pub fn replace_paths(&mut self, paths: Vec<PathBuf>) -> Result<(), String> {
        let mut roots = vec![];
        for path in paths {
            let path = match path.canonicalize() {
                Ok(p) if p.is_dir() => p,
                Ok(_) => return Err(format!(":paths {} is not a directory", path.display())),
                // Generated roots may appear after a build. Keep them for lookup probes.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => path,
                Err(e) => return Err(format!(":paths {}: {e}", path.display())),
            };
            let root = Root {
                path,
                local_root: self.project_root.clone(),
                manifest: self.manifest.clone(),
                library: None,
                revision: None,
            };
            if !roots.contains(&root) {
                roots.push(root)
            }
        }
        self.roots = roots;
        self.append_libraries();
        Ok(())
    }

    fn append_libraries(&mut self) {
        for root in &self.graph.roots {
            if !self.roots.iter().any(|item| item.path == root.path) {
                self.roots.push(root.clone());
            }
        }
    }

    /// Resolve an isolated candidate using this session's original layers,
    /// overrides and cache policy. No manifest or lock writes.
    pub fn add_libraries(&self, additions: Manifest) -> Result<Self, String> {
        let mut data = self.data.clone();
        let Value::Map(deps) = data.entry(Value::keyword("deps"))
            .or_insert_with(|| Value::Map(Manifest::new())) else {
            return Err("expected a dependency map".into());
        };
        if additions.is_empty() { return Err("expected at least one library".into()); }
        for (name, coord) in additions {
            let Value::Symbol(lib) = name.unmeta() else {
                return Err("expected library symbols. Restart for provider or build changes".into());
            };
            if lib.namespace.is_none() || !matches!(coord, Value::Map(_)) {
                return Err("expected {group/lib {...}}".into());
            }
            if deps.insert(name, coord).is_some() {
                return Err("restart to replace an existing dependency".into());
            }
        }
        let mut candidate = Self {
            project_root: self.project_root.clone(),
            manifest: self.manifest.clone(),
            roots: self.roots.iter().filter(|r| r.library.is_none()).cloned().collect(),
            selected: self.selected.clone(),
            artifact_cache: self.artifact_cache.clone(),
            args: self.args.clone(), graph: Graph::default(), data,
        };
        candidate.graph = Graph::resolve(&candidate, candidate.artifact_cache.as_ref())?;
        candidate.append_libraries();
        // Existing sources keep their precedence. New roots follow them until
        // a restart computes the ordinary order.
        let (kept, added): (Vec<_>, Vec<_>) = std::mem::take(&mut candidate.roots)
            .into_iter()
            .partition(|root| self.roots.contains(root));
        let unchanged = kept.len() == self.roots.len();
        candidate.roots = self.roots.iter().cloned().chain(added).collect();
        if !unchanged
            || self.graph.libraries.iter().any(|(k,v)| candidate.graph.libraries.get(k) != Some(v))
            || self.graph.inputs.iter().any(|(k,v)| candidate.graph.inputs.get(k) != Some(v))
        {
            return Err("restart to change existing libraries".into());
        }
        if candidate.roots[self.roots.len()..].iter().any(|r| !r.path.is_dir()) {
            return Err("added library has a missing source root".into());
        }
        Ok(candidate)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    /// Resource lookup uses classpath order. No guest filesystem capability
    /// is granted by exposing a location to a native developer tool.
    pub fn resource(&self, name: &Path) -> Result<Source, String> {
        if name.as_os_str().is_empty()
            || name
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("expected a relative resource name without parent components".into());
        }
        for root in &self.roots {
            let path = root.path.join(name);
            if path
                .try_exists()
                .map_err(|e| format!("{}: {e}", path.display()))?
            {
                let physical = physical(&path)?;
                if !physical.starts_with(&root.path) {
                    return Err(format!("resource {} escapes its root", name.display()));
                }
                if physical.is_file() {
                    return Ok(Source {
                        root: root.clone(),
                        relative_path: name.into(),
                    });
                }
            }
        }
        Err(format!("no resource named {}", name.display()))
    }

    /// Use the resolver's root index when roots overlap or contain symlinks.
    pub fn origin_at(&self, index: usize, relative: &Path) -> Result<Source, String> {
        let root = self.roots.get(index).ok_or("invalid source root index")?;
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("expected a relative namespace path".into());
        }
        Ok(Source {
            root: root.clone(),
            relative_path: relative.into(),
        })
    }

    /// A physical path alone need not identify a unique namespace root.
    pub fn origin(&self, source: &Path) -> Result<Source, String> {
        let path = physical(source)?;
        let mut matches = self
            .roots
            .iter()
            .enumerate()
            .filter_map(|(i, r)| path.strip_prefix(&r.path).ok().map(|rel| (i, rel)));
        let (index, relative) = matches
            .next()
            .ok_or_else(|| format!("{} outside source roots", path.display()))?;
        if matches.next().is_some() {
            return Err(format!(
                "{} has overlapping roots, supply the namespace lookup via origin_at",
                path.display()
            ));
        }
        self.origin_at(index, relative)
    }

    /// Project tool data stays canonical EDN even in JSON, where symbol and
    /// keyword keys otherwise collide. Project paths double as resource roots.
    pub fn render(&self, source: Option<&Source>, json: bool) -> Result<String, String> {
        self.render_with_contracts(source, json, false)
    }

    pub fn render_with_contracts(
        &self,
        source: Option<&Source>,
        json: bool,
        contracts_only: bool,
    ) -> Result<String, String> {
        #[derive(Serialize)]
        #[serde(rename_all = "kebab-case")]
        struct Report<'a> {
            project_root: &'a Path,
            manifest: &'a Option<PathBuf>,
            contracts: contracts::Contracts,
            data_readers: BTreeMap<String, readers::Registration>,
            roots: &'a [Root],
            libraries: &'a BTreeMap<String, Library>,
            trace: &'a [Decision],
            source: Option<&'a Source>,
            config_edn: String,
            argmap_edn: String,
            aliases: Vec<String>,
        }
        let report = Report {
            data_readers: self.data_readers()?,
            contracts: self.contracts(contracts_only)?,
            project_root: &self.project_root,
            manifest: &self.manifest,
            roots: &self.roots,
            libraries: &self.graph.libraries,
            trace: &self.graph.trace,
            source,
            argmap_edn: edn::print(&Value::Map(self.args.clone())).map_err(|e| e.to_string())?,
            aliases: self
                .selected
                .iter()
                .map(edn::print)
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?,
            config_edn: edn::print(&Value::Map(self.data.clone())).map_err(|e| e.to_string())?,
        };
        if json {
            serde_json::to_string(&report).map_err(|e| e.to_string())
        } else {
            edn::to_string(&report).map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_data_preserves_foreign_keys_and_inactive_coordinates() {
        let path = Path::new("/work/deps.edn");
        let config = r#"{:other/paths [app/core] :aliases {:dev {:extra-deps {vendor/test {:mvn/version "1"}}}}}"#;
        let basis = Basis::from_edn(path, config).unwrap();
        assert_eq!(basis.paths(), [PathBuf::from("/work/src")]);
        assert!(
            parse(config)
                .unwrap()
                .iter()
                .all(|(k, v)| basis.data.get(k) == Some(v))
        );
        for input in [
            "",
            "[]",
            "{} {}",
            "{:paths [] :paths []}",
            "{:x {:a 1 :a 2}}",
            "{:x #=(println 2)}",
            "{:x #?(:suss 1)}",
            "{:paths [foo]}",
            "{:deps {a/b {}}}",
        ] {
            assert!(Basis::from_edn(path, input).is_err(), "{input}");
        }
    }

    #[test]
    fn discovery_origins_and_order_survive_cwd_changes() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let path = dir.join("deps.edn");
        fs::create_dir_all(dir.join("src/foo")).unwrap();
        fs::write(dir.join("src/foo/bar.cljc"), "(ns foo.bar)").unwrap();
        fs::write(&path, r#"{:paths ["src" "missing" "./src"]}"#).unwrap();
        fs::write(dir.join("deps.sus"), "{}").unwrap();
        let mut reports = vec![];
        for cwd in [&dir, &dir.join("src/foo")] {
            let Project::Edn(file) = Project::discover(cwd, None).unwrap() else {
                panic!()
            };
            let basis = Basis::load(&file).unwrap();
            assert_eq!(basis.paths(), [dir.join("src"), dir.join("missing")]);
            let origin = basis.origin(&dir.join("src/foo/bar.cljc")).unwrap();
            assert_eq!(origin.relative_path, Path::new("foo/bar.cljc"));
            let report = basis.render(Some(&origin), false).unwrap();
            assert!(parse(&report).is_ok(), "{report}");
            reports.push((report, basis.render(Some(&origin), true).unwrap()));
        }
        assert_eq!(reports[0], reports[1]);
        assert!(matches!(
            Project::discover(&dir, Some(Path::new("deps.sus"))),
            Ok(Project::Legacy(_))
        ));
        fs::write(&path, "{:deps {a/b {}}}").unwrap();
        let error = Basis::load(&path).unwrap_err();
        assert!(error.contains("deps.edn: :deps a/b"), "{error}");
    }
}

#[test]
fn library_additions_preserve_the_original_basis_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("lib/src")).unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    let base = Basis::from_edn(&root.join("deps.edn"), "{}").unwrap();
    let paths = base.paths();
    for bad in [r#"{a/b {:local/root "missing"}}"#, "{:suss/components {}}", "{}"] {
        assert!(base.add_libraries(parse(bad).unwrap()).is_err());
        assert_eq!(base.paths(), paths);
    }
    let addition = parse(r#"{demo/math {:local/root "lib"}}"#).unwrap();
    let next = base.add_libraries(addition.clone()).unwrap();
    assert_eq!(next.paths().len(), paths.len()+1);
    assert!(next.paths().starts_with(&paths));
    assert!(next.add_libraries(addition).is_err());
    // A name that sorts before the existing libraries still follows them.
    fs::create_dir_all(root.join("early/src")).unwrap();
    fs::write(root.join("early/deps.edn"), "{}").unwrap();
    let early = parse(r#"{a/early {:local/root "early"}}"#).unwrap();
    let last = next.add_libraries(early).unwrap();
    assert!(last.paths().starts_with(&next.paths()));
    assert!(last.paths().last().unwrap().ends_with("early/src"));
}
