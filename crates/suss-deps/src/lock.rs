//! A portable assertion about an already resolved basis. Never use lock data
//! as a source of fetch URLs, filesystem paths, or permission to execute code.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{self, Write};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
struct Entry<'a> {
    revision: Option<&'a str>,
    manifest_sha256: String,
    sha256: String,
}

// Hash each declared local root, including resources, in classpath order.
// Length framing prevents a change to the file boundaries from going unnoticed.
fn local_digest(lib: &Library, project: &Path) -> io::Result<String> {
    fn visit(root: &Path, path: &Path, state: &mut Sha256) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .ok_or_else(|| io::Error::other("non-UTF8 local resource"))?;
        state.update((name.len() as u64).to_be_bytes());
        state.update(name.as_bytes());
        if meta.is_dir() {
            state.update(b"d");
            let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                if entry.file_name() != ".git" {
                    visit(root, &entry.path(), state)?;
                }
            }
        } else if meta.is_file() {
            state.update(b"f");
            let mut hash = Sha256::new();
            io::copy(&mut fs::File::open(path)?, &mut hash)?;
            state.update(hash.finalize());
        } else {
            return Err(io::Error::other(format!(
                "cannot lock symlink or special file {}",
                path.display()
            )));
        }
        Ok(())
    }
    let mut state = Sha256::new();
    for path in &lib.paths {
        if project.starts_with(
            path.canonicalize()
                .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?,
        ) {
            return Err(io::Error::other(format!(
                "source root {} contains the project lockfile, narrow :paths before locking",
                path.display()
            )));
        }
        visit(path, path, &mut state)
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
    }
    Ok(format!("{:x}", state.finalize()))
}

// Manifest and configuration hashes already cover declared URLs and tags.
// Edges identify content by commit.
fn edges(trace: &[Decision]) -> Result<Value, String> {
    let mut edges = edn::to_value(trace).map_err(|e| e.to_string())?;
    if let Value::Vector(edges) = &mut edges {
        for edge in edges {
            if let Value::Map(fields) = edge {
                fields.retain(|k, _| *k != Value::keyword("url") && *k != Value::keyword("tag"));
            }
        }
    }
    Ok(edges)
}

impl Basis {
    fn lock_path(&self) -> Result<PathBuf, String> {
        if !self
            .manifest
            .as_ref()
            .is_some_and(|p| p.extension().is_some_and(|e| e == "edn"))
        {
            return Err("dependency locks require a project EDN manifest".into());
        }
        Ok(self.project_root.join("suss.lock.edn"))
    }

    fn snapshot(&self, update: bool) -> Result<Manifest, String> {
        let mut libraries = Manifest::new();
        for (name, lib) in &self.graph.libraries {
            let entry = Entry {
                revision: lib.revision.as_deref(),
                manifest_sha256: digest(self.graph.inputs[&lib.manifest].as_bytes()),
                sha256: match &lib.digest {
                    Some(hash) => hash.clone(),
                    None => local_digest(lib, &self.project_root)
                        .map_err(|e| format!("mutable local dependency {name}: {e}"))?,
                },
            };
            libraries.insert(
                Value::String(name.clone()),
                edn::to_value(&entry).map_err(|e| e.to_string())?,
            );
        }
        let inputs = Value::Vector(vec![
            Value::Map(self.data.clone()),
            Value::Map(self.args.clone()),
        ]);
        let hash = digest(edn::print(&inputs).map_err(|e| e.to_string())?.as_bytes());
        let mut record = Manifest::from([
            (
                Value::keyword("version"),
                edn::to_value(&1).map_err(|e| e.to_string())?,
            ),
            (
                Value::keyword("aliases"),
                Value::Vector(self.selected.clone()),
            ),
            (Value::keyword("basis-sha256"), Value::String(hash)),
            (Value::keyword("libraries"), Value::Map(libraries)),
            (Value::keyword("edges"), edges(&self.graph.trace)?),
        ]);
        let artifacts = self.artifact_records(update)?;
        if !artifacts.is_empty() {
            record.insert(Value::keyword("artifacts"), Value::Map(artifacts));
        }
        Ok(record)
    }

    pub fn prefetch_artifacts(&self) -> Result<(), String> {
        self.artifact_records(false).map(|_| ())
    }

