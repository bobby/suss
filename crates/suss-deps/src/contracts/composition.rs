//! Link already-built components. Composition constructs a typed component
//! graph and never instantiates guest code in a host runtime.
use super::*;
use std::collections::BTreeSet;
use wasm_compose::graph::{Component as Node, CompositionGraph, EncodeOptions, InstanceId};

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Plan {
    pub requirements: Requirements,
    pub instances: BTreeMap<String, String>,
    pub digests: BTreeMap<String, String>,
    pub edges: Vec<Connection>,
    pub host_imports: BTreeSet<String>,
    pub exports: BTreeSet<String>,
}

/// Names retained by lowering, prior to substitution of provider instances.
/// The selected contract remains authoritative for types and mandatory edges.
#[derive(Debug, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    pub imports: BTreeSet<String>,
    pub exports: BTreeSet<String>,
}

#[derive(Debug, Serialize)]
pub struct Connection {
    pub consumer: String,
    pub import: String,
    pub provider: String,
    pub export: String,
}

fn names(options: &Manifest, key: &str) -> Result<BTreeSet<String>, String> {
    let Some(items) = options.get(&Value::keyword(key)) else {
        return Ok(BTreeSet::new());
    };
    let Value::Vector(items) = items else {
        return Err(format!(":{key} must be a vector of import names"));
    };
    items
        .iter()
        .map(|item| string(item, key).map(String::from))
        .collect()
}

fn selected<'a>(builds: &'a Manifest, build: &str) -> Result<(String, &'a Manifest), String> {
    let key = Value::keyword(build.trim_start_matches(':'));
    let name = edn::print(&key).map_err(|e| e.to_string())?;
    let entry = builds
        .get(&key)
        .ok_or_else(|| format!("unknown build {name}"))?;
    Ok((name.clone(), map(entry, &name)?))
}

struct Linker<'a> {
    graph: CompositionGraph<'static>,
    validator: wasmparser::Validator,
    instances: BTreeMap<String, InstanceId>,
    active: BTreeSet<String>,
    providers: &'a Manifest,
    basis: &'a Basis,
    plan: Plan,
}

