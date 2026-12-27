//! A session has no AOT entry component. Re-export each configured import
//! through the canonical ABI, then apply the same typed provider graph.
use super::*;
use wasm_encoder::{ComponentBuilder, ComponentExportKind, ComponentTypeRef, PrimitiveValType};

fn scalar(name: &str) -> Result<PrimitiveValType, String> {
    match name {
        "s32" => Ok(PrimitiveValType::S32),
        "u32" => Ok(PrimitiveValType::U32),
        "s64" => Ok(PrimitiveValType::S64),
        _ => Err(format!(
            "unsupported live provider type {name}. Use a packaged component"
        )),
    }
}

impl Basis {
    pub fn session_component(
        &self,
        build: &str,
    ) -> Result<(bindings::Bindings, Plan, Vec<u8>), String> {
        let builds = self.named_builds()?;
        let opts = map(
            builds
                .get(&Value::keyword(build.trim_start_matches(':')))
                .ok_or_else(|| format!("unknown build {build}"))?,
            build,
        )?;
        if opts.get(&Value::keyword("target")) == Some(&Value::keyword("browser")) {
            return Err("live component sessions require a native target".into());
        }
        let namespace = symbol(
            opts.get(&Value::keyword("bindings"))
                .ok_or("live sessions require :bindings")?,
            ":bindings",
        )?;
        let (_, view) = self.world_declarations(opts, &namespace)?;
        if view.imports.is_empty() {
            return Err(format!("build {build} has no provider imports"));
        }
        let mut adapter = ComponentBuilder::default();
        let mut requirements = Requirements::default();
        for (name, d) in &view.imports {
            if d.interface.is_some() || d.asynchronous || d.parameters.len() > 16 {
                return Err(format!(
                    "{name}: live providers require synchronous world functions with up to 16 scalar arguments"
                ));
            }
            let params = d
                .parameters
                .iter()
                .map(|(name, ty)| Ok((name.as_str(), scalar(ty)?)))
                .collect::<Result<Vec<_>, String>>()?;
            let result = scalar(
                d.result
                    .as_deref()
                    .ok_or("live providers require one integer result")?,
            )?;
            let (ty, mut signature) = adapter.type_function(None);
            signature.params(params).result(Some(result.into()));
            let import = adapter.import(name.as_str(), ComponentTypeRef::Func(ty));
            let core = adapter.lower_func(None, import, []);
            let lift = adapter.lift_func(None, core, ty, []);
            let export = format!("call-{name}");
            adapter.export(export.as_str(), ComponentExportKind::Func, lift, None);
            requirements.imports.insert(name.clone());
            requirements.exports.insert(export);
        }
        for mandatory in names(opts, "required-imports")? {
            if !requirements.imports.contains(&mandatory) {
                return Err(format!("missing mandatory import {mandatory}"));
            }
        }
        let (plan, bytes) = self.link(build, opts, adapter.finish(), requirements)?;
        if !plan.host_imports.is_empty() {
            return Err(format!(
                "build {build}: host imports {:?} denied in live sessions. Use run with explicit grants",
                plan.host_imports
            ));
        }
        Ok((view, plan, bytes))
    }
}

#[test]
fn live_adapter_validates_provider_before_instantiation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("api.wit"),
        "package demo:api; world app { import value: func() -> u32; }",
    )
    .unwrap();
    let basis=Basis::from_edn(&root.join("deps.edn"),r#"{:suss/components {demo/lib {:local/root "provider.wasm"}}
      :suss/builds {:app {:wit "api.wit" :bindings demo.host :providers {"value" {:component demo/lib}}}}}"#).unwrap();
    assert!(
        basis
            .session_component("app")
            .unwrap_err()
            .contains("provider.wasm")
    );
    fs::write(root.join("provider.wasm"), super::tests::provider(42)).unwrap();
    let (view, plan, bytes) = basis.session_component("app").unwrap();
    assert_eq!(view.imports["value"].var, "demo.host/value");
    assert_eq!(plan.edges.len(), 1);
    assert!(plan.host_imports.is_empty());
    wasmparser::Validator::new().validate_all(&bytes).unwrap();
}
