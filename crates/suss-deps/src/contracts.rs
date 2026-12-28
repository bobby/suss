//! Resolve WIT and component types as data. No runtime or foreign build tools.
use super::*;
mod artifacts;
pub mod bindings;
mod builds;
pub mod composition;
mod outputs;
use sha2::{Digest, Sha256};
use wit_parser::{PackageId, Resolve, WorldId};

#[derive(Debug, Default, Serialize)]
pub struct Contracts {
    pub packages: BTreeMap<String, Package>,
    pub components: BTreeMap<String, Component>,
    pub builds: BTreeMap<String, Build>,
}

#[derive(Debug, Serialize)]
pub struct Package {
    pub path: PathBuf,
    pub identity: String,
    pub sha256: String,
    pub dependencies: Vec<String>,
    pub worlds: BTreeMap<String, Ports>,
}
#[derive(Debug, Serialize)]
pub struct Ports {
    pub imports: Vec<String>,
    pub exports: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct Component {
    pub path: PathBuf,
    pub sha256: String,
    pub ports: Ports,
}
#[derive(Debug, Serialize)]
pub struct Build {
    pub package: String,
    pub world: String,
    pub providers: BTreeMap<String, Provider>,
}
#[derive(Debug, Serialize)]
pub struct Provider {
    pub component: String,
    pub export: String,
}

fn ports(resolve: &Resolve, id: WorldId) -> Ports {
    let w = &resolve.worlds[id];
    Ports {
        imports: w
            .imports
            .keys()
            .map(|key| resolve.name_world_key(key))
            .collect(),
        exports: w
            .exports
            .keys()
            .map(|key| resolve.name_world_key(key))
            .collect(),
    }
}

fn map<'a>(v: &'a Value, context: &str) -> Result<&'a Manifest, String> {
    match v.unmeta() {
        Value::Map(m) => Ok(m),
        _ => Err(format!("{context}: expected a map")),
    }
}

fn string<'a>(v: &'a Value, context: &str) -> Result<&'a str, String> {
    match v.unmeta() {
        Value::String(s) if !s.is_empty() => Ok(s),
        _ => Err(format!("{context}: expected a nonempty string")),
    }
}

fn symbol(v: &Value, context: &str) -> Result<String, String> {
    match v.unmeta() {
        Value::Symbol(_) => edn::print(v).map_err(|e| e.to_string()),
        _ => Err(format!("{context}: expected a symbol")),
    }
}

fn declarations(data: &Manifest, key: &str) -> Result<Manifest, String> {
    data.get(&Value::keyword(key))
        .map(|v| map(v, key).cloned())
        .unwrap_or_else(|| Ok(Manifest::new()))
}

fn local(base: &Path, coord: &Manifest, name: &str) -> Result<PathBuf, String> {
    let root = coord
        .get(&Value::keyword("local/root"))
        .ok_or_else(|| format!("{name}: expected :local/root"))?;
    physical(&base.join(string(root, ":local/root")?))
}

struct Contract {
    graph: Resolve,
    id: PackageId,
}

impl Contract {
    fn select(&self, opts: &Manifest, context: &str) -> Result<WorldId, String> {
        let requested = opts
            .get(&Value::keyword("wit-world"))
            .map(|v| string(v, ":wit-world"))
            .transpose()?;
        let id = self
            .graph
            .select_world(&[self.id], requested)
            .map_err(|e| format!("{context}: {e:#}"))?;
        if self.graph.worlds[id].package != Some(self.id) {
            return Err(format!(
                "{context}: selected world belongs to a different package"
            ));
        }
        Ok(id)
    }
}

