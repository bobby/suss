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
    exports: Vec<super::Export>,
}
impl<'a> Plan<'a> {
    pub fn new(
        resolve: &'a Resolve,
        bindings: &[Binding<'_>],
        exported: &[Binding<'_>],
    ) -> Result<Self, Diagnostic> {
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
        let mut exports = Vec::new();
        for binding in exported {
            if binding.function.kind != FunctionKind::Freestanding {
                return Err(error(
                    "Synchronous mixed export requires a freestanding function",
                ));
            }
            let params = binding
                .function
                .params
                .iter()
                .map(|param| Ok((param.name.clone(), ordinary(resolve, param.ty)?)))
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let result = binding
                .function
                .result
                .map(|ty| ordinary(resolve, ty))
                .transpose()?;
            // The shared adapter's generic schema includes both imported and
            // exported ordinary values, captured before user initialization.
            for ty in params.iter().map(|(_, ty)| *ty).chain(result) {
                if let super::Boundary::Generic(id) = ty {
                    registry.add(wit_parser::Type::Id(id))?;
                }
            }
            let indirect_params = (params
                .iter()
                .map(|(_, ty)| ty.flat(resolve).len())
                .sum::<usize>()
                > Resolve::MAX_FLAT_PARAMS)
                .then(|| super::parameters::Layout::new(resolve, binding.function))
                .transpose()?;
            exports.push(super::Export {
                name: binding.path.clone(),
                wit: binding.function.clone(),
                global: binding.global.clone(),
                params,
                result,
                asynchronous: false,
                indirect_params,
            });
        }
        Ok(Self {
            registry,
            imports,
            globals,
            exports,
        })
    }
    pub fn schema_source(&self) -> Option<String> {
        (!self.registry.nodes.is_empty()).then(|| self.registry.source())
    }
    pub fn needs_post(&self, index: usize) -> bool {
        self.exports[index]
            .result
            .is_some_and(|ty| ty.needs_post(self.registry.resolve))
    }
    pub fn module(&self) -> Result<Vec<u8>, Diagnostic> {
        let initializers = if self.registry.nodes.is_empty() {
            vec![]
        } else {
            vec![SCHEMA_MODULE.to_owned()]
        };
        super::adapter(
            &self.exports,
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

fn ordinary(resolve: &Resolve, ty: wit_parser::Type) -> Result<super::Boundary, Diagnostic> {
    if matches!(ty, wit_parser::Type::Id(_)) {
        super::generic_boundary(resolve, ty, false)
    } else {
        super::boundary(resolve, ty, false)
    }
}
