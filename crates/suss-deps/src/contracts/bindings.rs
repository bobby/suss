//! Generate Runtime Var mappings and an editor view from resolved WIT.
//! All ABI lowering and guest validation remain in the existing compiler.
use super::*;
use std::collections::BTreeSet;
use wit_parser::{Function, FunctionKind, Type, WorldItem};

#[derive(Debug, Serialize)]
pub struct Bindings {
    pub package: String,
    pub contract_sha256: String,
    pub world: String,
    pub imports: BTreeMap<String, Declaration>,
    pub exports: BTreeMap<String, Declaration>,
}

#[derive(Debug, Serialize)]
pub struct Declaration {
    pub var: String,
    pub interface: Option<String>,
    pub declaration: String,
    pub parameters: Vec<(String, String)>,
    pub result: Option<String>,
    pub asynchronous: bool,
    pub docs: Option<String>,
    pub template: Option<String>,
    /// The declaration's WIT file, line and column. A compiled package has none.
    #[serde(skip)]
    pub location: Option<(PathBuf, usize, usize)>,
}

fn location(graph: &Resolve, f: &Function) -> Option<(PathBuf, usize, usize)> {
    graph.source_map.resolve_span(f.span)?;
    let text = graph.render_location(f.span);
    let mut parts = text.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    Some((parts.next()?.into(), line, column))
}

fn type_name(graph: &Resolve, ty: &Type) -> Result<String, String> {
    let mut printer = wit_component::WitPrinter::default();
    printer
        .print_type_name(graph, ty)
        .map_err(|e| e.to_string())?;
    Ok(printer.output.into())
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '.'])
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_?!*+.".contains(&c))
}

fn qualified(var: &str) -> Result<Value, String> {
    let Some((ns, name)) = var.split_once('/') else {
        return Err(format!("expected qualified Runtime Var {var}"));
    };
    if !valid_name(ns)
        || !valid_name(name)
        || matches!(
            ns,
            "suss.core" | "clojure.core" | "suss.wit" | "suss.result"
        )
    {
        return Err(format!("invalid or reserved Runtime Var {var}"));
    }
    edn::read_one(var, &edn::Options::default()).map_err(|e| e.to_string())
}

