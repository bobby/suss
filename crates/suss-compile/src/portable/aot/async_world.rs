//! Selected paths and instance publication for the serial async transport.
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
pub(crate) struct Selected<'a> {
    pub import: Function<'a>,
    pub export: Function<'a>,
}
pub(crate) struct Group<'a> {
    pub imports: Vec<Function<'a>>,
    pub export: Function<'a>,
}
pub(crate) fn selected_group(resolve: &Resolve, world: WorldId) -> Result<Group<'_>, Diagnostic> {
    let imports = functions(resolve, world, true);
    let mut exports = functions(resolve, world, false);
    if imports.is_empty() || exports.len() != 1 {
        return Err(error(
            "Serial async AOT requires explicit callable imports and one export",
        ));
    }
    Ok(Group {
        imports,
        export: exports.remove(0),
    })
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
fn functions(resolve: &Resolve, world: WorldId, importing: bool) -> Vec<Function<'_>> {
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
pub(crate) fn selected(resolve: &Resolve, world: WorldId) -> Result<Selected<'_>, Diagnostic> {
    let mut imports = functions(resolve, world, true);
    let mut exports = functions(resolve, world, false);
    if imports.len() != 1 || exports.len() != 1 {
        return Err(error(
            "Serial async AOT requires one explicit callable import and export",
        ));
    }
    Ok(Selected {
        import: imports.remove(0),
        export: exports.remove(0),
    })
}

/// Reuse actual provider type publication and aliases. No host source mapping
/// is synthesized: this is the already validated, predeclared Runtime cell.
pub(crate) fn encode_import(
    resolve: &Resolve,
    world: WorldId,
    selected: &Function<'_>,
    source: suss_reader::Symbol,
    component: &mut Component,
    types: &mut Types<'_>,
) -> Result<(u32, bool), Diagnostic> {
    let import = imports::Import {
        name: selected.path.clone(),
        source,
        wit: selected.wit.clone(),
        interface: selected.interface,
    };
    let (instances, functions, next_function) =
        imports::encode_interfaces(resolve, world, &[import], component, types)?;
    let aliased = functions[0].is_some();
    if aliased != selected.interface.is_some()
        || functions[0].is_some_and(|index| index != 0)
        || next_function != u32::from(aliased)
    {
        return Err(error(
            "Serial async import did not retain its selected function identity",
        ));
    }
    Ok((instances, aliased))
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
            for id in resolve.interfaces[*id].types.values() {
                result.insert(*id, types.named(*id)?);
            }
        }
    }
    Ok(result)
}

pub(crate) fn encode_exports(
    resolve: &Resolve,
    world: WorldId,
    function: u32,
    imported_instances: u32,
    types: &BTreeMap<TypeId, u32>,
    component: &mut Component,
) {
    let mut instances = ComponentInstanceSection::new();
    let mut exports = ComponentExportSection::new();
    for (key, item) in &resolve.worlds[world].exports {
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(wit) => {
                exports.export(
                    component_name(&name, None, wit.external_id.as_deref()),
                    ComponentExportKind::Func,
                    function,
                    None,
                );
            }
            WorldItem::Interface {
                id, external_id, ..
            } => {
                let interface = &resolve.interfaces[*id];
                let index = imported_instances + instances.len();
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
                        .chain(interface.functions.iter().map(|(name, wit)| {
                            (
                                component_name(name, None, wit.external_id.as_deref()),
                                ComponentExportKind::Func,
                                function,
                            )
                        }))
                        .collect::<Vec<_>>(),
                );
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
    component.section(&instances).section(&exports);
}
