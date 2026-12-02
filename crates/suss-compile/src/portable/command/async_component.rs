//! Generated ordinary-data canonical async component assembly.
//!
//! Prepared Runtime fragments and mapped imports share one environment and
//! initialize once. Each async export uses the same driver generator, with
//! rooted rows for overlapping canonical invocations and shared import journals.
//! Synchronous exports reuse the ordinary AOT adapter. Callbacks pump bounded
//! source turns; failed terminal outcomes trap after outstanding imports drain.
//! Unexpected native/canonical errors require retiring the complete Store;
//! uncertain calls and frees must never be replayed or caught as source errors.
use super::{async_bridge, diagnostic};
#[path = "async_import_group.rs"]
mod async_import_group;
#[path = "async_initialization.rs"]
mod async_initialization;
#[path = "async_invocations.rs"]
mod async_invocations;
#[path = "async_wake.rs"]
mod async_wake;
use crate::portable::aot::{async_data, async_world, error_contexts, sync_imports};
use crate::{
    portable::{
        Diagnostic, PreparedFragment, artifact_identity, core_bindings,
        resolve::{Global, Phase},
    },
    runtime_abi,
};
use wasm_encoder::*;
use wit_parser::{FunctionKind, Resolve, Type, TypeDefKind};

/// A resolved async import and its predeclared Runtime binding cell.
/// Declare this cell in the source environment before preparing the fragment.
pub struct ImportMapping<'a> {
    pub function: &'a wit_parser::Function,
    pub global: &'a Global,
}
/// A resolved async export and the compiled source function cell.
/// Async source functions return a task future; sync functions return the declared value.
pub struct ExportMapping<'a> {
    pub function: &'a wit_parser::Function,
    pub global: &'a Global,
}

/// Generate ordinary-data transport with bounded invocation/operation storage. Unsupported shapes are diagnostics,
/// not a fallback to synchronous invocation. Ordered bootstrap, dependency and
/// source fragments share cells and initialize once, after bridge installation.
pub fn component(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    import: ImportMapping<'_>,
    export: ExportMapping<'_>,
) -> Result<Vec<u8>, Diagnostic> {
    component_impl(fragments, resolve, None, &[import], &[export])
}

