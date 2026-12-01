//! Named resource-member scopes, following wit-component's nested retyping
//! pattern (wit-component 0.258.0, encoding.rs::encode_interface_export).
//! Original implementation; upstream is Apache-2.0 WITH LLVM-exception OR MIT.
use super::{Diagnostic, Export, component_name};
use crate::portable::command::shape::Types;
use std::collections::BTreeMap;
use wasm_encoder::*;
use wit_parser::{Resolve, TypeDefKind, TypeId};

pub(super) fn named_types(
    resolve: &Resolve,
    declarations: &[(String, TypeId)],
    functions: &[(String, u32)],
    exports: &[Export],
) -> Vec<TypeId> {
    let mut live = wit_parser::LiveTypes::default();
    for (_, id) in declarations {
        live.add_type_id(resolve, *id);
    }
    for (_, index) in functions {
        live.add_func(resolve, &exports[*index as usize].wit);
    }
    live.iter()
        .filter(|id| resolve.types[*id].name.is_some())
        .collect()
}

/// A bag of exports cannot name resource members. A nested component imports
/// their actual types/functions, exports named types, then ascribes signatures
/// using those names. Resource imports substitute the original host identity.
pub(super) fn component(
    resolve: &Resolve,
    declarations: &[(String, TypeId)],
    functions: &[(String, u32)],
    exports: &[Export],
    parent_types: &BTreeMap<TypeId, u32>,
    function_base: u32,
) -> Result<(Component, Vec<(String, ComponentExportKind, u32)>), Diagnostic> {
    let functions = functions.iter().map(|(name, index)| (
        name.as_str(), &exports[*index as usize].wit, function_base + index,
    )).collect::<Vec<_>>();
    resolved_component(resolve, declarations, &functions, parent_types)
}

/// Share resource-member naming and type substitution across synchronous and
/// pending asynchronous routes. The parent supplies already-lifted functions.
pub(super) fn resolved_component(
    resolve: &Resolve,
    declarations: &[(String, TypeId)],
    functions: &[(&str, &wit_parser::Function, u32)],
    parent_types: &BTreeMap<TypeId, u32>,
) -> Result<(Component, Vec<(String, ComponentExportKind, u32)>), Diagnostic> {
    let mut component = Component::new();
    let mut types = Types::new(resolve);
    let mut arguments = Vec::new();
    let mut live = wit_parser::LiveTypes::default();
    for (_, id) in declarations { live.add_type_id(resolve, *id); }
    for (_, function, _) in functions { live.add_func(resolve, function); }
    for (ordinal, id) in live.iter().filter(|id| resolve.types[*id].name.is_some()).enumerate()
    {
        let name = format!("type-{ordinal}");
        if matches!(resolve.types[id].kind, TypeDefKind::Resource) {
            types.import_resource(&mut component, &name, id);
        } else {
            types.import_value(&mut component, &name, id)?;
        }
        arguments.push((name, ComponentExportKind::Type, parent_types[&id]));
    }
    for (ordinal, (_, function, parent_index)) in functions.iter().enumerate() {
        let ty = types.resolved_function(function)?;
        types.flush(&mut component);
        let name = format!("function-{ordinal}");
        let mut imports = ComponentImportSection::new();
        imports.import(&name, ComponentTypeRef::Func(ty));
        component.section(&imports);
        arguments.push((name, ComponentExportKind::Func, *parent_index));
    }
    types.begin_interface_exports(&declarations.iter().map(|(_, id)| *id).collect::<Vec<_>>());
    for (name, id) in declarations {
        types.export_value(&mut component, name, *id)?;
    }
    for (ordinal, (name, function, _)) in functions.iter().enumerate() {
        let ty = types.resolved_function(function)?;
        types.flush(&mut component);
        let mut public = ComponentExportSection::new();
        public.export(
            component_name(name, None, function.external_id.as_deref()),
            ComponentExportKind::Func,
            ordinal as u32,
            Some(ComponentTypeRef::Func(ty)),
        );
        component.section(&public);
    }
    Ok((component, arguments))
}
