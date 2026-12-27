//! Guard publication in both explicit composition and named project builds.
use super::*;

impl Basis {
    pub(super) fn build_wit_path(&self, opts: &Manifest, name: &str) -> Result<PathBuf, String> {
        match opts.get(&Value::keyword("wit")) {
            Some(Value::String(path)) => physical(&self.project_root.join(path)),
            Some(value) => self.binding_path(&symbol(value, ":wit")?),
            None => Err(format!("{name}: expected :wit")),
        }
    }

    pub fn guard_output(&self, build: &str, output: &Path, extra: &[&Path]) -> Result<(), String> {
        // A composed result must never replace a verified dependency, even
        // through a symlink or a new filename in the artifact cache.
        if let Some(cache) = &self.artifact_cache {
            if cache.directory.try_exists().map_err(|e| e.to_string())? {
                let directory = physical(&cache.directory)?;
                for parent in output.ancestors() {
                    if parent.try_exists().map_err(|e| e.to_string())? {
                        let path = physical(parent)?;
                        if path.starts_with(&directory)
                            || (parent == output && directory.starts_with(&path))
                        {
                            return Err(format!("{} aliases the artifact cache", output.display()));
                        }
                        break;
                    }
                }
            }
        }
        if !output
            .try_exists()
            .map_err(|e| format!("{}: {e}", output.display()))?
        {
            return Ok(());
        }
        let target = physical(output)?;
        let guard = |path: &Path| -> Result<(), String> {
            // A missing provider in another build is not a selected input.
            if path
                .try_exists()
                .map_err(|e| format!("{}: {e}", path.display()))?
            {
                let input = physical(path)?;
                if input.starts_with(&target)
                    || (input.is_dir()
                        && target.starts_with(&input)
                        && target.extension().is_some_and(|ext| ext == "wit"))
                {
                    return Err(format!(
                        "{} aliases a composition input {}",
                        output.display(),
                        path.display()
                    ));
                }
            }
            Ok(())
        };
        for path in extra {
            guard(path)?;
        }
        for path in self.manifest.iter().chain(self.graph.inputs.keys()) {
            guard(path)?;
        }
        for name in ["deps.edn", "deps.sus", "suss.lock.edn"] {
            guard(&self.project_root.join(name))?;
        }
        // Providers can select a contract contributed by a source library.
        // Check paths without resolving or parsing unselected WIT packages.
        for lib in self.graph.libraries.values() {
            let data = parse(&self.graph.inputs[&lib.manifest])?;
            for value in declarations(&data, "suss/wit")?.values() {
                if let Value::Map(coord) = value {
                    if let Some(Value::String(path)) = coord.get(&Value::keyword("local/root")) {
                        guard(&lib.root.join(path))?;
                    }
                }
            }
        }
        for key in ["suss/components", "suss/wit"] {
            let mut entries = declarations(&self.data, key)?;
            entries.extend(declarations(&self.args, key)?);
            for value in entries.values() {
                if let Value::Map(coord) = value {
                    if let Some(Value::String(path)) = coord.get(&Value::keyword("local/root")) {
                        guard(&self.project_root.join(path))?;
                    }
                }
            }
        }
        let key = Value::keyword(build.trim_start_matches(':'));
        let builds = self.named_builds()?;
        let opts = map(
            builds
                .get(&key)
                .ok_or_else(|| format!("unknown build {build}"))?,
            build,
        )?;
        if opts.contains_key(&Value::keyword("wit")) {
            let path = self.build_wit_path(opts, build)?;
            guard(&path)?;
            let (_, files) = Resolve::new()
                .push_path(&path)
                .map_err(|e| format!("{}: {e:#}", path.display()))?;
            for file in files.paths() {
                guard(file)?;
            }
        }
        Ok(())
    }
}

#[test]
fn reject_output_aliases_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("deps.edn");
    fs::write(
        &manifest,
        r#"{:deps {demo/lib {:local/root "lib"}}
         :suss/components {demo/p {:local/root "p.wasm" :wit demo/api}}
         :suss/builds {:app {:wit "app.wit"}}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("lib/src")).unwrap();
    fs::write(root.join("lib/deps.edn"), r#"{:suss/wit {demo/api {:local/root "provider.wit"} demo/unused {:local/root "missing.wit"}}}"#).unwrap();
    fs::write(
        root.join("lib/provider.wit"),
        "package demo:provider; world api {}",
    )
    .unwrap();
    fs::write(root.join("app.wit"), "package demo:app; world app {}").unwrap();
    fs::write(root.join("p.wasm"), b"original").unwrap();
    let mut basis = Basis::load(&manifest).unwrap();
    let cache = root.join("cache");
    fs::create_dir(&cache).unwrap();
    basis.artifact_cache = Some(crate::git::Cache {
        directory: cache.clone(),
        offline: true,
    });
    assert!(
        basis
            .guard_output("app", &cache.join("new.wasm"), &[])
            .is_err()
    );
    assert!(
        basis
            .guard_output("app", &root.join("new.wasm"), &[])
            .is_ok()
    );
    for path in ["deps.edn", "app.wit", "p.wasm", "lib/provider.wit"] {
        let path = root.join(path);
        assert!(
            basis
                .guard_output("app", &path, &[])
                .unwrap_err()
                .contains("aliases")
        );
        #[cfg(unix)]
        {
            let link = path.with_extension("alias");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(
                basis
                    .guard_output("app", &link, &[])
                    .unwrap_err()
                    .contains("aliases")
            );
        }
    }
    assert_eq!(fs::read(root.join("p.wasm")).unwrap(), b"original");
}