fn declaration(
    graph: &Resolve,
    f: &Function,
    ns: &str,
    interface: Option<String>,
    rename: Option<&String>,
    export: bool,
) -> Result<Declaration, String> {
    let member = match f.kind {
        FunctionKind::Constructor(_) => "make",
        _ => f.item_name(),
    };
    let resource = f
        .kind
        .resource()
        .and_then(|id| graph.types[id].name.as_deref());
    let var = rename.cloned().unwrap_or_else(|| match resource {
        Some(resource) => format!("{ns}.{resource}/{member}"),
        None => format!("{ns}/{member}"),
    });
    qualified(&var)?;
    let parameters = f
        .params
        .iter()
        .map(|p| Ok((p.name.clone(), type_name(graph, &p.ty)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let template = export.then(|| {
        let args = (0..parameters.len()).map(|n|format!("arg{n}")).collect::<Vec<_>>().join(" ");
        let (namespace,name) = var.split_once('/').unwrap();
        format!("(ns {namespace})\n(defn {name} [{args}] (throw (ex-info \"Unimplemented WIT export\" {{}})))")
    });
    Ok(Declaration {
        var,
        interface,
        declaration: f.name.clone(),
        parameters,
        result: f
            .result
            .as_ref()
            .map(|ty| type_name(graph, ty))
            .transpose()?,
        asynchronous: f.kind.is_async(),
        docs: f.docs.contents.clone(),
        template,
        location: location(graph, f),
    })
}

impl Bindings {
    pub fn generate(
        path: &Path,
        world: Option<&str>,
        namespace: &str,
        renames: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let result = if path.extension().is_some_and(|e| e == "wasm") {
            let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            match wit_component::decode(&bytes).map_err(|e| format!("{}: {e:#}", path.display()))? {
                wit_component::DecodedWasm::Component(graph, id) => {
                    if world.is_some_and(|w| w != graph.worlds[id].name) {
                        return Err("component world name does not match --world".into());
                    }
                    Self::from_world(&graph, id, namespace, renames)
                }
                wit_component::DecodedWasm::WitPackage(graph, pkg) => {
                    Self::from_package(graph, pkg, world, namespace, renames)
                }
            }
        } else {
            let mut graph = Resolve::new();
            let (pkg, _) = graph
                .push_path(path)
                .map_err(|e| format!("{}: {e:#}", path.display()))?;
            Self::from_package(graph, pkg, world, namespace, renames)
        };
        result.map_err(|e| format!("{}: {e}", path.display()))
    }

    fn from_package(
        graph: Resolve,
        pkg: PackageId,
        world: Option<&str>,
        namespace: &str,
        renames: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let id = graph
            .select_world(&[pkg], world)
            .map_err(|e| e.to_string())?;
        Self::from_world(&graph, id, namespace, renames)
    }

    fn from_world(
        graph: &Resolve,
        id: WorldId,
        namespace: &str,
        renames: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let world = &graph.worlds[id];
        let package = world
            .package
            .map(|p| graph.packages[p].name.to_string())
            .unwrap_or_else(|| "component".into());
        // Encode only resolved WIT declarations, never provider code. A
        // printed type name alone misses changes within named payloads.
        let pkg = world.package.ok_or("WIT world has no owning package")?;
        let encoded = wit_component::encode(graph, pkg)
            .map_err(|e| format!("cannot encode WIT declarations: {e:#}"))?;
        let contract_sha256 = format!("{:x}", Sha256::digest(encoded));
        let mut seen = BTreeSet::new();
        let mut bindings = Self {
            package,
            contract_sha256,
            world: world.name.clone(),
            imports: BTreeMap::new(),
            exports: BTreeMap::new(),
        };
        for (items, output, export) in [
            (&world.imports, &mut bindings.imports, false),
            (&world.exports, &mut bindings.exports, true),
        ] {
            for (key, item) in items {
                let prefix = graph.name_world_key(key);
                let mut emit = |path: String,
                                f: &Function,
                                ns: &str,
                                interface: Option<String>|
                 -> Result<(), String> {
                    let d = declaration(graph, f, ns, interface, renames.get(&path), export)?;
                    if !seen.insert(d.var.clone()) {
                        return Err(format!(
                            "binding collision for {} at {path}, supply an explicit rename",
                            d.var
                        ));
                    }
                    output.insert(path, d);
                    Ok(())
                };
                match item {
                    WorldItem::Function(f) => emit(prefix, f, namespace, None)?,
                    WorldItem::Interface { id, .. } => {
                        let iface = &graph.interfaces[*id];
                        let public = prefix
                            .split('/')
                            .next_back()
                            .unwrap()
                            .split('@')
                            .next()
                            .unwrap();
                        let ns = format!("{namespace}.{public}");
                        for (name, f) in &iface.functions {
                            emit(format!("{prefix}#{name}"), f, &ns, Some(prefix.clone()))?;
                        }
                    }
                    WorldItem::Type { .. } => (),
                }
            }
        }
        for key in renames.keys() {
            if !bindings.imports.contains_key(key) && !bindings.exports.contains_key(key) {
                return Err(format!("no WIT declaration for rename {key}"));
            }
        }
        Ok(bindings)
    }

    pub fn render(&self) -> Result<String, String> {
        let value = edn::to_value(self).map_err(|e| e.to_string())?;
        Ok(format!(
            "{}\n",
            edn::print_pretty(&value).map_err(|e| e.to_string())?
        ))
    }

    pub fn materialize(&self, path: &Path, check: bool) -> Result<(), String> {
        let contents = self.render()?;
        match fs::read(path) {
            Ok(bytes) if bytes == contents.as_bytes() => return Ok(()),
            Ok(_) if check => return Err(format!("stale bindings at {}", path.display())),
            Ok(_) => return Err(format!("refusing to overwrite {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !check => (),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
        use std::io::Write;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        tmp.write_all(contents.as_bytes())
            .map_err(|e| e.to_string())?;
        tmp.persist_noclobber(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(())
    }
}

impl Basis {
    pub fn binding_path(&self, name: &str) -> Result<PathBuf, String> {
        self.package_paths(Some(name))?
            .into_values()
            .next()
            .ok_or_else(|| format!("unknown WIT package {name}"))
    }

    pub fn effective_worlds(&self) -> Result<Manifest, String> {
        let mut worlds = declarations(&self.data, "suss/worlds")?;
        worlds.extend(declarations(&self.args, "suss/worlds")?);
        Ok(worlds)
    }

    /// Resolve the same package, renames and declaration paths used for
    /// compilation without instantiating or reading provider components.
    pub fn completions(&self, world: &str, prefix: &str) -> Result<Bindings, String> {
        let key = Value::keyword(world.trim_start_matches(':'));
        let worlds = self.effective_worlds()?;
        let opts = map(
            worlds
                .get(&key)
                .ok_or_else(|| format!("unknown project world {world}"))?,
            world,
        )?;
        let ns = opts
            .get(&Value::keyword("bindings"))
            .ok_or("world has no generated :bindings")?;
        let (_, mut view) = self.world_declarations(opts, &symbol(ns, ":bindings")?)?;
        view.imports.retain(|_, d| d.var.starts_with(prefix));
        view.exports.clear();
        Ok(view)
    }

    /// Generated imports of every world or build that names a :bindings
    /// namespace, each with the WIT file or package directory declaring it.
    pub fn generated_imports(&self) -> Result<Vec<Declaration>, String> {
        let mut found = BTreeMap::new();
        for (name, opts) in self.effective_worlds()?.into_iter().chain(self.named_builds()?) {
            let opts = map(&opts, &edn::print(&name).map_err(|e| e.to_string())?)?.clone();
            if let Some(ns) = opts.get(&Value::keyword("bindings")) {
                let (_, view) = self.world_declarations(&opts, &symbol(ns, ":bindings")?)?;
                for d in view.imports.into_values() {
                    found.entry(d.var.clone()).or_insert(d);
                }
            }
        }
        Ok(found.into_values().collect())
    }

    pub(super) fn world_declarations(
        &self,
        opts: &Manifest,
        namespace: &str,
    ) -> Result<(PathBuf, Bindings), String> {
        let path = match opts.get(&Value::keyword("wit")) {
            Some(Value::String(path)) => physical(&self.project_root.join(path))?,
            Some(v) => self.binding_path(&symbol(v, ":wit")?)?,
            None => return Err(":bindings requires :wit".into()),
        };
        let world = opts
            .get(&Value::keyword("wit-world"))
            .map(|w| string(w, ":wit-world"))
            .transpose()?;
        let mut renames = BTreeMap::new();
        for key in ["imports", "exports"] {
            for (path, var) in declarations(opts, key)? {
                renames.insert(string(&path, key)?.to_string(), symbol(&var, key)?);
            }
        }
        let bindings = Bindings::generate(&path, world, namespace, &renames)?;
        for path in declarations(opts, "imports")?.keys() {
            let path = string(path, ":imports")?;
            if !bindings.imports.contains_key(path) {
                return Err(format!("{path} is not an import of the selected world"));
            }
        }
        Ok((path, bindings))
    }

    /// Translate opt-in generated imports to the same explicit maps the
    /// compiler has always consumed. This never loads any provider binary.
    pub fn bind_world(&self, opts: &mut Manifest) -> Result<Option<PathBuf>, String> {
        let Some(ns) = opts.remove(&Value::keyword("bindings")) else {
            let key = Value::keyword("wit");
            if let Some(name @ Value::Symbol(_)) = opts.get(&key) {
                let path = self.binding_path(&symbol(name, ":wit")?)?;
                opts.insert(
                    key,
                    Value::String(path.to_str().ok_or("non-UTF8 WIT path")?.into()),
                );
                return Ok(Some(path));
            }
            return Ok(None);
        };
        let namespace = symbol(&ns, ":bindings")?;
        let (path, bindings) = self.world_declarations(opts, &namespace)?;
        let mut imports = Manifest::new();
        for (path, decl) in bindings.imports {
            imports.insert(Value::String(path), qualified(&decl.var)?);
        }
        let exports = declarations(opts, "exports")?;
        for name in bindings.exports.keys() {
            if !exports.contains_key(&Value::String(name.clone())) {
                return Err(format!("missing :exports implementation for {name}"));
            }
        }
        opts.insert(
            Value::keyword("wit"),
            Value::String(path.to_str().ok_or("non-UTF8 WIT path")?.into()),
        );
        opts.insert(Value::keyword("imports"), Value::Map(imports));
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_view_and_project_imports_follow_declarations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("demo.wit");
        let source = r#"package demo:api@1.2.3;
          interface calc {
            /// Increment an integer.
            step: func(x: s64) -> s64;
          }
          world app { import calc; import clock: func() -> u32; export run: func() -> s64; }"#;
        fs::write(&path, source).unwrap();
        let generate = |renames: &BTreeMap<String, String>| {
            Bindings::generate(&path, Some("app"), "host", renames)
        };
        let b = generate(&BTreeMap::new()).unwrap();
        let step = &b.imports["demo:api/calc@1.2.3#step"];
        assert_eq!(step.var, "host.calc/step");
        assert_eq!(step.parameters, [("x".into(), "s64".into())]);
        assert!(step.docs.as_deref().unwrap().contains("Increment"));
        assert!(
            b.exports["run"]
                .template
                .as_ref()
                .unwrap()
                .contains("defn run")
        );
        let out = root.join("editor.edn");
        b.materialize(&out, false).unwrap();
        b.materialize(&out, true).unwrap();
        assert!(parse(&fs::read_to_string(&out).unwrap()).is_ok());
        let renamed = generate(&BTreeMap::from([("clock".into(), "clock/now".into())])).unwrap();
        assert!(
            renamed
                .materialize(&out, true)
                .unwrap_err()
                .contains("stale")
        );
        assert!(
            renamed
                .materialize(&out, false)
                .unwrap_err()
                .contains("overwrite")
        );
        assert_eq!(fs::read_to_string(&out).unwrap(), b.render().unwrap());
        for var in ["host.calc/step", "suss.wit/reserved", "x/y/z"] {
            assert!(generate(&BTreeMap::from([("clock".into(), var.into())])).is_err());
        }
        let basis = Basis::from_edn(
            &root.join("deps.edn"),
            r#"{:suss/wit {demo/api {:local/root "demo.wit"}}}"#,
        )
        .unwrap();
        let mut opts=parse(r#"{:wit demo/api :bindings host :imports {"clock" clock/now} :exports {"run" app/run}}"#).unwrap();
        let mut missing = opts.clone();
        missing.remove(&Value::keyword("exports"));
        assert!(
            basis
                .bind_world(&mut missing)
                .unwrap_err()
                .contains("missing :exports")
        );
        let mut swapped = opts.clone();
        swapped.insert(
            Value::keyword("imports"),
            Value::Map(Manifest::from([(
                Value::String("run".into()),
                qualified("app/run").unwrap(),
            )])),
        );
        assert!(
            basis
                .bind_world(&mut swapped)
                .unwrap_err()
                .contains("not an import")
        );
        basis.bind_world(&mut opts).unwrap();
        let imports = declarations(&opts, "imports").unwrap();
        assert_eq!(imports.len(), 2);
        assert_eq!(
            imports[&Value::String("clock".into())],
            qualified("clock/now").unwrap()
        );
        fs::write(&path, source.replace("s64", "u32")).unwrap();
        assert!(
            generate(&BTreeMap::new())
                .unwrap()
                .materialize(&out, true)
                .is_err()
        );
    }

    #[test]
    fn versioned_interfaces_need_distinct_runtime_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("deps")).unwrap();
        for version in ["1.0.0", "2.0.0"] {
            fs::write(
                root.join(format!("deps/version-{version}.wit")),
                format!("package demo:calc@{version}; interface api {{ step: func() -> s64; }}"),
            )
            .unwrap();
        }
        fs::write(root.join("app.wit"),"package demo:app; world app { import demo:calc/api@1.0.0; import demo:calc/api@2.0.0; }").unwrap();
        let generate = |renames| Bindings::generate(root, None, "host", &renames);
        let error = generate(BTreeMap::new()).unwrap_err();
        assert!(error.contains("collision"), "{error}");
        let key = "demo:calc/api@2.0.0#step";
        let bindings = generate(BTreeMap::from([(key.into(), "host.v2/step".into())])).unwrap();
        assert_eq!(bindings.imports[key].var, "host.v2/step");
        assert_eq!(
            bindings.imports[key].interface.as_deref(),
            Some("demo:calc/api@2.0.0")
        );
        assert_eq!(
            bindings.imports["demo:calc/api@1.0.0#step"].var,
            "host.api/step"
        );
    }
    #[test]
    fn freshness_tracks_nested_fields_but_not_implementation_code() {
        let dir = tempfile::tempdir().unwrap();
        let wit = dir.path().join("app.wit");
        let out = dir.path().join("view.edn");
        let source = "package demo:api; world app { record payload { n: u32 } import step: func(x: payload); }";
        fs::write(&wit, source).unwrap();
        let generate =
            |path: &Path| Bindings::generate(path, None, "host", &BTreeMap::new()).unwrap();
        generate(&wit).materialize(&out, false).unwrap();
        fs::write(&wit, source.replace("u32", "u64")).unwrap();
        assert!(
            generate(&wit)
                .materialize(&out, true)
                .unwrap_err()
                .contains("stale")
        );
        let component = dir.path().join("provider.wasm");
        let render = |revision: u8| {
            let mut bytes = super::super::tests::provider(
                "package demo:api; world provider { export value: func() -> u32; }",
            );
            // A provider-specific custom section is not part of the contract.
            bytes.extend_from_slice(&[0, 3, 1, b'x', revision]);
            fs::write(&component, bytes).unwrap();
            generate(&component).render().unwrap()
        };
        assert_eq!(render(1), render(2));
    }
}