impl Linker<'_> {
    fn wire(
        &mut self,
        name: &str,
        instance: &str,
        bytes: Vec<u8>,
        opts: &Manifest,
    ) -> Result<InstanceId, String> {
        if let Some(id) = self.instances.get(instance) {
            if self.plan.instances[instance] != name {
                return Err(format!("ambiguous instance {instance}"));
            }
            return Ok(*id);
        }
        if self.plan.instances.contains_key(instance) {
            return Err(format!("ambiguous or cyclic instance {instance}"));
        }
        if !self.active.insert(name.into()) {
            return Err(format!("provider cycle through {name}"));
        }
        if self.active.len() > 128 {
            return Err("provider nesting exceeds 128 levels".into());
        }
        let digest = format!("{:x}", Sha256::digest(&bytes));
        // EDN library names need not satisfy the component name grammar.
        let internal = format!("node{:x}", Sha256::digest(name.as_bytes()));
        let component = if let Some((id, _)) = self.graph.get_component_by_name(&internal) {
            id
        } else {
            let node = Node::from_bytes(&mut self.validator, internal, bytes)
                .map_err(|e| format!("{name}: {e:#}"))?;
            self.graph
                .add_component(node)
                .map_err(|e| format!("{name}: {e:#}"))?
        };
        let id = self
            .graph
            .instantiate(component)
            .map_err(|e| format!("{name}: {e:#}"))?;
        self.plan.instances.insert(instance.into(), name.into());
        self.plan.digests.insert(name.into(), digest);
        let node = self
            .graph
            .get_component(component)
            .ok_or("missing composition node")?;
        let imports = node
            .imports()
            .map(|(idx, key, _)| (key.to_owned(), idx))
            .collect::<BTreeMap<_, _>>();
        let host = names(opts, "host-imports")?;
        let bindings = declarations(opts, "providers")?;
        for key in bindings.keys() {
            let key = string(key, ":providers")?;
            if !imports.contains_key(key) {
                return Err(format!("unused wiring for {name} import {key}"));
            }
        }
        for (import, idx) in imports {
            let context = format!("{instance}.{import}");
            let Some(binding) = bindings.get(&Value::String(import.clone())) else {
                if !host.contains(&import) {
                    return Err(format!(
                        "{context}: missing provider or explicit :host-imports declaration"
                    ));
                }
                self.plan.host_imports.insert(import);
                continue;
            };
            if host.contains(&import) {
                return Err(format!("{context}: ambiguous host and component binding"));
            }
            let binding = map(binding, &context)?;
            let provider = symbol(
                binding
                    .get(&Value::keyword("component"))
                    .ok_or_else(|| format!("{context}: missing :component"))?,
                &context,
            )?;
            let export = binding
                .get(&Value::keyword("export"))
                .map(|v| string(v, ":export"))
                .transpose()?
                .unwrap_or(&import);
            let alias = binding
                .get(&Value::keyword("instance"))
                .map(|v| string(v, ":instance"))
                .transpose()?
                .unwrap_or(&provider);
            let edge = format!("{context} -> {alias}.{export}");
            let source = (|| {
                let key = &binding[&Value::keyword("component")];
                let options = map(
                    self.providers
                        .get(key)
                        .ok_or_else(|| format!("unknown provider {provider}"))?,
                    &provider,
                )?;
                let path = self.basis.artifact_path(&provider, options, false)?;
                let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                if let Some(previous) = self.plan.digests.get(&provider) {
                    if *previous != format!("{:x}", Sha256::digest(&bytes)) {
                        return Err(format!("{provider} changed during composition"));
                    }
                }
                if let Some(wit) = options.get(&Value::keyword("wit")) {
                    let (_, contract) = load(self.basis.binding_path(&symbol(wit, &provider)?)?)?;
                    let world = contract.select(options, &provider)?;
                    wit_component::targets(&contract.graph, world, &bytes).map_err(|e| {
                        format!("{}: incompatible provider contract: {e:#}", path.display())
                    })?;
                }
                self.wire(&provider, alias, bytes, options)
            })()
            .map_err(|e| format!("{edge} ({provider}): {e}"))?;
            let (out, _, _) = self
                .graph
                .get_component_of_instance(source)
                .and_then(|(_, node)| node.export_by_name(export))
                .ok_or_else(|| format!("{edge}: missing export"))?;
            self.graph
                .connect(source, Some(out), id, idx)
                .map_err(|e| format!("{edge}: {e:#}"))?;
            self.plan.edges.push(Connection {
                consumer: instance.into(),
                import: import.clone(),
                provider: alias.into(),
                export: export.into(),
            });
        }
        self.active.remove(name);
        self.instances.insert(instance.into(), id);
        Ok(id)
    }
}

impl Basis {
    pub fn compose(&self, build: &str, application: Vec<u8>) -> Result<(Plan, Vec<u8>), String> {
        self.compose_checked(build, application, None)
    }

    /// The bytes to package for a build. A browser package keeps the application
    /// component, whose imports `initialize` supplies, so it has nothing to link.
    pub fn link_output(
        &self,
        build: &str,
        application: Vec<u8>,
        browser: bool,
    ) -> Result<Vec<u8>, String> {
        if browser {
            let builds = self.named_builds()?;
            let (name, opts) = selected(&builds, build)?;
            let host = names(opts, "host-imports")?;
            let requirements = self.requirements(&name, opts, &application)?;
            if let Some(import) = requirements.imports.difference(&host).next() {
                return Err(format!(
                    "{name}: browser import {import} is missing from :host-imports"
                ));
            }
            return Ok(application);
        }
        self.compose(build, application).map(|(_, bytes)| bytes)
    }

    pub fn compose_checked(
        &self,
        build: &str,
        application: Vec<u8>,
        expected: Option<&Requirements>,
    ) -> Result<(Plan, Vec<u8>), String> {
        let builds = self.named_builds()?;
        let (name, opts) = selected(&builds, build)?;
        let requirements = self.requirements(&name, opts, &application)?;
        if let Some(reported) = expected {
            if reported != &requirements {
                return Err(format!(
                    "{name}: compiler requirements {reported:?} differ from application {requirements:?}"
                ));
            }
        }
        self.link(&name, opts, application, requirements)
    }