fn load(path: PathBuf) -> Result<(Package, Contract), String> {
    let mut graph = Resolve::new();
    let (id, files) = graph
        .push_path(&path)
        .map_err(|e| format!("{}: {e:#}", path.display()))?;
    let package = &graph.packages[id];
    let identity = package.name.to_string();
    let mut dependencies = graph
        .packages
        .iter()
        .filter(|(other, _)| *other != id)
        .map(|(_, p)| p.name.to_string())
        .collect::<Vec<_>>();
    dependencies.sort();
    let worlds = package
        .worlds
        .iter()
        .map(|(name, id)| (name.clone(), ports(&graph, *id)))
        .collect();
    let mut hash = Sha256::new();
    let mut paths = files.paths().collect::<Vec<_>>();
    paths.sort();
    for source in paths {
        let relative = source.strip_prefix(&path).unwrap_or(source);
        let name = relative.to_str().ok_or("non-UTF8 WIT path")?;
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update(Sha256::digest(
            fs::read(source).map_err(|e| format!("{}: {e}", source.display()))?,
        ));
    }
    Ok((
        Package {
            path,
            identity,
            dependencies,
            worlds,
            sha256: format!("{:x}", hash.finalize()),
        },
        Contract { graph, id },
    ))
}

// wit-component encodes each world as an exported wrapper type with one
// component export. Use wasmparser's type relation in a single validator
// arena, so equal export names cannot hide a mismatched function signature.
fn world_type<'a>(
    types: &'a wasmparser::types::Types,
    world: &str,
) -> Option<&'a wasmparser::component_types::ComponentType> {
    use wasmparser::component_types::{ComponentAnyTypeId, ComponentEntityType};
    let ComponentEntityType::Type {
        referenced: ComponentAnyTypeId::Component(wrapper),
        ..
    } = types.component_item_for_export(world)?.ty
    else {
        return None;
    };
    let ComponentEntityType::Component(id) = types[wrapper].exports.values().next()?.ty else {
        return None;
    };
    Some(&types[id])
}

#[derive(Default)]
struct Identities {
    named: BTreeMap<String, PathBuf>,
    roots: BTreeMap<String, PathBuf>,
    definitions: BTreeMap<String, (PathBuf, Vec<u8>)>,
}

impl Identities {
    fn register(
        &mut self,
        package: &Package,
        contract: &Contract,
        named: bool,
    ) -> Result<(), String> {
        let duplicate = |id: &str, previous: &Path| {
            format!(
                "duplicate WIT package {id} at {} and {}",
                previous.display(),
                package.path.display()
            )
        };
        if named {
            if let Some(previous) = self
                .named
                .insert(package.identity.clone(), package.path.clone())
            {
                return Err(duplicate(&package.identity, &previous));
            }
        }
        if let Some(previous) = self
            .roots
            .insert(package.identity.clone(), package.path.clone())
        {
            if previous != package.path {
                return Err(duplicate(&package.identity, &previous));
            }
        }
        // Different package roots may vendor identical dependencies. Compare
        // resolved definitions so conflicts inside deps/ cannot go unnoticed.
        for (id, pkg) in contract.graph.packages.iter() {
            let name = pkg.name.to_string();
            let encoded = wit_component::encode(&contract.graph, id)
                .map_err(|e| format!("{}: {e:#}", package.path.display()))?;
            let digest = Sha256::digest(encoded).to_vec();
            if let Some((previous, prior)) = self
                .definitions
                .insert(name.clone(), (package.path.clone(), digest.clone()))
            {
                if prior != digest {
                    return Err(duplicate(&name, &previous));
                }
            }
        }
        Ok(())
    }
}

impl Basis {
    /// The observed manifest. A POM cannot declare Suss contracts.
    fn library_manifest(&self, lib: &Library) -> Result<Manifest, String> {
        let text = self
            .graph
            .inputs
            .get(&lib.manifest)
            .ok_or("missing library manifest")?;
        let text = text.trim_start_matches('\u{feff}').trim_start();
        if text.starts_with('<') {
            return Ok(Manifest::new());
        }
        parse(text)
    }

    // Resolve declaration precedence before acquiring anything. Project
    // overrides may replace an unavailable dependency contract.
    fn wit_coordinates(&self) -> Result<BTreeMap<Value, (Option<&Library>, Value)>, String> {
        let mut coordinates = BTreeMap::new();
        for (name, lib) in &self.graph.libraries {
            let data = self.library_manifest(lib).map_err(|e| format!("{name}: {e}"))?;
            for (key, value) in declarations(&data, "suss/wit")? {
                if let Some((Some(other), _)) = coordinates.insert(key.clone(), (Some(lib), value))
                {
                    return Err(format!(
                        "duplicate WIT declaration {} at {} and {}",
                        symbol(&key, name)?,
                        other.root.display(),
                        lib.root.display()
                    ));
                }
            }
        }
        for source in [&self.data, &self.args] {
            for (key, value) in declarations(source, "suss/wit")? {
                coordinates.insert(key, (None, value));
            }
        }
        Ok(coordinates)
    }