pub(crate) fn component_in_world(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: wit_parser::WorldId,
    imports: &[ImportMapping<'_>],
    exports: &[ExportMapping<'_>],
) -> Result<Vec<u8>, Diagnostic> {
    component_impl(fragments, resolve, Some(world), imports, exports)
}
fn component_impl(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: Option<wit_parser::WorldId>,
    imports: &[ImportMapping<'_>],
    exports: &[ExportMapping<'_>],
) -> Result<Vec<u8>, Diagnostic> {
    if fragments.is_empty() || (imports.is_empty() && world.is_none()) {
        return Err(diagnostic(
            "Serial async assembly requires prepared fragments and imports",
        ));
    }
    let selected = world
        .map(|world| async_world::selected_group(resolve, world))
        .transpose()?;
    if let Some(selected) = &selected {
        if selected.imports.len() != imports.len()
            || selected
                .imports
                .iter()
                .zip(imports)
                .any(|(selected, mapped)| !std::ptr::eq(selected.wit, mapped.function))
            || selected.exports.len() != exports.len()
            || selected
                .exports
                .iter()
                .zip(exports)
                .any(|(selected, mapped)| !std::ptr::eq(selected.wit, mapped.function))
        {
            return Err(diagnostic(
                "Async mappings must retain their selected resolved function identities",
            ));
        }
    }
    let async_indices = imports
        .iter()
        .enumerate()
        .filter(|(_, import)| super::super::aot::async_data::import_kind(&import.function.kind))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let sync_indices = imports
        .iter()
        .enumerate()
        .filter(|(_, import)| !import.function.kind.is_async())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if async_indices.len() + sync_indices.len() != imports.len() {
        return Err(diagnostic(
            "Serial async assembly requires async imports and ordinary freestanding functions",
        ));
    }
    let async_exports = exports
        .iter()
        .enumerate()
        .filter(|(_, export)| {
            matches!(
                export.function.kind,
                FunctionKind::AsyncFreestanding
                    | FunctionKind::AsyncStatic(_)
                    | FunctionKind::AsyncMethod(_)
            )
        })
        .collect::<Vec<_>>();
    let sync_exports = exports
        .iter()
        .enumerate()
        .filter(|(_, export)| !export.function.kind.is_async())
        .collect::<Vec<_>>();
    if exports.is_empty() || async_exports.len() + sync_exports.len() != exports.len() {
        return Err(diagnostic(
            "Pending import worlds require ordinary callable exports",
        ));
    }
    let m = async_exports.len() as u32;
    // With no async export, import codecs retain an ordinary-value layout
    // reference. Its unused return intrinsic is private to the assembly.
    let reference_export = async_exports
        .first()
        .map_or(exports[0].function, |(_, export)| export.function);
    let returns = m.max(1);
    let resource_symbols = world
        .map(|world| crate::portable::aot::resource_api_symbols(resolve, world))
        .transpose()?
        .unwrap_or_default();
    let synchronous =
        !sync_indices.is_empty() || !sync_exports.is_empty() || !resource_symbols.is_empty();
    // Type-only resource providers still need canonical drops and the one
    // shared source carrier/API, even without a selected synchronous function.
    let synchronous_imports = !sync_indices.is_empty() || !resource_symbols.is_empty();
    let sync_export_bindings = sync_exports
        .iter()
        .map(|(index, export)| {
            let path = selected
                .as_ref()
                .map(|s| s.exports[*index].path.clone())
                .unwrap_or_else(|| export.function.name.clone());
            sync_imports::Binding {
                path,
                function: export.function,
                global: export.global,
            }
        })
        .collect::<Vec<_>>();
    let sync_bindings = sync_indices
        .iter()
        .map(|index| {
            let selected = selected
                .as_ref()
                .ok_or_else(|| diagnostic("Mixed imports require a selected WIT world"))?;
            Ok(sync_imports::Binding {
                path: selected.imports[*index].path.clone(),
                function: imports[*index].function,
                global: imports[*index].global,
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let environment = &fragments.last().expect("nonempty fragments").environment;
    let sync = synchronous
        .then(|| {
            sync_imports::Plan::new(
                resolve,
                world,
                &sync_bindings,
                &sync_export_bindings,
                environment,
            )
        })
        .transpose()?;
    let async_imports = async_indices
        .iter()
        .map(|index| &imports[*index])
        .collect::<Vec<_>>();
    let total_imports = u32::try_from(imports.len()).map_err(|_| diagnostic("Too many imports"))?;
    let n = u32::try_from(async_imports.len()).map_err(|_| diagnostic("Too many async imports"))?;
    n.checked_mul(64)
        .filter(|capacity| *capacity <= i32::MAX as u32)
        .ok_or_else(|| diagnostic("Async import journal capacity exceeds memory32"))?;
    let grouped = n != 1 || synchronous;
    // Imports retain one journal/codec each. Additional export codecs never
    // duplicate import journals or source binding installation.
    let resource_plan = sync.as_ref().and_then(|plan| plan.resource_plan());
    // Ordinary zero-import async exports historically accepted direct values.
    // Normalize them at the shared driver boundary; preserve strict future
    // roots for the existing owned and async-import profiles.
    let allow_plain_result = n == 0
        && async_exports.iter().all(|(_, export)| {
            resource_plan.as_ref().is_none_or(|plan| {
                !plan.owned_parameters(resolve, export.function)
                    && !plan.owned_result(resolve, export.function)
            })
        });

    let data = if n == 0 {
        async_exports
            .iter()
            .map(|(_, export)| {
                async_data::Plan::export_only(resolve, export.function, resource_plan.clone())
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        async_imports
            .iter()
            .map(|import| {
                async_data::Plan::with_resources(
                    resolve,
                    import.function,
                    reference_export,
                    resource_plan.clone(),
                )
            })
            .chain(async_exports.iter().skip(1).map(|(_, export)| {
                async_data::Plan::with_resources(
                    resolve,
                    async_imports[0].function,
                    export.function,
                    resource_plan.clone(),
                )
            }))
            .collect::<Result<Vec<_>, _>>()?
    };
    let c = data.len() as u32;
    let export_codecs = if n == 0 {
        (0..c).collect::<Vec<_>>()
    } else if m == 0 {
        vec![]
    } else {
        std::iter::once(0).chain(n..c).collect::<Vec<_>>()
    };
    // With no import journals, every export codec needs explicit initialization.
    let extra_codec_start = u32::from(n != 0);
    let mut mapped = std::collections::BTreeSet::new();
    for global in imports
        .iter()
        .map(|import| import.global)
        .chain(sync.iter().flat_map(|plan| plan.resource_bindings()))
    {
        if global.phase() != Phase::Runtime || !mapped.insert(global) {
            return Err(diagnostic("Async mappings require distinct Runtime cells"));
        }
        let symbol = suss_reader::Symbol::namespaced(global.namespace(), global.name());
        let binding = environment.resolve(Phase::Runtime, &symbol, 0..0)?;
        if binding.global() != global {
            return Err(diagnostic(
                "Async mapping does not resolve to its source cell",
            ));
        }
    }
    for export in exports {
        if export.global.phase() != Phase::Runtime || mapped.contains(export.global) {
            return Err(diagnostic(
                "Async export must use a Runtime cell distinct from imports",
            ));
        }
        let symbol =
            suss_reader::Symbol::namespaced(export.global.namespace(), export.global.name());
        if environment.resolve(Phase::Runtime, &symbol, 0..0)?.global() != export.global {
            return Err(diagnostic(
                "Async export does not resolve to its source cell",
            ));
        }
    }
    for global in imports
        .iter()
        .map(|import| import.global)
        .chain(sync.iter().flat_map(|plan| plan.resource_bindings()))
    {
        if fragments
            .iter()
            .any(|fragment| fragment.environment.definition_info(global).is_some())
        {
            return Err(diagnostic(
                "Async import cell must not have a source definition",
            ));
        }
    }
    for export in exports {
        let definition = environment
            .definition_info(export.global)
            .ok_or_else(|| diagnostic("Async export requires a source definition"))?;
        if !definition.analysis_completed || definition.initializer.is_none() {
            return Err(diagnostic(
                "Async export requires a completed source initializer",
            ));
        }
    }
    let mut cells = Vec::new();
    for fragment in fragments {
        artifact_identity::verify(
            &fragment.wasm,
            artifact_identity::Expected {
                phase: Some(Phase::Runtime),
                ..Default::default()
            },
        )
        .map_err(diagnostic)?;
        cells.extend(fragment.cells.iter().cloned());
    }
    cells.extend(imports.iter().map(|import| import.global.clone()));
    cells.extend(
        sync.iter()
            .flat_map(|plan| plan.resource_bindings())
            .cloned(),
    );
    cells.extend(exports.iter().map(|export| export.global.clone()));
    let mut schemas = data
        .iter()
        .map(|plan| {
            crate::portable::prepare_privileged_fragment(
                &plan.schema_source(),
                &fragments[0].environment,
                Phase::Runtime,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(source) = sync.as_ref().and_then(|plan| plan.schema_source()) {
        schemas.push(crate::portable::prepare_privileged_fragment(
            &source,
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    let schema_count = schemas.len() as u32;
    for schema in &schemas {
        cells.extend(schema.cells.iter().cloned());
    }
    cells.sort();
    cells.dedup();
    let bindings = core_bindings::compile_with_cells(Phase::Runtime, &cells)?;
    let bridges = async_imports
        .iter()
        .zip(&data)
        .map(|(import, codec)| {
            async_bridge::data_module_with_observer(
                resolve,
                import.function,
                import.global,
                if grouped {
                    "ownership-stats"
                } else {
                    "suss.async.ownership-stats"
                },
                codec,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let initialization = crate::portable::initialization::Plan::new(fragments, 0)?;
    let load_count = u32::from(initialization.module.is_some());
    let drivers = async_exports
        .iter()
        .enumerate()
        .map(|(index, (_, export))| {
            driver_with_data_initialization(
                export.global,
                if index == 0 {
                    &initialization.names
                } else {
                    &[]
                },
                Some(&data[export_codecs[index] as usize]),
                grouped,
                index == 0,
                &if index == 0 {
                    (extra_codec_start..m)
                        .map(|i| format!("suss.export.codec.{i}"))
                        .collect::<Vec<_>>()
                } else {
                    vec![]
                },
                allow_plain_result,
            )
        })
        .collect::<Vec<_>>();
    let count =
        u32::try_from(fragments.len()).map_err(|_| diagnostic("Too many async fragments"))?;
    // Keep the single-import module ordering; journals and codecs are generated
    // by the same implementations for every resolved import signature.
    let local_definitions = sync.as_ref().map(|plan| plan.local_definitions()).unwrap_or_default();
    let local_count = local_definitions.len() as u32;
    let local_layout = u32::from(local_count != 0);
    // Runtime stays at zero. For local definitions, its backing store occupies
    // module/instance one before any resource type can name its destructor.
    // Module and instance prefixes coincide through the source fragments.
    let memory_base = 1 + local_layout;
    let bindings_base = 2 + local_layout;
    let fragment_base = 3 + local_layout;
    // Early destructor aliases precede realloc/release in core function space.
    let realloc_core = local_count;
    let canonical_core_base = local_count + 2;
    let context_module = fragment_base + count + load_count;
    let bridge_module = context_module + 1;
    let driver_module = bridge_module + n;
    let codec_module = driver_module + m;
    let schema_module = codec_module + c;
    let group_module = schema_module + schema_count;
    let sync_module = group_module + u32::from(grouped);
    let schema_instance = fragment_base + count + load_count;
    let canonical_instance = schema_instance + schema_count;
    // Resource-aware async codecs import the installed synchronous carrier.
    // Its initialization depends only on runtime/bindings/schema/canonical
    // imports, so instantiate it before codecs instead of making a second API.
    let sync_instance = canonical_instance + c + u32::from(synchronous_imports);
    let codec_instance = sync_instance + u32::from(synchronous);
    let context_instance = codec_instance + c;
    let bridge_instance = context_instance + 1;
    let group_instance = bridge_instance + n;
    let wake_instance = group_instance + u32::from(grouped);
    let driver_instance = wake_instance + 1;
    let initializer_module = sync_module + u32::from(synchronous);
    let wake_module = initializer_module + u32::from(m == 0);
    let runtime_module = runtime_abi::module();
    let backing_module = sync.as_ref().and_then(|plan| plan.local_backing_module());
    let mut component = wasm_encoder::Component::new();
    if let Some(backing) = &backing_module {
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &runtime_module,
        });
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: backing,
        });
        let mut early = InstanceSection::new();
        early.instantiate(0, [] as [(&str, ModuleArg); 0]);
        early.instantiate(1, [("suss.runtime", ModuleArg::Instance(0))]);
        component.section(&early);
        let mut aliases = ComponentAliasSection::new();
        for (ordinal, _, _, _) in &local_definitions {
            aliases.alias(Alias::CoreInstanceExport {
                instance: 1,
                kind: ExportKind::Func,
                name: &format!("destructor.{ordinal}"),
            });
        }
        component.section(&aliases);
    }
    let mut types = super::shape::Types::new(resolve);
    for (index, (_, resource, _, _)) in local_definitions.iter().enumerate() {
        types.define_resource(&mut component, *resource, index as u32);
    }
    let (imported_instances, mut functions, mut next_function) =
        if let (Some(world), Some(selected)) = (world, &selected) {
            async_world::encode_imports(
                resolve,
                world,
                &selected.imports,
                &imports
                    .iter()
                    .map(|import| {
                        suss_reader::Symbol::namespaced(
                            import.global.namespace(),
                            import.global.name(),
                        )
                    })
                    .collect::<Vec<_>>(),
                &mut component,
                &mut types,
            )?
        } else {
            (0, vec![None; imports.len()], 0)
        };
    // Interface types are published inside their instance bags below. Only
    // world-level functions may require additional root type publication, as
    // on the synchronous AOT route; flattening interface functions here leaks
    // their private named records into the public world export surface.
    let root_exports = world
        .map(|world| {
            resolve.worlds[world]
                .exports
                .values()
                .filter_map(|item| match item {
                    wit_parser::WorldItem::Function(function) => Some(function),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| exports.iter().map(|export| export.function).collect());
    crate::portable::aot::encode_root_types(
        resolve,
        world,
        &imports
            .iter()
            .map(|import| import.function)
            .collect::<Vec<_>>(),
        &root_exports,
        &mut component,
        &mut types,
    )?;
    let public_types = world
        .map(|world| async_world::export_types(resolve, world, &mut types))
        .transpose()?
        .unwrap_or_default();
    let import_types = imports
        .iter()
        .map(|import| types.resolved_function(import.function))
        .collect::<Result<Vec<_>, _>>()?;
    let export_types = exports
        .iter()
        .map(|export| types.resolved_function(export.function))
        .collect::<Result<Vec<_>, _>>()?;
    let returned_types = if m == 0 {
        vec![
            reference_export
                .result
                .map(|ty| types.value(ty))
                .transpose()?,
        ]
    } else {
        async_exports
            .iter()
            .map(|(_, export)| export.function.result.map(|ty| types.value(ty)).transpose())
            .collect::<Result<Vec<_>, _>>()?
    };
    let wake_type = types.len();
    types.section.defined_type().future(None);
    types.flush(&mut component);
    let mut section = ComponentImportSection::new();
    for (index, import) in imports.iter().enumerate() {
        if functions[index].is_none() {
            section.import(
                crate::portable::aot::component_name(
                    import.function.name.as_str(),
                    None,
                    import.function.external_id.as_deref(),
                ),
                ComponentTypeRef::Func(import_types[index]),
            );
            functions[index] = Some(next_function);
            next_function += 1;
        }
    }
    if !section.is_empty() {
        component.section(&section);
    }
    let links = crate::portable::aot::fragment_links(fragments.iter().chain(schemas.iter()))?;
    let mut modules = vec![runtime_module];
    modules.extend(backing_module);
    modules.push(super::memory::module());
    modules.push(bindings.wasm);
    modules.extend(fragments.iter().map(|fragment| fragment.wasm.clone()));
    modules.extend(initialization.module.iter().cloned());
    modules.push(async_bridge::context_module());
    modules.extend(bridges);
    modules.extend(drivers);
    modules.extend(data.iter().map(|plan| plan.module()));
    modules.extend(schemas.iter().map(|schema| schema.wasm.clone()));
    if grouped {
        modules.push(async_import_group::module(n, synchronous));
    }
    if let Some(sync) = &sync {
        modules.push(sync.module()?);
    }
    if m == 0 {
        debug_assert_eq!(modules.len() as u32, initializer_module);
        modules.push(async_initialization::module(&initialization.names, grouped));
    }
    debug_assert_eq!(modules.len() as u32, wake_module);
    modules.push(async_wake::module());
    for bytes in modules.iter().skip(2 * local_layout as usize) {
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: bytes,
        });
    }
    let mut instances = InstanceSection::new();
    if local_layout == 0 {
        instances.instantiate(0, [] as [(&str, ModuleArg); 0]);
    }
    instances.instantiate(memory_base, [] as [(&str, ModuleArg); 0]);
    instances.instantiate(bindings_base, [("suss.runtime", ModuleArg::Instance(0))]);
    for (index, links) in links.iter().take(count as usize).enumerate() {
        let mut args = vec![
            ("suss.runtime".to_owned(), ModuleArg::Instance(0)),
            (
                "suss.bindings.runtime".to_owned(),
                ModuleArg::Instance(bindings_base),
            ),
        ];
        args.extend(links.iter().map(|(module, definer)| {
            (
                module.clone(),
                ModuleArg::Instance(fragment_base + *definer as u32),
            )
        }));
        instances.instantiate(fragment_base + index as u32, args);
    }
    if load_count != 0 {
        instances.instantiate(
            fragment_base + count,
            initialization.arguments(0, bindings_base, fragment_base),
        );
    }
    for index in 0..schema_count {
        let mut args = vec![
            ("suss.runtime".to_owned(), ModuleArg::Instance(0)),
            (
                "suss.bindings.runtime".to_owned(),
                ModuleArg::Instance(bindings_base),
            ),
        ];
        args.extend(
            links[(count + index) as usize]
                .iter()
                .map(|(module, definer)| {
                    (
                        module.clone(),
                        ModuleArg::Instance(fragment_base + *definer as u32),
                    )
                }),
        );
        instances.instantiate(schema_module + index, args);
    }
    component.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::CoreInstanceExport {
        instance: memory_base,
        kind: ExportKind::Memory,
        name: "memory",
    });
    for name in ["cabi_realloc", "release"] {
        aliases.alias(Alias::CoreInstanceExport {
            instance: memory_base,
            kind: ExportKind::Func,
            name,
        });
    }
    component.section(&aliases);
    let mut canonical = CanonicalFunctionSection::new();
    // Keep all pending calls first; ordinary synchronous imports follow them.
    // Both use the same selected component identities and canonical memory.
    for index in async_indices.iter().chain(&sync_indices) {
        let mut options = vec![
            CanonicalOption::Memory(0),
            CanonicalOption::Realloc(realloc_core),
            CanonicalOption::UTF16,
        ];
        if super::super::aot::async_data::import_kind(&imports[*index].function.kind) {
            options.insert(0, CanonicalOption::Async);
        }
        canonical.lower(functions[*index].expect("published import"), options);
    }
    canonical
        .context_get(ValType::I32, 0)
        .waitable_join()
        .subtask_drop()
        .subtask_cancel(true)
        .waitable_set_new()
        .waitable_set_drop()
        .context_set(ValType::I32, 0);
    for returned_type in returned_types {
        canonical.task_return(
            returned_type,
            [CanonicalOption::Memory(0), CanonicalOption::UTF16],
        );
    }
    canonical.task_cancel();
    let resource_drops = sync
        .as_ref()
        .map(|plan| plan.resource_drops())
        .unwrap_or_default();
    let first_resource_drop = canonical_core_base + canonical.len();
    for (_, resource) in &resource_drops {
        if matches!(resolve.types[*resource].kind, wit_parser::TypeDefKind::Future(_)) {
            canonical.future_drop_readable(types.named(*resource)?);
        } else {
        canonical.resource_drop(
            types
                .existing(*resource)
                .ok_or_else(|| diagnostic("Resource provider type identity is missing"))?,
        );
        }
    }
    let first_local_intrinsic = canonical_core_base + canonical.len();
    for (_, resource, _, _) in &local_definitions {
        let ty = types.existing(*resource).ok_or_else(|| diagnostic("Local resource type identity is missing"))?;
        canonical.resource_new(ty).resource_rep(ty);
    }
    let context_intrinsics = if sync.as_ref().is_some_and(|plan| plan.uses_error_contexts()) {
        vec![
            error_contexts::NEW,
            error_contexts::DEBUG,
            error_contexts::DROP,
        ]
    } else {
        vec![]
    };
    let first_error_context = canonical_core_base + canonical.len();
    if !context_intrinsics.is_empty() {
        canonical.error_context_new([CanonicalOption::Memory(0), CanonicalOption::UTF16]);
        canonical.error_context_debug_message([
            CanonicalOption::Memory(0),
            CanonicalOption::Realloc(realloc_core),
            CanonicalOption::UTF16,
        ]);
        canonical.error_context_drop();
    }
    let first_wake_core = canonical_core_base + canonical.len();
    canonical
        .future_new(wake_type)
        .future_read(wake_type, [CanonicalOption::Async])
        .future_write(wake_type, [CanonicalOption::Async])
        .future_cancel_read(wake_type, false)
        .future_drop_readable(wake_type)
        .future_drop_writable(wake_type);
    // Drop callbacks can introduce an otherwise unnamed nested future schema.
    // Publish those structural declarations before the canonical type uses.
    types.flush(&mut component);
    component.section(&canonical);
    let mut instances = InstanceSection::new();
    // Every codec/bridge sees its own lowered call, while invocation builtins
    // and the canonical waitable set are shared across the complete group.
    for index in 0..c {
        let mut items = if n == 0 {
            vec![]
        } else {
            vec![(
                "call",
                ExportKind::Func,
                canonical_core_base + if index < n { index } else { 0 },
            )]
        };
        items.extend(
            [
                "context",
                "join",
                "subtask-drop",
                "cancel",
                "set-new",
                "set-drop",
                "context-set",
            ]
            .into_iter()
            .enumerate()
            .map(|(offset, name)| {
                (
                    name,
                    ExportKind::Func,
                    canonical_core_base + total_imports + offset as u32,
                )
            }),
        );
        items.push((
            "return",
            ExportKind::Func,
            canonical_core_base + total_imports
                + 7
                + if n == 0 {
                    index
                } else if index < n {
                    0
                } else {
                    1 + index - n
                },
        ));
        items.push((
            "task-cancel",
            ExportKind::Func,
            canonical_core_base + total_imports + 7 + returns,
        ));
        items.extend(
            [
                "wake-new",
                "wake-read",
                "wake-write",
                "wake-cancel-read",
                "wake-drop-readable",
                "wake-drop-writable",
            ]
            .into_iter()
            .enumerate()
            .map(|(offset, name)| (name, ExportKind::Func, first_wake_core + offset as u32)),
        );
        instances.export_items(items);
    }
    if synchronous_imports {
        instances.export_items(
            sync_bindings
                .iter()
                .enumerate()
                .map(|(index, binding)| {
                    (
                        binding.path.as_str(),
                        ExportKind::Func,
                        canonical_core_base + n + index as u32,
                    )
                })
                .chain(resource_drops.iter().enumerate().map(|(index, (name, _))| {
                    (
                        name.as_str(),
                        ExportKind::Func,
                        first_resource_drop + index as u32,
                    )
                }))
                .chain(local_definitions.iter().enumerate().flat_map(
                    |(index, (_, _, new, rep))| {
                        [
                            (
                                new.as_str(),
                                ExportKind::Func,
                                first_local_intrinsic + 2 * index as u32,
                            ),
                            (
                                rep.as_str(),
                                ExportKind::Func,
                                first_local_intrinsic + 2 * index as u32 + 1,
                            ),
                        ]
                    },
                ))
                .chain(context_intrinsics.iter().enumerate().map(|(index, name)| {
                    (*name, ExportKind::Func, first_error_context + index as u32)
                }))
                .collect::<Vec<_>>(),
        );
    }
    component.section(&instances);
    let mut instances = InstanceSection::new();
    if synchronous {
        let mut args = vec![
            ("suss.runtime", ModuleArg::Instance(0)),
            ("suss.memory", ModuleArg::Instance(memory_base)),
            ("suss.bindings.runtime", ModuleArg::Instance(bindings_base)),
        ];
        if synchronous_imports {
            args.push(("suss.host", ModuleArg::Instance(canonical_instance + c)));
        }
        if local_layout != 0 {
            args.push(("suss.resource.backing", ModuleArg::Instance(1)));
        }
        if schema_count > c {
            args.push((
                sync_imports::SCHEMA_MODULE,
                ModuleArg::Instance(schema_instance + c),
            ));
        }
        instances.instantiate(sync_module, args);
    }
    for index in 0..c {
        let mut args = vec![
            ("suss.runtime", ModuleArg::Instance(0)),
            ("suss.memory", ModuleArg::Instance(memory_base)),
            (
                "suss.async.schema",
                ModuleArg::Instance(schema_instance + index),
            ),
            (
                "suss.canonical",
                ModuleArg::Instance(canonical_instance + index),
            ),
        ];
        if data[index as usize].uses_error_contexts() {
            args.push((error_contexts::MODULE, ModuleArg::Instance(sync_instance)));
        }
        if data[index as usize].uses_resources() {
            args.push((
                async_data::RESOURCE_MODULE,
                ModuleArg::Instance(sync_instance),
            ));
        }
        instances.instantiate(codec_module + index, args);
    }
    instances.instantiate(
        context_module,
        [("suss.canonical", ModuleArg::Instance(canonical_instance))],
    );
    for index in 0..n {
        instances.instantiate(
            bridge_module + index,
            [
                ("suss.runtime", ModuleArg::Instance(0)),
                ("suss.bindings.runtime", ModuleArg::Instance(bindings_base)),
                ("suss.memory", ModuleArg::Instance(memory_base)),
                (
                    "suss.canonical",
                    ModuleArg::Instance(canonical_instance + index),
                ),
                ("suss.context", ModuleArg::Instance(context_instance)),
                ("suss.codecs", ModuleArg::Instance(codec_instance + index)),
            ],
        );
    }
    if grouped {
        let mut args = Vec::new();
        for index in 0..n {
            args.push((
                format!("suss.bridge.{index}"),
                ModuleArg::Instance(bridge_instance + index),
            ));
            args.push((
                format!("suss.codecs.{index}"),
                ModuleArg::Instance(codec_instance + index),
            ));
        }
        if synchronous {
            args.push(("suss.sync".to_owned(), ModuleArg::Instance(sync_instance)));
        }
        instances.instantiate(group_module, args);
    }
    instances.instantiate(
        wake_module,
        [
            ("suss.runtime", ModuleArg::Instance(0)),
            ("suss.canonical", ModuleArg::Instance(canonical_instance)),
        ],
    );
    for (ordinal, codec) in export_codecs.iter().enumerate() {
        let mut args = vec![
            ("suss.wake".to_owned(), ModuleArg::Instance(wake_instance)),
            (
                "suss.codecs".to_owned(),
                ModuleArg::Instance(codec_instance + *codec),
            ),
            ("suss.runtime".to_owned(), ModuleArg::Instance(0)),
            (
                "suss.bindings.runtime".to_owned(),
                ModuleArg::Instance(bindings_base),
            ),
            (
                "suss.bridge".to_owned(),
                ModuleArg::Instance(if grouped {
                    group_instance
                } else {
                    bridge_instance
                }),
            ),
            (
                "suss.canonical".to_owned(),
                ModuleArg::Instance(canonical_instance + *codec),
            ),
            (
                "suss.context".to_owned(),
                ModuleArg::Instance(context_instance),
            ),
        ];
        if ordinal == 0 {
            for index in 0..count {
                args.push((
                    format!("suss.fragment.{index}"),
                    ModuleArg::Instance(fragment_base + index),
                ));
            }
            if load_count != 0 {
                args.push((
                    crate::portable::initialization::MODULE.to_owned(),
                    ModuleArg::Instance(fragment_base + count),
                ));
            }
            for index in extra_codec_start..m {
                args.push((
                    format!("suss.export.codec.{index}"),
                    ModuleArg::Instance(codec_instance + export_codecs[index as usize]),
                ));
            }
        }
        instances.instantiate(driver_module + ordinal as u32, args);
    }
    if m == 0 {
        let mut args = vec![
            (
                "suss.bridge".to_owned(),
                ModuleArg::Instance(if grouped {
                    group_instance
                } else {
                    bridge_instance
                }),
            ),
            (
                "suss.codecs".to_owned(),
                ModuleArg::Instance(codec_instance),
            ),
        ];
        for index in 0..count {
            args.push((
                format!("suss.fragment.{index}"),
                ModuleArg::Instance(fragment_base + index),
            ));
        }
        if load_count != 0 {
            args.push((
                crate::portable::initialization::MODULE.to_owned(),
                ModuleArg::Instance(fragment_base + count),
            ));
        }
        instances.instantiate(initializer_module, args);
    }
    component.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    for ordinal in 0..m {
        for name in ["entry", "callback"] {
            aliases.alias(Alias::CoreInstanceExport {
                instance: driver_instance + ordinal,
                kind: ExportKind::Func,
                name,
            });
        }
    }
    // Canonical resource drops precede these driver aliases in the core
    // function space. Derive the base from the emitted canonical section.
    let first_export_core = first_wake_core + 6;
    let mut next_core = first_export_core + 2 * m;
    let mut sync_cores = Vec::new();
    for (index, binding) in sync_export_bindings.iter().enumerate() {
        aliases.alias(Alias::CoreInstanceExport {
            instance: sync_instance,
            kind: ExportKind::Func,
            name: &binding.path,
        });
        let function = next_core;
        next_core += 1;
        let post = if sync.as_ref().unwrap().needs_post(index) {
            aliases.alias(Alias::CoreInstanceExport {
                instance: sync_instance,
                kind: ExportKind::Func,
                name: &format!("post.{}", binding.path),
            });
            let post = next_core;
            next_core += 1;
            Some(post)
        } else {
            None
        };
        sync_cores.push((function, post));
    }
    component.section(&aliases);
    let mut canonical = CanonicalFunctionSection::new();
    let mut public_functions = std::collections::BTreeMap::new();
    let path = |index: usize| {
        selected
            .as_ref()
            .map(|s| s.exports[index].path.clone())
            .unwrap_or_else(|| exports[index].function.name.clone())
    };
    for (ordinal, (index, _)) in async_exports.iter().enumerate() {
        let entry = first_export_core + 2 * ordinal as u32;
        canonical.lift(
            entry,
            export_types[*index],
            [
                CanonicalOption::Async,
                CanonicalOption::Callback(entry + 1),
                CanonicalOption::Memory(0),
                CanonicalOption::Realloc(realloc_core),
                CanonicalOption::UTF16,
            ],
        );
        public_functions.insert(path(*index), next_function);
        next_function += 1;
    }
    for ((index, _), (function, post)) in sync_exports.iter().zip(sync_cores) {
        let mut options = vec![
            CanonicalOption::Memory(0),
            CanonicalOption::Realloc(realloc_core),
            CanonicalOption::UTF16,
        ];
        if let Some(post) = post {
            options.push(CanonicalOption::PostReturn(post));
        }
        canonical.lift(function, export_types[*index], options);
        public_functions.insert(path(*index), next_function);
        next_function += 1;
    }
    component.section(&canonical);
    if let Some(world) = world {
        async_world::encode_exports(
            resolve,
            world,
            &public_functions,
            imported_instances,
            &public_types,
            &mut component,
        )?;
    } else {
        let mut published = ComponentExportSection::new();
        for export in exports {
            published.export(
                crate::portable::aot::component_name(
                    &export.function.name,
                    None,
                    export.function.external_id.as_deref(),
                ),
                ComponentExportKind::Func,
                public_functions[&export.function.name],
                None,
            );
        }
        component.section(&published);
    }
    let bytes = component.finish();
    if let Err(error) = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
    {
        for (index, module) in modules.iter().enumerate() {
            if let Err(core_error) =
                wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                    .validate_all(module)
            {
                return Err(diagnostic(format!(
                    "Invalid generated async core module {index}: {core_error}"
                )));
            }
        }
        return Err(diagnostic(format!(
            "Invalid generated async component: {error}"
        )));
    }
    Ok(bytes)
}
fn driver(main: &Global, initializers: &[String]) -> Vec<u8> {
    driver_with_data(main, initializers, None, false)
}
fn driver_with_data(
    main: &Global,
    initializers: &[String],
    data: Option<&async_data::Plan<'_>>,
    grouped: bool,
) -> Vec<u8> {
    driver_with_data_initialization(main, initializers, data, grouped, true, &[], false)
}
fn driver_with_data_initialization(
    main: &Global,
    initializers: &[String],
    data: Option<&async_data::Plan<'_>>,
    grouped: bool,
    initialize: bool,
    extra_codecs: &[String],
    allow_plain_result: bool,
) -> Vec<u8> {
    use Instruction::*;
    let value = ValType::Ref(RefType::EQREF);
    let mut types = runtime_abi::prelude();
    let concurrent = data.is_some();
    let borrowed = data.is_some_and(|plan| plan.borrowed_export_parameters());
    if concurrent {
        async_invocations::types(&mut types, borrowed);
    }
    let mut next_type = runtime_abi::TYPE_COUNT + u32::from(concurrent);
    let mut imports = ImportSection::new();
    let mut index = 0;
    let mut add = |module: &str, name: &str, params: Vec<ValType>, results: Vec<ValType>| {
        let ty = next_type;
        next_type += 1;
        types.ty().function(params, results);
        imports.import(module, name, EntityType::Function(ty));
        let n = index;
        index += 1;
        n
    };
    let get = add("suss.runtime", "binding-get", vec![value], vec![value]);
    let invoke = add("suss.runtime", "invoke", vec![value, value], vec![value]);
    let plain_result = allow_plain_result.then(|| {
        (
            add("suss.runtime", "future-is", vec![value], vec![ValType::I32]),
            add("suss.runtime", "future-pending-new", vec![], vec![value]),
            add(
                "suss.runtime",
                "future-resolve",
                vec![value, value],
                vec![ValType::I32],
            ),
        )
    });
    let status = add(
        "suss.runtime",
        "future-status",
        vec![value],
        vec![ValType::I32],
    );
    let result = add("suss.runtime", "future-result", vec![value], vec![value]);
    let pump = add(
        "suss.runtime",
        "async-run-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let enter_scope = add(
        "suss.runtime",
        "async-enter-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_scope = add(
        "suss.runtime",
        "async-cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_owned_results = add(
        "suss.runtime",
        "async-owned-result-cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let scope_counts = add(
        "suss.runtime",
        "async-invocation-counts",
        vec![ValType::I32],
        vec![ValType::I32; 3],
    );
    let retiring_count = add(
        "suss.runtime",
        "async-invocation-retiring-count",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let recover_runtime = add("suss.runtime", "async-scheduler-recover", vec![], vec![]);
    let install = add("suss.bridge", "install", vec![], vec![]);
    let binding_begin = data.map(|_| add("suss.bridge", "begin-initialization", vec![], vec![]));
    let binding_finish = data.map(|_| add("suss.bridge", "finish-initialization", vec![], vec![]));
    let event = add(
        "suss.bridge",
        "complete-event",
        vec![ValType::I32; 3],
        vec![ValType::I32],
    );
    let pending = add(
        "suss.bridge",
        "pending-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let poll_invocation = add(
        "suss.bridge",
        "poll-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let resume_invocation = add(
        "suss.bridge",
        "resume-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_invocation = add(
        "suss.bridge",
        "cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let quarantine_bridge = add(
        "suss.bridge",
        "quarantine-invocation",
        vec![ValType::I32],
        vec![],
    );
    let wake = concurrent.then(|| {
        (
            add("suss.wake", "arm", vec![ValType::I32; 2], vec![]),
            add(
                "suss.wake",
                "complete-event",
                vec![ValType::I32; 4],
                vec![ValType::I32],
            ),
            add("suss.wake", "retire", vec![ValType::I32], vec![]),
        )
    });
    let initializers: Vec<_> = initializers
        .iter()
        .map(|name| add(name, "eval", vec![], vec![value]))
        .collect();
    let set_new = add("suss.canonical", "set-new", vec![], vec![ValType::I32]);
    let set_drop = add("suss.canonical", "set-drop", vec![ValType::I32], vec![]);
    let context_set = add("suss.canonical", "context-set", vec![ValType::I32], vec![]);
    let context_get =
        concurrent.then(|| add("suss.canonical", "context", vec![], vec![ValType::I32]));
    let next_key = concurrent.then(|| add("suss.context", "next-key", vec![], vec![ValType::I32]));
    let register_context = add("suss.context", "register", vec![ValType::I32; 2], vec![]);
    let retire_context = add("suss.context", "retire", vec![ValType::I32], vec![]);
    let ret = add(
        if data.is_some() {
            "suss.codecs"
        } else {
            "suss.canonical"
        },
        if data.is_some() {
            "return-result"
        } else {
            "return"
        },
        vec![if data.is_some() { value } else { ValType::I32 }],
        vec![],
    );
    let task_cancel = add("suss.canonical", "task-cancel", vec![], vec![]);
    let cancel_root = add(
        "suss.runtime",
        "async-task-cancel",
        vec![value],
        vec![ValType::I32],
    );
    let codec_init = data.map(|_| {
        add(
            if grouped {
                "suss.bridge"
            } else {
                "suss.codecs"
            },
            if grouped {
                "initialize-codecs"
            } else {
                "initialize"
            },
            vec![],
            vec![],
        )
    });
    let lift = data.map(|p| {
        add(
            "suss.codecs",
            "lift-parameters",
            p.export_core_params(),
            vec![value],
        )
    });
    let project_result =
        data.map(|_| add("suss.codecs", "project-result", vec![value], vec![value]));
    let borrow_scope = borrowed.then(|| {
        (
        add("suss.codecs", "begin-borrow-scope", vec![], vec![value]),
            add(
                "suss.codecs",
                "detach-borrow-scope",
                vec![value],
                vec![value],
            ),
        add("suss.codecs", "retire-borrow-scope", vec![value], vec![]),
        )
    });
    let extra_initializers = extra_codecs
        .iter()
        .map(|module| add(module, "initialize", vec![], vec![]))
        .collect::<Vec<_>>();
    drop(add);
    let language_tag_type = next_type;
    next_type += 1;
    types.ty().function([value], []);
    imports.import(
        "suss.runtime",
        "language-exception",
        EntityType::Tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: language_tag_type,
        }),
    );
    imports.import(
        main.import_module(),
        &main.import_name(),
        EntityType::Global(GlobalType {
            val_type: runtime_abi::binding_cell_type(),
            mutable: false,
            shared: false,
        }),
    );
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: value,
            mutable: true,
            shared: false,
        },
        // the root future slot starts as nil.
        &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(i32::MAX),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // Previous scope and interrupted entry scope latch.
    for _ in 0..2 {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
    }
    // Permanent quarantine latch: never resume uncertain canonical operations.
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // External canonical cancellation intent outlives the source outcome: a
    // finally may succeed or fail, but neither may turn event 6 into task.return.
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // Imported main=0, rooted task=1, set=2, monotonic invocation=3, active=4.
    // Previous scope=5, entry latch=6, quarantine=7, cancellation intent=8.
    if concurrent {
        async_invocations::globals(&mut globals);
    }
    if borrowed {
        // Scratch root 12 is saved in the private invocation row across yields.
        globals.global(
            GlobalType {
                val_type: value,
                mutable: true,
                shared: false,
            },
            &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
        );
    }
    let allocate_row = index + 7;
    let restore_row = index + 8;
    let save_row = index + 9;
    let retire_row = index + 10;
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    let init = index;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    let codec_initializers = codec_init
        .into_iter()
        .chain(extra_initializers)
        .collect::<Vec<_>>();
    let initialization = if initialize {
        async_initialization::body(
            install,
            binding_begin,
            binding_finish,
            &initializers,
            &codec_initializers,
        )
    } else {
        vec![End]
    };
    emit(&mut code, initialization);
    let step = index + 1;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], [ValType::I32]);
    functions.function(ty);
    // Arm before polling or pumping: either may publish the last runnable turn.
    // A later WAIT must already have a signal for that publication.
    let mut body = Vec::new();
    if let Some((arm, _, _)) = wake {
        body.extend([GlobalGet(3), GlobalGet(2), Call(arm)]);
    }
    body.extend([
        GlobalGet(1),
        Call(status),
        I32Eqz,
        I32Eqz,
        GlobalGet(3),
        Call(retiring_count),
        I32Eqz,
        GlobalGet(3),
        Call(scope_counts),
        Drop,
        Drop,
        I32Eqz,
        I32Eqz,
        I32And,
        I32And,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_scope),
        Drop,
        End,
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(3),
        Call(pump),
        Drop,
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(1),
        Call(status),
        I32Eqz,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(pump),
        LocalSet(1),
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        LocalGet(1),
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Retain the parent's terminal outcome while descendants unwind.
        // Each wave waits for all cancellation-latched owners to retire.
        // This protects awaited cleanup children, then cancels unawaited
        // descendants left behind by completed cleanup. Retry after a trap
        // relies on the runtime's idempotent owner cancellation requests.
        GlobalGet(3),
        Call(retiring_count),
        I32Eqz,
        GlobalGet(3),
        Call(scope_counts),
        Drop,
        Drop,
        I32Eqz,
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_scope),
        Drop,
        End,
        GlobalGet(3),
        Call(scope_counts),
        LocalSet(4),
        LocalSet(3),
        LocalSet(2),
        LocalGet(2),
        LocalGet(3),
        I32Or,
        LocalGet(4),
        I32Or,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(4),
        I32Or,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Source cleanup is now terminal. External cancellation must also
        // retire unclaimed owned results created outside source tasks: no
        // pending descendant means the ordinary task-cancellation waves did
        // not visit their invocation. Keep normal retained futures unchanged.
        GlobalGet(8),
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_owned_results),
        Drop,
        End,
        // Only now cancel leftover canonical imports and drain receipts.
        GlobalGet(3),
        Call(cancel_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(3),
        Call(pending),
        If(BlockType::Empty),
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Preserve intent locally while retiring the driver. A cancelled
        // root's payload is not a normal result, including failed cleanup.
        GlobalGet(8),
        LocalSet(5),
        LocalGet(5),
        I32Eqz,
        If(BlockType::Empty),
        GlobalGet(1),
        Call(status),
        I32Const(1),
        I32Ne,
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(1),
        Call(result),
    ]);
    body.extend([LocalSet(6)]);
    if let Some(project) = project_result {
        body.extend([LocalGet(6), Call(project), LocalSet(6), End]);
    } else {
        body.extend(runtime_abi::number_to_f64(6));
        body.extend([
            LocalSet(0),
            LocalGet(0),
            F64Const(0.0.into()),
            F64Ge,
            LocalGet(0),
            F64Const(4294967295.0.into()),
            F64Le,
            I32And,
            LocalGet(0),
            LocalGet(0),
            F64Trunc,
            F64Eq,
            I32And,
            I32Eqz,
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(0),
            I32TruncF64U,
            LocalSet(1),
            End,
        ]);
    }
    if let Some((_, _, retire)) = borrow_scope {
        // Source cleanup and all invocation import loans have drained above.
        // Expire incoming views and drop only borrowed canonical entries before
        // task.return or cancellation ACK can release the caller's owners.
        body.extend([
            GlobalGet(12),
            Call(retire),
            runtime_abi::sentinel_value(runtime_abi::NIL),
            GlobalSet(12),
        ]);
    }
    if let Some((_, _, retire)) = wake {
        body.extend([GlobalGet(3), Call(retire)]);
    }
    body.extend([
        // All fallible resource retirement precedes the canonical receipt.
        // A retirement trap retains invocation roots for quarantine, and
        // cannot acknowledge twice on a subsequent recovery attempt.
        GlobalGet(2),
        Call(set_drop),
        GlobalGet(3),
        Call(retire_context),
        runtime_abi::sentinel_value(runtime_abi::NIL),
        GlobalSet(1),
        I32Const(0),
        GlobalSet(4),
        I32Const(0),
        GlobalSet(8),
    ]);
    if concurrent {
        body.push(Call(retire_row));
    }
    body.extend([LocalGet(5), If(BlockType::Empty), Call(task_cancel), Else]);
    body.push(LocalGet(if data.is_some() { 6 } else { 1 }));
    body.extend([Call(ret), End, I32Const(0), End]);
    emit_with_locals(
        &mut code,
        [
            (1, ValType::F64),
            (5, ValType::I32),
            (1, ValType::Ref(RefType::EQREF)),
        ],
        body,
    );
    let entry = index + 2;
    let ty = next_type;
    next_type += 1;
    let entry_params = data
        .map(|p| p.export_core_params())
        .unwrap_or_else(|| vec![ValType::I32]);
    let caught = entry_params.len() as u32;
    types.ty().function(entry_params, [ValType::I32]);
    functions.function(ty);
    let mut entry_body = vec![
        GlobalGet(7),
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(4),
        If(BlockType::Empty),
        Unreachable,
        End,
    ];
    if concurrent {
        entry_body.push(Call(allocate_row));
    } else {
        entry_body.extend([GlobalGet(3), I32Const(1), I32Add, GlobalSet(3)]);
    }
    entry_body.extend([
        I32Const(1),
        GlobalSet(4),
        GlobalGet(3),
        Call(context_set),
        Call(set_new),
        GlobalSet(2),
        GlobalGet(3),
        GlobalGet(2),
        Call(register_context),
        GlobalGet(3),
        Call(enter_scope),
        GlobalSet(5),
        I32Const(1),
        GlobalSet(6),
        Block(BlockType::Empty),
        Block(BlockType::Result(value)),
        TryTable(
            BlockType::Empty,
            std::borrow::Cow::Owned(vec![wasm_encoder::Catch::One { tag: 0, label: 0 }]),
        ),
        GlobalGet(0),
        Call(get),
    ]);
    if let Some(lift) = lift {
        if let Some((begin, _, _)) = borrow_scope {
            entry_body.extend([Call(begin), GlobalSet(12)]);
        }
        for argument in 0..caught {
            entry_body.push(LocalGet(argument));
        }
        entry_body.push(Call(lift));
        if let Some((_, detach, _)) = borrow_scope {
            entry_body.extend([GlobalGet(12), Call(detach), GlobalSet(12)]);
        }
    } else {
        entry_body.extend([
            // The u32 argument as a long.
            LocalGet(0),
            I32Const(1 << 30),
            I32LtU,
            If(BlockType::Result(value)),
            LocalGet(0),
            RefI31,
            Else,
            LocalGet(0),
            I64ExtendI32U,
            StructNew(runtime_abi::LONG),
            End,
            ArrayNewFixed {
                array_type_index: runtime_abi::ARGS,
                array_size: 1,
            },
        ]);
    }
    entry_body.push(Call(invoke));
    if let Some((is_future, new_future, resolve_future)) = plain_result {
        entry_body.extend([
            LocalSet(caught),
            LocalGet(caught),
            Call(is_future),
            If(BlockType::Result(value)),
            LocalGet(caught),
            Else,
            Call(new_future),
            LocalTee(caught + 1),
            LocalGet(caught),
            Call(resolve_future),
            Drop,
            LocalGet(caught + 1),
            End,
        ]);
    }
    entry_body.extend([
        GlobalSet(1),
        GlobalGet(5),
        Call(enter_scope),
        Drop,
        I32Const(0),
        GlobalSet(6),
        Br(2),
        End,
        Unreachable,
        End,
        LocalSet(caught),
        GlobalGet(5),
        Call(enter_scope),
        Drop,
        I32Const(0),
        GlobalSet(6),
        LocalGet(caught),
        Throw(0),
        End,
        Call(step),
    ]);
    if concurrent {
        entry_body.push(Call(save_row));
    }
    entry_body.push(End);
    emit_with_locals(
        &mut code,
        [(1 + u32::from(allow_plain_result), value)],
        entry_body,
    );
    let callback = index + 3;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32; 3], [ValType::I32]);
    functions.function(ty);
    let mut callback_body = Vec::new();
    if concurrent {
        callback_body.push(Call(restore_row));
    }
    if let Some((_, complete, _)) = wake {
        callback_body.extend([
            Block(BlockType::Empty),
            GlobalGet(3),
            LocalGet(0),
            LocalGet(1),
            LocalGet(2),
            Call(complete),
            BrIf(0),
        ]);
    }
    callback_body.extend([
        GlobalGet(7),
        If(BlockType::Empty),
        Unreachable,
        End,
        LocalGet(0),
        I32Const(1),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(0),
        LocalGet(1),
        LocalGet(2),
        Call(event),
        I32Eqz,
        If(BlockType::Empty),
        Unreachable,
        End,
        Else,
        LocalGet(0),
        I32Const(6),
        I32Eq,
        If(BlockType::Empty),
        // Publish intent before requesting source cancellation. Cancel only
        // the root here: an already-running finally may await a child that
        // must survive until the existing retirement waves can drain it.
        I32Const(1),
        GlobalSet(8),
        GlobalGet(1),
        Call(cancel_root),
        Drop,
        Else,
        LocalGet(0),
        If(BlockType::Empty),
        Unreachable,
        End,
        End,
        End,
    ]);
    if wake.is_some() {
        callback_body.push(End);
    }
    callback_body.push(Call(step));
    if concurrent {
        callback_body.push(Call(save_row));
    }
    callback_body.push(End);
    emit(&mut code, callback_body);
    // Host recovery is explicit after a core trap; it never replays entry.
    let recovery = index + 4;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    emit(
        &mut code,
        vec![
            GlobalGet(7),
            If(BlockType::Empty),
            Unreachable,
            End,
            Call(recover_runtime),
            GlobalGet(6),
            If(BlockType::Empty),
            GlobalGet(5),
            Call(enter_scope),
            Drop,
            I32Const(0),
            GlobalSet(6),
            End,
            End,
        ],
    );
    let quarantine = index + 5;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    emit(
        &mut code,
        vec![
            I32Const(1),
            GlobalSet(7),
            GlobalGet(4),
            If(BlockType::Empty),
            GlobalGet(3),
            Call(quarantine_bridge),
            End,
            End,
        ],
    );
    let mut exports = ExportSection::new();
    // Private read-only retirement observation: a task root or any active,
    // interrupted-entry, quarantine or cancellation latch makes this nonzero.
    // This is a core export only, absent from the selected WIT world.
    let retirement_stats = index + functions.len();
    types.ty().function([], [ValType::I32]);
    functions.function(next_type);
    let mut stats_body = vec![
        GlobalGet(1),
        runtime_abi::sentinel_value(runtime_abi::NIL),
        RefEq,
        I32Eqz,
        GlobalGet(4),
        I32Or,
        GlobalGet(6),
        I32Or,
        GlobalGet(7),
        I32Or,
        GlobalGet(8),
        I32Or,
    ];
    if concurrent {
        stats_body.extend([async_invocations::live(), I32Or]);
    }
    if borrowed {
        stats_body.extend([GlobalGet(12), RefIsNull, I32Eqz, I32Or]);
    }
    stats_body.push(End);
    emit(&mut code, stats_body);
    next_type += 1;
    if let Some(context) = context_get {
        async_invocations::functions(
            &mut types,
            &mut functions,
            &mut code,
            &mut next_type,
            context,
            context_set,
            next_key.expect("concurrent invocation key allocator"),
            borrowed,
        );
    }
    exports.export(
        "suss.async.retirement-stats",
        ExportKind::Func,
        retirement_stats,
    );
    exports
        .export("quarantine", ExportKind::Func, quarantine)
        .export("entry", ExportKind::Func, entry)
        .export("callback", ExportKind::Func, callback)
        .export("recover", ExportKind::Func, recovery);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&globals)
        .section(&exports)
        .section(&StartSection {
            function_index: init,
        })
        .section(&code);
    module.finish()
}
fn emit(code: &mut CodeSection, body: Vec<Instruction<'static>>) {
    emit_with_locals(code, [], body);
}
fn emit_with_locals<const N: usize>(
    code: &mut CodeSection,
    locals: [(u32, ValType); N],
    body: Vec<Instruction<'static>>,
) {
    let mut function = Function::new(locals);
    for instruction in body {
        function.instruction(&instruction);
    }
    code.function(&function);
}
// Validate resolved scalar shapes before allocating assembly state.
pub(crate) fn check_scalar(
    resolve: &Resolve,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    fn scalar(resolve: &Resolve, mut ty: Type) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        while let Type::Id(id) = ty {
            if !seen.insert(id) {
                return false;
            }
            match resolve.types[id].kind {
                TypeDefKind::Type(next) => ty = next,
                _ => return false,
            }
        }
        ty == Type::U32
    }
    if function.kind != FunctionKind::AsyncFreestanding
        || function.params.len() != 1
        || !scalar(resolve, function.params[0].ty)
        || !function.result.is_some_and(|ty| scalar(resolve, ty))
    {
        return Err(diagnostic(
            "Serial async component requires async func(u32) -> u32",
        ));
    }
    Ok(())
}

#[cfg(all(test, not(suss_generator)))]
#[path = "async_component_entry_tests.rs"]
mod entry_tests;

/// Native host ownership for the generated serial scalar component.
/// A concurrent component trap can poison Wasmtime's task state. This owner
/// preserves the original error and retains the Store without attempting guest
/// reentry or replay. Dispose of the owner explicitly to retire uncertain roots.
#[cfg(suss_host)]
pub struct ScalarHost<T: Send + 'static> {
    store: wasmtime::Store<T>,
    run: wasmtime::component::TypedFunc<(u32,), (u32,)>,
    quarantined: bool,
}
#[cfg(suss_host)]
impl<T: Send + 'static> ScalarHost<T> {
    pub fn new(
        mut store: wasmtime::Store<T>,
        instance: wasmtime::component::Instance,
        export: &str,
    ) -> wasmtime::Result<Self> {
        let run = instance.get_typed_func::<(u32,), (u32,)>(&mut store, export)?;
        Ok(Self {
            store,
            run,
            quarantined: false,
        })
    }
    pub fn is_quarantined(&self) -> bool {
        self.quarantined
    }
    pub fn data(&self) -> &T {
        self.store.data()
    }
    /// All errors retain the Store and prevent subsequent calls. In particular,
    /// OutOfFuel is preserved as OutOfFuel; core recovery tests do not authorize
    /// automatic recovery of a trapped concurrent component call.
    pub async fn call(&mut self, value: u32) -> wasmtime::Result<u32> {
        if self.quarantined {
            wasmtime::bail!("scalar component ownership is quarantined; retire this host");
        }
        // Dropping the Rust call future does not cancel a Wasmtime guest task.
        // Latch before suspension so an abandoned call cannot permit reentry.
        self.quarantined = true;
        let run = self.run;
        let result = self
            .store
            .run_concurrent(async |accessor| run.call_concurrent(accessor, (value,)).await)
            .await;
        match result {
            Ok(Ok((value,))) => {
                self.quarantined = false;
                Ok(value)
            }
            Ok(Err(error)) | Err(error) => {
                self.quarantined = true;
                Err(error)
            }
        }
    }
}