    /// Check an application against its contract and mandatory imports.
    fn requirements(
        &self,
        name: &str,
        opts: &Manifest,
        application: &[u8],
    ) -> Result<Requirements, String> {
        let path = self.build_wit_path(opts, name)?;
        let (package, contract) = load(path)?;
        let world = contract.select(opts, name)?;
        if !wasmparser::Parser::is_component(application) {
            return Err(format!("{name}: expected an application component"));
        }
        wit_component::targets(&contract.graph, world, application).map_err(|e| {
            format!(
                "{name}: application does not match {}: {e:#}",
                package.path.display()
            )
        })?;
        let wit_component::DecodedWasm::Component(graph, id) =
            wit_component::decode(application).map_err(|e| e.to_string())?
        else {
            return Err("expected component implementation".into());
        };
        let actual = ports(&graph, id);
        let public = package.worlds[&contract.graph.worlds[world].name]
            .exports
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if actual.exports.into_iter().collect::<BTreeSet<_>>() != public {
            return Err(format!("{name}: exports differ from selected world"));
        }
        let imports = actual.imports.into_iter().collect::<BTreeSet<_>>();
        for mandatory in names(opts, "required-imports")? {
            if !imports.contains(&mandatory) {
                return Err(format!("{name}: omitted mandatory import {mandatory}"));
            }
        }
        Ok(Requirements {
            imports,
            exports: public,
        })
    }

    fn link(
        &self,
        name: &str,
        opts: &Manifest,
        application: Vec<u8>,
        requirements: Requirements,
    ) -> Result<(Plan, Vec<u8>), String> {
        let public = requirements.exports.clone();
        let mut components = declarations(&self.data, "suss/components")?;
        components.extend(declarations(&self.args, "suss/components")?);
        let mut linker = Linker {
            graph: CompositionGraph::new(),
            validator: wasmparser::Validator::new(),
            instances: BTreeMap::new(),
            active: BTreeSet::new(),
            providers: &components,
            basis: self,
            plan: Plan {
                requirements,
                exports: public,
                ..Default::default()
            },
        };
        let app = linker.wire("@application", "@application", application, opts)?;
        let bytes = linker
            .graph
            .encode(EncodeOptions {
                define_components: true,
                export: Some(app),
                validate: true,
            })
            .map_err(|e| format!("{name}: cannot compose: {e:#}"))?;
        let wit_component::DecodedWasm::Component(graph, id) =
            wit_component::decode(&bytes).map_err(|e| e.to_string())?
        else {
            return Err("unexpected composed WIT".into());
        };
        let actual = ports(&graph, id);
        if actual.imports.into_iter().collect::<BTreeSet<_>>() != linker.plan.host_imports
            || actual.exports.into_iter().collect::<BTreeSet<_>>() != linker.plan.exports
        {
            return Err(format!("{name}: composed interface differs from plan"));
        }
        Ok((linker.plan, bytes))
    }
}

mod session;

#[cfg(test)]
mod tests {
    use super::*;