    /// Selected WIT packages, including those contributed by libraries.
    pub fn wit_paths(&self) -> Result<Vec<PathBuf>, String> {
        Ok(self.package_paths(None)?.into_values().collect())
    }

    fn package_paths(&self, selected: Option<&str>) -> Result<BTreeMap<Value, PathBuf>, String> {
        let mut packages = BTreeMap::new();
        for (key, (library, value)) in self.wit_coordinates()? {
            let name = symbol(&key, ":suss/wit")?;
            if selected.is_some_and(|target| target != name) {
                continue;
            }
            let coord = map(&value, &name)?;
            let path =
                if let Some((path, _)) = self.remote_contract(&name, coord, library, false)? {
                    path
                } else {
                    let base = library.map_or(&self.project_root, |l| &l.root);
                    let path = local(base, coord, &name)?;
                    if library.is_some_and(|l| l.revision.is_some()) && !path.starts_with(base) {
                        return Err(format!(
                            "{name}: WIT path escapes Git library {}",
                            base.display()
                        ));
                    }
                    path
                };
            packages.insert(key, path);
        }
        Ok(packages)
    }

    pub fn contracts(&self, contracts_only: bool) -> Result<Contracts, String> {
        let mut report = Contracts::default();
        let effective = |key| -> Result<Manifest, String> {
            let mut entries = declarations(&self.data, key)?;
            entries.extend(declarations(&self.args, key)?);
            Ok(entries)
        };
        let packages = self.package_paths(None)?;
        let mut resolved = BTreeMap::new();
        let mut origins = Identities::default();
        for (key, path) in packages {
            let name = symbol(&key, ":suss/wit")?;
            let (package, contract) = load(path)?;
            origins.register(&package, &contract, true)?;
            resolved.insert(name.clone(), contract);
            report.packages.insert(name, package);
        }
        let mut validator = wasmparser::Validator::new();
        let mut provided = BTreeMap::new();
        if !contracts_only {
            for (key, value) in effective("suss/components")? {
                let name = symbol(&key, ":suss/components")?;
                let coord = map(&value, &name)?;
                let path = self.artifact_path(&name, coord, false)?;
                let context = format!("{name} at {}", path.display());
                let bytes = fs::read(&path).map_err(|e| format!("{context}: {e}"))?;
                if !wasmparser::Parser::is_component(&bytes) {
                    return Err(format!(
                        "{context}: expected a WebAssembly component, bare core modules are unsupported"
                    ));
                }
                let types = validator
                    .validate_all(&bytes)
                    .map_err(|e| format!("{context}: {e}"))?;
                validator.reset();
                provided.insert(name.clone(), types);
                let wit_component::DecodedWasm::Component(graph, id) =
                    wit_component::decode(&bytes).map_err(|e| format!("{context}: {e:#}"))?
                else {
                    return Err(format!(
                        "{context}: expected a component implementation, found encoded WIT"
                    ));
                };
                if let Some(wit) = coord.get(&Value::keyword("wit")) {
                    let target = symbol(wit, &context)?;
                    let contract = resolved
                        .get(&target)
                        .ok_or_else(|| format!("{context}: unknown WIT {target}"))?;
                    let world = contract.select(coord, &context)?;
                    wit_component::targets(&contract.graph, world, &bytes).map_err(|e| {
                        format!(
                            "{context}: incompatible with {}: {e:#}",
                            report.packages[&target].path.display()
                        )
                    })?;
                }
                report.components.insert(
                    name,
                    Component {
                        path,
                        sha256: format!("{:x}", Sha256::digest(&bytes)),
                        ports: ports(&graph, id),
                    },
                );
            }
        }
        let builds = self.named_builds()?;
        if builds.keys().any(|key| !matches!(key, Value::Keyword(_))) {
            return Err(format!(
                "{}: :suss/builds requires keyword build names",
                self.manifest
                    .as_deref()
                    .unwrap_or(&self.project_root)
                    .display()
            ));
        }
        for (key, value) in builds {
            let name = edn::print(&key).map_err(|e| e.to_string())?;
            let opts = map(&value, &name)?;
            let Some(wit) = opts.get(&Value::keyword("wit")) else {
                if opts.contains_key(&Value::keyword("providers"))
                    || opts.contains_key(&Value::keyword("wit-world"))
                {
                    return Err(format!(
                        "{}: {name} requires :wit for :providers or :wit-world",
                        self.manifest
                            .as_deref()
                            .unwrap_or(&self.project_root)
                            .display()
                    ));
                }
                continue;
            };
            let target = match wit {
                Value::String(path) => {
                    let key = format!("{name}/wit");
                    let (package, contract) = load(physical(&self.project_root.join(path))?)?;
                    origins.register(&package, &contract, false)?;
                    report.packages.insert(key.clone(), package);
                    resolved.insert(key.clone(), contract);
                    key
                }
                v => symbol(v, &name)?,
            };
            let contract = resolved
                .get(&target)
                .ok_or_else(|| format!("{name}: unknown WIT {target}"))?;
            let package = &report.packages[&target];
            let context = format!("{name} at {}", package.path.display());
            let id = contract.select(opts, &context)?;
            let world = contract.graph.worlds[id].name.clone();
            let mut providers = BTreeMap::new();
            let bindings = declarations(opts, "providers")?;
            let expected = if contracts_only || bindings.is_empty() {
                None
            } else {
                let encoded = wit_component::encode(&contract.graph, contract.id)
                    .map_err(|e| format!("{context}: {e:#}"))?;
                let types = validator
                    .validate_all(&encoded)
                    .map_err(|e| format!("{context}: {e}"))?;
                validator.reset();
                Some(types)
            };
            for (import, binding) in bindings {
                let import = string(&import, ":providers")?;
                if !package.worlds[&world].imports.iter().any(|i| i == import) {
                    return Err(format!("{context}: world {world} has no import {import}"));
                }
                let binding = map(&binding, import)?;
                let component = symbol(
                    binding
                        .get(&Value::keyword("component"))
                        .ok_or_else(|| format!("{context}: {import} missing :component"))?,
                    import,
                )?;
                let export = binding
                    .get(&Value::keyword("export"))
                    .map(|e| string(e, ":export"))
                    .transpose()?
                    .unwrap_or(import);
                if let Some(expected) = &expected {
                    let provider = report
                        .components
                        .get(&component)
                        .ok_or_else(|| format!("{context}: missing component {component}"))?;
                    let types = &provided[&component];
                    let actual = types.component_item_for_export(export).ok_or_else(|| {
                        format!(
                            "{context}: {} has no export {export}",
                            provider.path.display()
                        )
                    })?;
                    let required = world_type(expected, &world)
                        .and_then(|ty| ty.imports.get(import))
                        .ok_or_else(|| format!("{context}: missing encoded import {import}"))?;
                    if !wasmparser::component_types::ComponentEntityType::is_subtype_of(
                        &actual.ty,
                        types.as_ref(),
                        &required.ty,
                        expected.as_ref(),
                    ) {
                        return Err(format!(
                            "{context}: incompatible import {import} and export {export} from {}",
                            provider.path.display()
                        ));
                    }
                }
                providers.insert(
                    import.to_string(),
                    Provider {
                        component,
                        export: export.into(),
                    },
                );
            }
            report.builds.insert(
                name,
                Build {
                    package: target,
                    world,
                    providers,
                },
            );
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wit_parser::{LiftLowerAbi, ManglingAndAbi};

    const WIT: &str = "package demo:codec@1.0.0;
        interface api { encode: func(x: u32) -> u32; }
        world app { import api; }
        world provider { export api; }";
    const EDN: &str = r#"
        {:suss/wit {demo/codec {:local/root "wit"}}
         :suss/components {demo/native {:local/root "provider.wasm" :wit demo/codec :wit-world "provider"}}
         :suss/builds {:app {:wit demo/codec :wit-world "app"
            :providers {"demo:codec/api@1.0.0" {:component demo/native}}}
            :other {:wit demo/codec :wit-world "provider"}}
         :aliases {:alt {:suss/components {demo/native {:local/root "other.wasm"}}}}}"#;

    pub(super) fn provider(wit: &str) -> Vec<u8> {
        let mut graph = Resolve::new();
        let pkg = graph.push_str("codec.wit", wit).unwrap();
        let id = graph.select_world(&[pkg], Some("provider")).unwrap();
        let mut module =
            wit_component::dummy_module(&graph, id, ManglingAndAbi::Legacy(LiftLowerAbi::Sync));
        wit_component::embed_component_metadata(
            &mut module,
            &graph,
            id,
            wit_component::StringEncoding::UTF8,
        )
        .unwrap();
        wit_component::ComponentEncoder::default()
            .module(&module)
            .unwrap()
            .validate(true)
            .encode()
            .unwrap()
    }

    #[test]
    fn inspect_wiring_and_validate_components_without_execution() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        fs::create_dir(base.join("wit")).unwrap();
        fs::write(base.join("wit/codec.wit"), WIT).unwrap();
        let basis = Basis::from_edn(&base.join("deps.edn"), EDN).unwrap();
        let contracts = basis.contracts(true).unwrap();
        assert_eq!(contracts.builds.len(), 2);
        assert_eq!(contracts.builds[":app"].world, "app");
        assert!(contracts.components.is_empty());
        assert!(
            basis
                .contracts(false)
                .unwrap_err()
                .contains("provider.wasm")
        );
        let file = base.join("provider.wasm");
        fs::write(&file, b"\0asm\x01\0\0\0").unwrap();
        assert!(basis.contracts(false).unwrap_err().contains("bare core"));
        fs::write(&file, provider(&WIT.replace("u32", "u64"))).unwrap();
        assert!(basis.contracts(false).unwrap_err().contains("incompatible"));
        let implicit = Basis::from_edn(
            &base.join("deps.edn"),
            &EDN.replace(":wit demo/codec :wit-world \"provider\"}", "}"),
        )
        .unwrap();
        assert!(
            implicit
                .contracts(false)
                .unwrap_err()
                .contains("incompatible import")
        );
        let bytes = provider(WIT);
        fs::write(&file, &bytes).unwrap();
        let full = basis.contracts(false).unwrap();
        assert_eq!(full.packages["demo/codec"].identity, "demo:codec@1.0.0");
        assert_eq!(
            full.components["demo/native"].ports.exports,
            ["demo:codec/api@1.0.0"]
        );
        assert!(basis.render(None, true).unwrap().contains("demo/native"));
        assert!(basis.render(None, false).unwrap().contains("demo/native"));
        let mut other = bytes;
        // A custom section changes the provider bytes without changing its type.
        other.extend([0, 2, 1, b'x']);
        fs::write(base.join("other.wasm"), other).unwrap();
        let layers = Layers {
            project: parse(EDN).unwrap(),
            ..Default::default()
        };
        let (alt, _) = Basis::from_layers(base, None, layers, &[Value::keyword("alt")]).unwrap();
        let alt = alt.contracts(false).unwrap();
        assert_ne!(
            full.components["demo/native"].sha256,
            alt.components["demo/native"].sha256
        );
        assert_eq!(
            full.packages["demo/codec"].sha256,
            alt.packages["demo/codec"].sha256
        );
        let ambiguous = Basis::from_edn(
            &base.join("deps.edn"),
            &EDN.replace(":wit-world \"app\"", ""),
        )
        .unwrap();
        assert!(ambiguous.contracts(true).unwrap_err().contains("wit"));
    }

    #[test]
    fn nested_packages_from_library_and_duplicate_identities() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let dir = base.join("lib/wit");
        fs::create_dir_all(dir.join("deps")).unwrap();
        fs::write(dir.join("deps/codec.wit"), WIT).unwrap();
        fs::write(
            dir.join("app.wit"),
            "package demo:client; world app { import demo:codec/api@1.0.0; }",
        )
        .unwrap();
        fs::write(
            base.join("lib/deps.edn"),
            r#"{:suss/wit {demo/app {:local/root "wit"}}}"#,
        )
        .unwrap();
        let source =
            r#"{:deps {demo/lib {:local/root "lib"}} :suss/builds {:client {:wit demo/app}}}"#;
        let basis = Basis::from_edn(&base.join("deps.edn"), source).unwrap();
        let packages = basis.contracts(true).unwrap().packages;
        assert_eq!(packages["demo/app"].dependencies, ["demo:codec@1.0.0"]);
        let duplicate = source.replace(
            ":suss/builds",
            r#":suss/wit {demo/duplicate {:local/root "lib/wit"}} :suss/builds"#,
        );
        let basis = Basis::from_edn(&base.join("deps.edn"), &duplicate).unwrap();
        assert!(
            basis
                .contracts(true)
                .unwrap_err()
                .contains("duplicate WIT package demo:client")
        );
    }

