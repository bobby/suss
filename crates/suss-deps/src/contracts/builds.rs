//! Normalize named builds into the same world model as explicit projects.
use super::*;

fn kw(s: &str) -> Value {
    Value::keyword(s)
}

/// A browser package takes its imports from JavaScript, so nothing can link
/// provider components into it.
fn reject_browser_providers(name: &str, opts: &Manifest) -> Result<(), String> {
    let bound = declarations(opts, "providers")?;
    if bound.is_empty() {
        return Ok(());
    }
    let imports = bound.keys().map(edn::print).collect::<Result<Vec<_>, _>>();
    Err(format!(
        ":{name}: browser targets cannot link :providers for {}. Remove them and pass these imports to initialize, or use a native target",
        imports.map_err(|e| e.to_string())?.join(", ")
    ))
}

impl Basis {
    pub(super) fn named_builds(&self) -> Result<Manifest, String> {
        let worlds = self.effective_worlds()?;
        let mut builds = declarations(&self.data, "suss/builds")?;
        // Alias settings override individual fields before :world inheritance.
        for (name, overlay) in declarations(&self.args, "suss/builds")? {
            let entry = builds
                .entry(name)
                .or_insert_with(|| Value::Map(Manifest::new()));
            let Value::Map(settings) = entry else {
                return Err("each :suss/builds entry must be a map".into());
            };
            settings.extend(map(&overlay, ":suss/builds")?.clone());
        }
        for (name, entry) in &mut builds {
            let context = edn::print(name).map_err(|e| e.to_string())?;
            let options = map(entry, &context)?;
            if let Some(key) = options.get(&kw("world")) {
                let base = worlds.get(key).ok_or_else(|| {
                    format!(
                        "{context}: unknown :world {}",
                        edn::print(key).unwrap_or_default()
                    )
                })?;
                let mut merged = map(base, ":suss/worlds")?.clone();
                merged.extend(options.clone());
                *entry = Value::Map(merged);
            }
        }
        Ok(builds)
    }

    pub fn select_build(&self, requested: Option<&str>) -> Result<Option<String>, String> {
        if let Some(name) = requested {
            let name = name.strip_prefix(':').unwrap_or(name);
            if name.is_empty() || name.starts_with(':') {
                return Err("expected a build name".into());
            }
            return Ok(Some(name.to_string()));
        }
        let key = kw("suss/build");
        match self.args.get(&key).or_else(|| self.data.get(&key)) {
            None => Ok(None),
            Some(value @ Value::Keyword(_)) => Ok(Some(
                edn::print(value)
                    .map_err(|e| e.to_string())?
                    .trim_start_matches(':')
                    .into(),
            )),
            _ => Err(":suss/build must be a keyword".into()),
        }
    }

    pub fn project_options(&self, build: Option<&str>) -> Result<Manifest, String> {
        let mut options = Manifest::new();
        for field in ["build-dir", "optimize"] {
            let key = kw(&format!("suss/{field}"));
            if let Some(value) = self.args.get(&key).or_else(|| self.data.get(&key)) {
                options.insert(kw(field), value.clone());
            }
        }
        let worlds = if let Some(name) = build {
            let key = kw(name);
            let builds = self.named_builds()?;
            let entry = builds
                .get(&key)
                .ok_or_else(|| format!("unknown :suss/builds entry :{name}"))?;
            let (opts, dir) = self.build_options(name, map(entry, name)?)?;
            options.extend(dir.map(|dir| (kw("build-dir"), dir)));
            Manifest::from([(key, Value::Map(opts))])
        } else {
            self.effective_worlds()?
        };
        options.insert(kw("worlds"), Value::Map(worlds));
        Ok(options)
    }

    /// The outputs of a project compile without a selected build or world:
    /// every named build, or the worlds of a project that names none.
    pub fn default_options(&self) -> Result<Manifest, String> {
        let mut options = self.project_options(None)?;
        let builds = self.named_builds()?;
        if builds.is_empty() {
            return Ok(options);
        }
        let shared = options.get(&kw("build-dir")).cloned();
        let mut worlds = Manifest::new();
        let mut selected: Option<Option<Value>> = None;
        for (key, entry) in &builds {
            let context = edn::print(key).map_err(|e| e.to_string())?;
            let name = context.trim_start_matches(':');
            let (opts, dir) = self.build_options(name, map(entry, &context)?)?;
            let dir = dir.or_else(|| shared.clone());
            if selected.get_or_insert_with(|| dir.clone()) != &dir {
                return Err(
                    "named builds use different :build-dir values, select one with --build".into(),
                );
            }
            worlds.insert(key.clone(), Value::Map(opts));
        }
        options.extend(selected.flatten().map(|dir| (kw("build-dir"), dir)));
        options.insert(kw("worlds"), Value::Map(worlds));
        Ok(options)
    }