    // Use ordinary canonical lift/lower boundaries to exercise real linking.
    fn consumer(import: &str, export: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(component
          (import "{import}" (func $imp (result u32)))
          (core func $lower (canon lower (func $imp)))
          (core module $m
            (import "i" "f" (func $f (result i32)))
            (func (export "out") (result i32) call $f i32.const 1 i32.add))
          (core instance $i (instantiate $m (with "i" (instance (export "f" (func $lower))))))
          (func (export "{export}") (result u32) (canon lift (core func $i "out"))))"#
        ))
        .unwrap()
    }
    pub(super) fn provider(value: u32) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(component
          (core module $m (func (export "f") (result i32) i32.const {value}))
          (core instance $i (instantiate $m))
          (func (export "value") (result u32) (canon lift (core func $i "f"))))"#
        ))
        .unwrap()
    }

    const EDN: &str = r#"
      {:suss/components
        {demo/middle {:local/root "middle.wasm"
                      :providers {"value" {:component demo/leaf}}}
         demo/leaf {:local/root "leaf.wasm"}}
       :suss/builds {:app {:wit "app.wit" :required-imports ["next"]
                          :providers {"next" {:component demo/middle :instance "service"}}}}}"#;

    #[test]
    fn composition_checks_transitive_edges_and_declared_authority() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("app.wit"),"package demo:app; world app { import next: func() -> u32; export run: func() -> u32; }").unwrap();
        fs::write(root.join("middle.wasm"), consumer("value", "next")).unwrap();
        fs::write(root.join("leaf.wasm"), provider(40)).unwrap();
        let compose = |data: &str| {
            Basis::from_edn(&root.join("deps.edn"), data)
                .unwrap()
                .compose("app", consumer("next", "run"))
        };
        let missing = EDN.replace("leaf.wasm", "missing.wasm");
        let error = compose(&missing).unwrap_err();
        assert!(
            error.contains("@application.next -> service.next")
                && error.contains("service.value -> demo/leaf.value")
                && error.contains("missing.wasm"),
            "{error}"
        );
        let other=EDN.replace("{demo/middle",r#"{demo/absent {:local/root "missing.wasm"} demo/middle"#)
            .replace(":app {",r#":unused {:wit "missing.wit" :providers {"foo" {:component demo/absent}}} :app {"#);
        compose(&other).unwrap();
        let (plan, bytes) = compose(EDN).unwrap();
        assert!(plan.host_imports.is_empty());
        assert_eq!(plan.exports, BTreeSet::from(["run".to_string()]));
        assert_eq!(plan.instances["service"], "demo/middle");
        assert_eq!(plan.edges.len(), 2);
        fs::write(root.join("leaf.wasm"), provider(41)).unwrap();
        let (updated, new) = compose(EDN).unwrap();
        assert_ne!(bytes, new);
        assert_ne!(updated.digests["demo/leaf"], plan.digests["demo/leaf"]);
        let unbound = EDN.replace(r#":providers {"value" {:component demo/leaf}}"#, "");
        let error = compose(&unbound).unwrap_err();
        assert!(
            error.contains("service.value") && error.contains("missing provider"),
            "{error}"
        );
        let host = unbound.replace("middle.wasm\"", "middle.wasm\" :host-imports [\"value\"]");
        let (plan, _) = compose(&host).unwrap();
        assert_eq!(plan.host_imports, BTreeSet::from(["value".to_string()]));
        assert!(
            compose(&EDN.replace(":component demo/leaf", ":component demo/middle"))
                .unwrap_err()
                .contains("cycle")
        );
        assert!(
            compose(&EDN.replace("[\"next\"]", "[\"next\" \"missing\"]"))
                .unwrap_err()
                .contains("mandatory")
        );
    }
    #[test]
    fn narrower_world_and_report_agree_before_provider_instantiation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("app.wit"),"package demo:app; world app { import next: func() -> u32; import unused: func(); export run: func() -> u32; }").unwrap();
        let base = r#"{:suss/builds {:app {:wit "app.wit" :host-imports ["next"]}}}"#;
        let compose = |source: &str, report: &Requirements| {
            Basis::from_edn(&root.join("deps.edn"), source)
                .unwrap()
                .compose_checked("app", consumer("next", "run"), Some(report))
        };
        let mut kept = Requirements {
            imports: BTreeSet::from(["next".into()]),
            exports: BTreeSet::from(["run".into()]),
        };
        let (plan, _) = compose(base, &kept).unwrap();
        assert_eq!(plan.host_imports, kept.imports);
        assert_eq!(plan.requirements, kept);
        let fixed = base.replace(
            ":host-imports",
            r#":required-imports ["unused"] :host-imports"#,
        );
        assert!(
            compose(&fixed, &kept)
                .unwrap_err()
                .contains("omitted mandatory import unused")
        );
        kept.imports.insert("unused".into());
        assert!(
            compose(base, &kept)
                .unwrap_err()
                .contains("compiler requirements")
        );
    }
}