    #[test]
    fn explicit_paths_and_nested_dependencies_share_identity_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let inspect = |text: &str| {
            Basis::from_edn(&root.join("deps.edn"), text)
                .unwrap()
                .contracts(true)
        };
        for (name, ty) in [("one", "u32"), ("two", "u64")] {
            let dir = root.join(name);
            fs::create_dir_all(dir.join("deps")).unwrap();
            let source = WIT.replace("u32", ty);
            fs::write(root.join(format!("{name}.wit")), &source).unwrap();
            fs::write(dir.join("deps/codec.wit"), source).unwrap();
            fs::write(
                dir.join("app.wit"),
                format!("package demo:{name}; world client {{ import demo:codec/api@1.0.0; }}"),
            )
            .unwrap();
        }
        let builds = r#"{:suss/builds {:a {:wit "one.wit" :wit-world "app"} :b {:wit "two.wit" :wit-world "provider"}}}"#;
        let collision = r#"{:suss/wit {demo/wit {:local/root "one.wit"}}
          :suss/builds {demo {:wit "two.wit"} :later {:wit demo/wit}}}"#;
        assert!(
            inspect(collision)
                .unwrap_err()
                .contains("keyword build names")
        );
        let err = inspect(builds).unwrap_err();
        assert!(err.contains("one.wit") && err.contains("two.wit"), "{err}");
        inspect(&builds.replace("two.wit", "./one.wit")).unwrap();
        let nested = r#"{:suss/builds {:a {:wit "one"} :b {:wit "two"}}}"#;
        assert!(
            inspect(nested)
                .unwrap_err()
                .contains("duplicate WIT package demo:codec")
        );
        fs::copy(root.join("one.wit"), root.join("two/deps/codec.wit")).unwrap();
        inspect(nested).unwrap();
        let err = inspect("{:suss/builds {:app {:providers {}}}}").unwrap_err();
        assert!(
            err.contains("deps.edn") && err.contains(":app requires :wit"),
            "{err}"
        );
    }
    #[test]
    fn distinguish_async_signatures_and_nominal_resource_uses() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let edn = r#"{:suss/components {demo/native {:local/root "provider.wasm"}}
                 :suss/builds {:app {:wit "codec.wit" :wit-world "app"
                   :providers {"demo:codec/api@1.0.0" {:component demo/native}}}}}"#;
        let basis = Basis::from_edn(&root.join("deps.edn"), edn).unwrap();
        let resources = WIT.replace(
            "encode: func(x: u32)",
            "resource left; resource right; encode: func(x: borrow<left>)",
        );
        for (contract, actual) in [
            (
                WIT.replace("encode: func", "encode: async func"),
                WIT.to_owned(),
            ),
            (
                resources.clone(),
                resources.replace("borrow<left>", "borrow<right>"),
            ),
        ] {
            fs::write(root.join("codec.wit"), contract).unwrap();
            fs::write(root.join("provider.wasm"), provider(&actual)).unwrap();
            let diagnostic = basis.contracts(false).unwrap_err();
            assert!(
                diagnostic.contains("incompatible import demo:codec/api@1.0.0"),
                "{diagnostic}"
            );
        }
    }
}
