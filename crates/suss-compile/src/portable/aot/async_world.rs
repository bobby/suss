//! Selected paths and instance publication for ordinary async transport.
//! Data layouts and instance type identities use the synchronous AOT encoders.
use super::{Diagnostic, component_name, error, imports};
use crate::portable::command::shape::Types;
use std::collections::BTreeMap;
use wasm_encoder::*;
use wit_parser::{InterfaceId, Resolve, TypeId, WorldId, WorldItem};

pub(crate) struct Function<'a> {
    pub path: String,
    pub wit: &'a wit_parser::Function,
    interface: Option<InterfaceId>,
}
impl Function<'_> {
    pub(super) fn is_root(&self) -> bool {
        self.interface.is_none()
    }
}
pub(crate) struct Group<'a> {
    pub imports: Vec<Function<'a>>,
    pub exports: Vec<Function<'a>>,
}
pub(crate) fn selected_group(resolve: &Resolve, world: WorldId) -> Result<Group<'_>, Diagnostic> {
    let imports = functions(resolve, world, true);
    let exports = functions(resolve, world, false);
    if exports.is_empty() {
        return Err(error(
            "Async AOT requires explicit callable exports",
        ));
    }
    Ok(Group { imports, exports })
}
pub(crate) fn encode_imports(
    resolve: &Resolve,
    world: WorldId,
    selected: &[Function<'_>],
    sources: &[suss_reader::Symbol],
    component: &mut Component,
    types: &mut Types<'_>,
) -> Result<(u32, Vec<Option<u32>>, u32), Diagnostic> {
    if selected.len() != sources.len() {
        return Err(error(
            "Async import mappings must cover the selected callable paths",
        ));
    }
    let imports = selected
        .iter()
        .zip(sources)
        .map(|(selected, source)| imports::Import {
            name: selected.path.clone(),
            source: source.clone(),
            wit: selected.wit.clone(),
            interface: selected.interface,
        })
        .collect::<Vec<_>>();
    imports::encode_interfaces(resolve, world, &imports, component, types)
}
pub(crate) fn functions(resolve: &Resolve, world: WorldId, importing: bool) -> Vec<Function<'_>> {
    let selected = &resolve.worlds[world];
    let mut functions = Vec::new();
    for (key, item) in if importing {
        &selected.imports
    } else {
        &selected.exports
    } {
        let path = resolve.name_world_key(key);
        match item {
            WorldItem::Function(wit) => functions.push(Function {
                path,
                wit,
                interface: None,
            }),
            WorldItem::Interface { id, .. } => {
                for (name, wit) in &resolve.interfaces[*id].functions {
                    functions.push(Function {
                        path: format!("{path}#{name}"),
                        wit,
                        interface: Some(*id),
                    });
                }
            }
            WorldItem::Type { .. } => (),
        }
    }
    functions
}
/// Publish every declared export type, including schema-only interfaces. The
/// callable signatures and instance bags then refer to those same identities.
pub(crate) fn export_types(
    resolve: &Resolve,
    world: WorldId,
    types: &mut Types<'_>,
) -> Result<BTreeMap<TypeId, u32>, Diagnostic> {
    let mut result = BTreeMap::new();
    for item in resolve.worlds[world].exports.values() {
        if let WorldItem::Interface { id, .. } = item {
            let interface = &resolve.interfaces[*id];
            let mut live = wit_parser::LiveTypes::default();
            for id in interface.types.values() { live.add_type_id(resolve, *id); }
            for function in interface.functions.values() { live.add_func(resolve, function); }
            for id in live.iter().filter(|id| resolve.types[*id].name.is_some()) {
                result.insert(id, types.named(id)?);
            }
        }
    }
    Ok(result)
}

pub(crate) fn encode_exports(
    resolve: &Resolve,
    world: WorldId,
    functions: &BTreeMap<String, u32>,
    imported_instances: u32,
    types: &BTreeMap<TypeId, u32>,
    component: &mut Component,
) -> Result<(), Diagnostic> {
    let mut nested = Vec::new();
    let mut instances = ComponentInstanceSection::new();
    let mut exports = ComponentExportSection::new();
    for (key, item) in &resolve.worlds[world].exports {
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(wit) => {
                exports.export(
                    component_name(&name, None, wit.external_id.as_deref()),
                    ComponentExportKind::Func,
                    functions[&name],
                    None,
                );
            }
            WorldItem::Interface {
                id, external_id, ..
            } => {
                let interface = &resolve.interfaces[*id];
                let index = imported_instances + instances.len();
                // Every resource member needs its named interface scope, even
                // when the only asynchronous member is a freestanding function.
                if interface.functions.values().any(|f| matches!(f.kind,
                    wit_parser::FunctionKind::Constructor(_) | wit_parser::FunctionKind::Method(_)
                    | wit_parser::FunctionKind::Static(_) | wit_parser::FunctionKind::AsyncStatic(_)
                    | wit_parser::FunctionKind::AsyncMethod(_))) {
                    let declarations = interface.types.iter().map(|(name, id)| (name.clone(), *id)).collect::<Vec<_>>();
                    let members = interface.functions.iter().map(|(member, wit)| (
                        member.as_str(), wit, functions[&format!("{name}#{member}")],
                    )).collect::<Vec<_>>();
                    let (wrapper, arguments) = super::interface_exports::resolved_component(
                        resolve, &declarations, &members, types,
                    )?;
                    instances.instantiate(nested.len() as u32, arguments);
                    nested.push(wrapper);
                } else {
                instances.export_items(
                    interface
                        .types
                        .iter()
                        .map(|(name, id)| {
                            (
                                component_name(name, None, None),
                                ComponentExportKind::Type,
                                types[id],
                            )
                        })
                        .chain(interface.functions.iter().map(|(name_member, wit)| {
                            (
                                component_name(name_member, None, wit.external_id.as_deref()),
                                ComponentExportKind::Func,
                                functions[&format!("{name}#{name_member}")],
                            )
                        }))
                        .collect::<Vec<_>>(),
                );
                }
                let implements = resolve.implements_value(key, item);
                exports.export(
                    component_name(&name, implements.as_deref(), external_id.as_deref()),
                    ComponentExportKind::Instance,
                    index,
                    None,
                );
            }
            WorldItem::Type { .. } => (),
        }
    }
    for wrapper in &nested { component.section(&NestedComponentSection(wrapper)); }
    component.section(&instances).section(&exports);
    Ok(())
}