    /// Convert a build to world settings and its own build directory. The
    /// inherited :world stays, because it names the source's gen-world target.
    fn build_options(
        &self,
        name: &str,
        entry: &Manifest,
    ) -> Result<(Manifest, Option<Value>), String> {
        let mut opts = entry.clone();
        let dir = opts.remove(&kw("build-dir"));
        if opts.get(&kw("target")) == Some(&kw("wasi")) {
            opts.insert(kw("target"), kw("component"));
        }
        if opts.get(&kw("target")) == Some(&kw("browser")) {
            reject_browser_providers(name, &opts)?;
        }
        for field in ["providers", "host-imports", "required-imports"] {
            opts.remove(&kw(field));
        }
        if let Some(value @ Value::Symbol(_)) = opts.get(&kw("wit")) {
            let path = self.binding_path(&symbol(value, ":wit")?)?;
            opts.insert(
                kw("wit"),
                Value::String(path.to_str().ok_or("non-UTF8 WIT path")?.into()),
            );
        }
        Ok((opts, dir))
    }

    pub fn has_build(&self, build: &str) -> Result<bool, String> {
        Ok(self.named_builds()?.contains_key(&kw(build)))
    }

    /// Check a build whose target is overridden to the browser.
    pub fn check_browser_build(&self, build: &str) -> Result<(), String> {
        let builds = self.named_builds()?;
        let entry = builds
            .get(&kw(build))
            .ok_or_else(|| format!("unknown build {build}"))?;
        reject_browser_providers(build, map(entry, build)?)
    }

    pub fn needs_composition(&self, build: &str) -> Result<bool, String> {
        let builds = self.named_builds()?;
        let entry = builds
            .get(&kw(build))
            .ok_or_else(|| format!("unknown build {build}"))?;
        let opts = map(entry, build)?;
        Ok(["providers", "host-imports", "required-imports"]
            .iter()
            .any(|key| opts.contains_key(&kw(key))))
    }
}

#[test]
fn named_build_overlays_leave_sibling_targets_isolated() {
    let base = Path::new("/work");
    let layer = parse(
        r#"{:suss/worlds {:api {:namespace app :wit "app.wit" :output "app.wasm"}}
        :suss/builds {:native {:world :api :target :wasi}
                      :web {:world :api :target :browser :output "dist"}
                      :future {:world :api :keep-vars [app/run]}}
        :aliases {:dev {:suss/build :web :suss/build-dir "dev-cache"
                        :suss/builds {:web {:output "dev-dist"}
                                      :future {:keep-namespaces #{plugin} :tree-shake true}}}}}"#,
    )
    .unwrap();
    let (basis, _) = Basis::from_layers(
        base,
        None,
        Layers {
            project: layer,
            ..Default::default()
        },
        &[kw("dev")],
    )
    .unwrap();
    assert_eq!(basis.select_build(None).unwrap().as_deref(), Some("web"));
    assert_eq!(
        basis.select_build(Some(":native")).unwrap().as_deref(),
        Some("native")
    );
    for (name, output, target) in [
        ("native", "app.wasm", "component"),
        ("web", "dev-dist", "browser"),
    ] {
        let options = basis.project_options(Some(name)).unwrap();
        assert_eq!(options[&kw("build-dir")], Value::String("dev-cache".into()));
        let worlds = map(&options[&kw("worlds")], "worlds").unwrap();
        let api = map(&worlds[&kw(name)], name).unwrap();
        assert_eq!(api[&kw("output")], Value::String(output.into()));
        assert_eq!(api[&kw("target")], kw(target));
    }
    let builds = basis.named_builds().unwrap();
    let future = map(&builds[&kw("future")], "future").unwrap();
    for field in ["tree-shake", "keep-vars", "keep-namespaces"] {
        assert!(future.contains_key(&kw(field)));
        assert!(
            !map(&builds[&kw("native")], "native")
                .unwrap()
                .contains_key(&kw(field))
        );
    }
    let default = basis.default_options().unwrap();
    let worlds = map(&default[&kw("worlds")], "worlds").unwrap();
    assert_eq!(worlds.len(), 3);
    let future = map(&worlds[&kw("future")], "future").unwrap();
    assert_eq!(future[&kw("tree-shake")], Value::Bool(true));
    assert_eq!(future[&kw("world")], kw("api"));
}
