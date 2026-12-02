//! Bind synchronous selected functions inside the pending-import assembly.
//! Value projection, transfer and retirement reuse the synchronous AOT invokers.
use super::{Diagnostic, composite, error, error_contexts, imports, resources};
use crate::portable::resolve::{Environment, Global, Phase};
use suss_reader::Symbol;
use wit_parser::{FunctionKind, Resolve, WorldId};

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
    resources: Option<resources::Plan>,
    resource_bindings: Vec<Global>,
    context_bindings: Vec<Global>,
}

/// The same resource/member selection and recursive codecs used by synchronous
/// AOT, checked before effectful Macro preparation in the mixed frontend.
pub(crate) fn check(
    resolve: &Resolve,
    world: WorldId,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    let resources = resources::Plan::selected(resolve, world)?;
    if function.kind != FunctionKind::Freestanding
        && !resources
            .as_ref()
            .is_some_and(|plan| plan.synchronous_member(resolve, function))
    {
        return Err(error(
            "Synchronous mapping requires a synchronous freestanding function or selected resource member",
        ));
    }
    let mut registry = composite::Registry::new(resolve);
    if resources.is_some() {
        registry = registry.permit_resources();
    }
    for ty in function.params.iter().map(|p| p.ty).chain(function.result) {
        registry.add(ty)?;
    }
    if resolve
        .wasm_signature(wit_parser::abi::AbiVariant::GuestImport, function)
        .indirect_params
    {
        super::parameters::Layout::new(resolve, function)?;
    }
    Ok(())
}
impl<'a> Plan<'a> {
    pub fn new(
        resolve: &'a Resolve,
        world: Option<WorldId>,
        bindings: &[Binding<'_>],
        exported: &[Binding<'_>],
        environment: &Environment,
    ) -> Result<Self, Diagnostic> {
        let resources = world
            .map(|world| resources::Plan::selected(resolve, world))
            .transpose()?
            .flatten();
        let resource_bindings = resources
            .as_ref()
            .map(|plan| {
                plan.operations()
                    .into_iter()
                    .map(|name| {
                        environment
                            .resolve(
                                Phase::Runtime,
                                &Symbol::namespaced("suss.resource", name),
                                0..0,
                            )
                            .map(|binding| binding.global().clone())
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()
            })
            .transpose()?
            .unwrap_or_default();
        let context_bindings =
            if world.is_some_and(|world| error_contexts::selected(resolve, world)) {
                error_contexts::OPERATIONS
                    .iter()
                    .map(|name| {
                        environment
                            .resolve(
                                Phase::Runtime,
                                &Symbol::namespaced("suss.error-context", *name),
                                0..0,
                            )
                            .map(|v| v.global().clone())
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?
            } else {
                vec![]
            };
        let mut registry = composite::Registry::new(resolve);
        if resources.is_some() {
            registry = registry.permit_resources();
        }
        if !context_bindings.is_empty() {
            registry.add(wit_parser::Type::ErrorContext)?;
        }
        let mut imports = Vec::new();
        let mut globals = Vec::new();
        for binding in bindings {
            if binding.function.kind != FunctionKind::Freestanding
                && !resources
                    .as_ref()
                    .is_some_and(|plan| plan.synchronous_member(resolve, binding.function))
            {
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
            if binding.function.kind != FunctionKind::Freestanding
                && !resources.as_ref().is_some_and(|plan| plan.synchronous_member(resolve, binding.function)) {
                return Err(error(
                    "Synchronous mixed export requires a freestanding function or selected resource member",
                ));
            }
            let params = binding
                .function
                .params
                .iter()
                .map(|param| {
                    Ok((
                        param.name.clone(),
                        ordinary(resolve, param.ty, resources.is_some())?,
                    ))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let result = binding
                .function
                .result
                .map(|ty| ordinary(resolve, ty, resources.is_some()))
                .transpose()?;
            // The shared adapter's generic schema includes both imported and
            // exported ordinary values, captured before user initialization.
            for ty in params.iter().map(|(_, ty)| *ty).chain(result) {
                if let super::Boundary::Generic(id) = ty {
                    registry.add(id)?;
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
            resources,
            resource_bindings,
            context_bindings,
        })
    }
    pub fn resource_plan(&self) -> Option<resources::Plan> {
        self.resources.clone()
    }
    pub fn resource_bindings(&self) -> impl Iterator<Item = &Global> {
        self.resource_bindings.iter().chain(&self.context_bindings)
    }
    pub fn uses_error_contexts(&self) -> bool {
        self.registry.has_error_contexts()
    }
    pub fn resource_drops(&self) -> Vec<(String, wit_parser::TypeId)> {
        self.resources
            .as_ref()
            .map(|plan| {
                plan.resources
                    .iter()
                    .enumerate()
                    .map(|(i, resource)| (resources::drop_name(i), resource.id))
                    .chain(plan.futures.types.iter().enumerate().map(|(i, id)| (resources::drop_name(plan.resources.len() + i), *id)))
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Resolved local ordinals/type identities and the existing new/rep names.
    /// This is assembly metadata derived from the common resource plan.
    pub fn local_definitions(&self) -> Vec<(u32, wit_parser::TypeId, String, String)> {
        self.resources
            .as_ref()
            .map(|plan| {
                plan.local_ordinals()
                    .into_iter()
                    .map(|ordinal| {
                        (
                ordinal,
                plan.resources[ordinal as usize].id,
                resources::new_name(ordinal),
                resources::rep_name(ordinal),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn local_backing_module(&self) -> Option<Vec<u8>> {
        let plan = self.resources.as_ref()?;
        let ordinals = plan.local_ordinals();
        (!ordinals.is_empty()).then(|| resources::backing_module(&ordinals))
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
            self.resources.as_ref(),
            &self.resource_bindings,
            &self.context_bindings,
            super::AdapterInitialization::Bindings,
        )
    }
}

fn ordinary(
    resolve: &Resolve,
    ty: wit_parser::Type,
    resources: bool,
) -> Result<super::Boundary, Diagnostic> {
    // Use the installed carrier and the existing scoped synchronous adapter.
    // Pending exports retain their separate asynchronous lifetime validation.
    if matches!(ty, wit_parser::Type::Id(_)) {
        super::generic_boundary(resolve, ty, resources)
    } else {
        super::boundary(resolve, ty, resources)
    }
}
