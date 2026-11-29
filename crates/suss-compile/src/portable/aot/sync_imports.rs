//! Bind synchronous selected functions inside the existing serial async assembly.
//! Value projection, transfer and retirement reuse the synchronous AOT invokers.
use super::{Diagnostic, composite, error, imports};
use crate::portable::resolve::Global;
use suss_reader::Symbol;
use wit_parser::{FunctionKind, Resolve};

pub(crate) const SCHEMA_MODULE: &str = "suss.sync.schema";
pub(crate) struct Binding<'a> {
    pub path: String,
    pub function: &'a wit_parser::Function,
    pub global: &'a Global,
}
pub(crate) struct Plan<'a> {
    registry: composite::Registry<'a>,
    imports: Vec<imports::Import>,
    globals: Vec<Global>,
}
impl<'a> Plan<'a> {
    pub fn new(resolve: &'a Resolve, bindings: &[Binding<'_>]) -> Result<Self, Diagnostic> {
        let mut registry = composite::Registry::new(resolve);
        let mut imports = Vec::new();
        let mut globals = Vec::new();
        for binding in bindings {
            if binding.function.kind != FunctionKind::Freestanding {
                return Err(error(
                    "Synchronous mixed import requires a freestanding function",
                ));
            }
            for ty in binding
                .function
                .params
                .iter()
                .map(|p| p.ty)
                .chain(binding.function.result)
            {
                registry.add(ty)?;
            }
            imports.push(imports::Import {
                name: binding.path.clone(),
                source: Symbol::namespaced(binding.global.namespace(), binding.global.name()),
                wit: binding.function.clone(),
                // Interface/type publication belongs to the shared world encoder;
                // this module only imports already lowered canonical functions.
                interface: None,
            });
            globals.push(binding.global.clone());
        }
        Ok(Self {
            registry,
            imports,
            globals,
        })
    }
    pub fn schema_source(&self) -> Option<String> {
        (!self.registry.nodes.is_empty()).then(|| self.registry.source())
    }
    pub fn module(&self) -> Result<Vec<u8>, Diagnostic> {
        let initializers = if self.registry.nodes.is_empty() {
            vec![]
        } else {
            vec![SCHEMA_MODULE.to_owned()]
        };
        super::adapter(
            &[],
            &initializers,
            false,
            false,
            &self.registry,
            &self.imports,
            &self.globals,
            None,
            &[],
            super::AdapterInitialization::Bindings,
        )
    }
}