    pub fn write_lock(&self, update: bool) -> Result<(), String> {
        let path = self.lock_path()?;
        let source = edn::print(&Value::Map(self.snapshot(update)?)).map_err(|e| e.to_string())?;
        let error = |e: io::Error| format!("{}: {e}", path.display());
        let mut tmp = tempfile::NamedTempFile::new_in(&self.project_root).map_err(error)?;
        writeln!(tmp, "{source}").map_err(error)?;
        tmp.as_file().sync_all().map_err(error)?;
        if update {
            tmp.persist(&path).map_err(|e| error(e.error))?;
        } else if let Err(e) = tmp.persist_noclobber(&path) {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                return self.verify_lock();
            }
            return Err(error(e.error));
        }
        Ok(())
    }

    pub fn check_dependencies(&self) -> Result<(), String> {
        for (name, lib) in &self.graph.libraries {
            for path in &lib.paths {
                if !path.is_dir() {
                    return Err(format!("{name}: missing source root {}", path.display()));
                }
            }
        }
        if self.lock_path()?.try_exists().map_err(|e| e.to_string())? {
            self.verify_lock()?;
        }
        Ok(())
    }

    pub fn verify_lock(&self) -> Result<(), String> {
        let path = self.lock_path()?;
        let source = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let actual = parse(&source).map_err(|e| format!("corrupt {}: {e}", path.display()))?;
        let expected = self.snapshot(false)?;
        if expected.get(&Value::keyword("artifacts")) != actual.get(&Value::keyword("artifacts")) {
            return Err("locked WIT or runtime artifacts changed".into());
        }
        for key in ["version", "aliases", "basis-sha256", "libraries", "edges"] {
            let field = Value::keyword(key);
            let Some(value) = actual.get(&field) else {
                return Err(format!("corrupt suss.lock.edn: missing :{key}"));
            };
            if value == &expected[&field] {
                continue;
            }
            if key == "version" {
                return Err("unsupported suss.lock.edn version".into());
            }
            if key == "libraries" {
                let Value::Map(old) = value else {
                    return Err("corrupt suss.lock.edn :libraries".into());
                };
                let Value::Map(new) = &expected[&field] else {
                    unreachable!()
                };
                for (name, lib) in &self.graph.libraries {
                    let id = Value::String(name.clone());
                    if old.get(&id) != new.get(&id) {
                        let kind = if lib.revision.is_some() {
                            "Git"
                        } else {
                            "mutable local"
                        };
                        return Err(format!(
                            "stale suss.lock.edn: {kind} dependency {name} changed or missing"
                        ));
                    }
                }
            }
            return Err(format!(
                "stale suss.lock.edn: :{key} differs, review inputs before running deps update"
            ));
        }
        if actual != expected {
            return Err("corrupt suss.lock.edn: unexpected fields".into());
        }
        Ok(())
    }
}

#[test]
fn lock_detects_local_inputs_and_preserves_stale_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deps.edn");
    let lock = dir.path().join("suss.lock.edn");
    fs::create_dir_all(dir.path().join("lib/src")).unwrap();
    fs::write(&path, r#"{:deps {example/lib {:local/root "lib"}}}"#).unwrap();
    fs::write(dir.path().join("lib/deps.edn"), "{}").unwrap();
    let basis = Basis::load(&path).unwrap();
    assert!(basis.verify_lock().unwrap_err().contains("cannot read"));
    basis.write_lock(false).unwrap();
    basis.verify_lock().unwrap();
    let first = fs::read_to_string(&lock).unwrap();
    assert!(!first.contains(dir.path().to_str().unwrap()));
    fs::write(dir.path().join("unrelated"), "ignored").unwrap();
    basis.write_lock(false).unwrap();
    fs::write(dir.path().join("lib/src/data"), "changed").unwrap();
    assert!(
        basis
            .write_lock(false)
            .unwrap_err()
            .contains("mutable local dependency example/lib")
    );
    assert_eq!(first, fs::read_to_string(&lock).unwrap());
    basis.write_lock(true).unwrap();
    basis.verify_lock().unwrap();
    fs::write(&lock, "{").unwrap();
    assert!(basis.verify_lock().unwrap_err().contains("corrupt"));
}

#[test]
fn reject_self_referential_lock_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"{:deps {example/lib {:local/root "lib"}}}"#,
    )
    .unwrap();
    fs::write(root.join("lib/deps.edn"), r#"{:paths [".."]}"#).unwrap();
    let basis = Basis::load(&root.join("deps.edn")).unwrap();
    for update in [false, true] {
        let error = basis.write_lock(update).unwrap_err();
        assert!(
            error.contains("mutable local dependency example/lib")
                && error.contains("project lockfile"),
            "{error}"
        );
        assert!(!root.join("suss.lock.edn").exists());
    }
}

#[test]
fn missing_local_root_names_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/deps.edn"), "{}").unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"{:deps {example/lib {:local/root "lib"}}}"#,
    )
    .unwrap();
    let basis = Basis::load(&root.join("deps.edn")).unwrap();
    let error = basis.write_lock(false).unwrap_err();
    assert!(
        error.contains("example/lib") && error.contains("lib/src"),
        "{error}"
    );
}
