//! Generated ordinary-data canonical async component assembly.
//!
//! Prepared Runtime fragments and mapped imports share one environment and
//! initialize once. Each async export uses the same driver generator, with
//! rooted rows for overlapping canonical invocations and shared import journals.
//! Synchronous exports reuse the ordinary AOT adapter. Callbacks pump bounded
//! source turns; failed terminal outcomes trap after outstanding imports drain.
//! Unexpected native/canonical errors require retiring the complete Store;
//! uncertain calls and frees must never be replayed or caught as source errors.
mod bindings;
mod transfers;
mod scalar;
pub(crate) use scalar::check_scalar;
#[cfg(suss_host)]
pub use scalar::ScalarHost;
use driver::*;
mod driver;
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
    component_impl(&mut fragments.to_vec(), None, false, resolve, None, &[import], &[export])
}

pub(crate) fn component_in_world(
    fragments: &mut [PreparedFragment],
    prune: Option<&crate::portable::aot::LinkOptions>,
    merge_sources: bool,
    resolve: &Resolve,
    world: wit_parser::WorldId,
    imports: &[ImportMapping<'_>],
    exports: &[ExportMapping<'_>],
) -> Result<Vec<u8>, Diagnostic> {
    component_impl(fragments, prune, merge_sources, resolve, Some(world), imports, exports)
}
fn component_impl(
    fragments: &mut [PreparedFragment],
    prune: Option<&crate::portable::aot::LinkOptions>,
    merge_sources: bool,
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
    let bindings::Mappings { async_indices, sync_indices, async_exports, sync_exports } =
        bindings::classify(selected.as_ref(), imports, exports)?;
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
    let resource_plan = sync.as_ref().and_then(|plan| plan.resource_plan());
    let imported = u32::try_from(async_indices.len()).map_err(|_| diagnostic("Too many imports"))?;
    let endpoints = resource_plan.as_ref().filter(|_| m != 0).map(|plan| &plan.endpoints);
    let mut codec_types = std::borrow::Cow::Borrowed(resolve);
    let transfers = transfers::Transfers::new(
        &mut codec_types, environment, endpoints, reference_export, imported,
    )?;
    let writers = endpoints.map_or(0, |plan| plan.types.len() as u32);
    let transfer_mappings = transfers.mappings();
    let async_imports = async_indices
        .iter()
        .map(|index| &imports[*index])
        .chain(&transfer_mappings)
        .collect::<Vec<_>>();
    let total_imports = u32::try_from(imports.len()).map_err(|_| diagnostic("Too many imports"))?;
    let n = u32::try_from(async_imports.len()).map_err(|_| diagnostic("Too many async imports"))?;
    n.checked_mul(64)
        .filter(|capacity| *capacity <= i32::MAX as u32)
        .ok_or_else(|| diagnostic("Async import journal capacity exceeds memory32"))?;
    let grouped = n != 1 || synchronous;
    // Imports retain one journal/codec each. Additional export codecs never
    // duplicate import journals or source binding installation.
    // Ordinary zero-import async exports historically accepted direct values.
    // Normalize them at the shared driver boundary; preserve strict future
    // roots for the existing owned and async-import profiles.
    let allow_plain_result = imported == 0
        && async_exports.iter().all(|(_, export)| {
            resource_plan.as_ref().is_none_or(|plan| {
                !plan.owned_parameters(resolve, export.function)
                    && !plan.owned_result(resolve, export.function)
            })
        });

    let mut data = if n == 0 {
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
                    &codec_types,
                    import.function,
                    reference_export,
                    resource_plan.clone(),
                )
            })
            .chain(async_exports.iter().skip(1).map(|(_, export)| {
                async_data::Plan::with_resources(
                    &codec_types,
                    async_imports[0].function,
                    export.function,
                    resource_plan.clone(),
                )
            }))
            .collect::<Result<Vec<_>, _>>()?
    };
    transfers.configure(&mut data)?;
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
    let (schemas, bindings) = bindings::prepare(fragments, prune, imports, exports, sync.as_ref(), &data, &transfers.bindings)?;
    let schema_count = schemas.len() as u32;
    let bridges = async_imports
        .iter()
        .zip(&data)
        .map(|(import, codec)| {
            async_bridge::data_module_with_observer(
                &codec_types,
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
    let mut initialization = crate::portable::initialization::Plan::new(fragments, 0)?;
    let mut links = crate::portable::aot::fragment_links(fragments.iter().chain(schemas.iter()))?;
    let fragments = initialization.link(fragments, &mut links, merge_sources)?;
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
                writers != 0,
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
    let mut modules = vec![runtime_module];
    modules.extend(backing_module);
    modules.push(super::memory::module());
    modules.push(bindings.wasm);
    modules.extend(fragments);
    modules.extend(initialization.module.iter().cloned());
    modules.push(async_bridge::context_module());
    modules.extend(bridges);
    modules.extend(drivers);
    modules.extend(data.iter().map(|plan| plan.module()));
    modules.extend(schemas.iter().map(|schema| schema.wasm.clone()));
    if grouped {
        modules.push(async_import_group::module(n, synchronous, writers));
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
    let owner_drops = sync.as_ref().map(|plan| plan.owner_drop_names()).unwrap_or_default();
    let first_owner_drop = canonical_core_base + canonical.len();
    if let Some(plan) = &resource_plan {
        plan.declare_drops(&mut types, &mut canonical)?;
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
    let transfer_cores = transfers.canonical(&mut types, &mut canonical, canonical_core_base, realloc_core)?;
    // Drop callbacks can introduce an otherwise unnamed nested future schema.
    // Publish those structural declarations before the canonical type uses.
    types.flush(&mut component);
    component.section(&canonical);
    let mut instances = InstanceSection::new();
    // Every codec/bridge sees its own lowered call, while invocation builtins
    // and the canonical waitable set are shared across the complete group.
    for index in 0..c {
        let mut items = transfers::aliases(
            index, n, imported, canonical_core_base, total_imports, &transfer_cores,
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
                        canonical_core_base + imported + index as u32,
                    )
                })
                .chain(owner_drops.iter().enumerate().map(|(index, name)| {
                    (
                        name.as_str(),
                        ExportKind::Func,
                        first_owner_drop + index as u32,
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
        if data[index as usize].owned_import_result() {
            args.push(("suss.bindings.runtime", ModuleArg::Instance(bindings_base)));
        }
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
        let mut args = vec![
            ("suss.runtime", ModuleArg::Instance(0)),
            ("suss.bindings.runtime", ModuleArg::Instance(bindings_base)),
            ("suss.memory", ModuleArg::Instance(memory_base)),
            ("suss.canonical", ModuleArg::Instance(canonical_instance + index)),
            ("suss.context", ModuleArg::Instance(context_instance)),
            ("suss.codecs", ModuleArg::Instance(codec_instance + index)),
        ];
        if data[index as usize].transfer.is_some_and(|t| t.previous) {
            args.push(("suss.overload", ModuleArg::Instance(bridge_instance + index - 1)));
        }
        instances.instantiate(bridge_module + index, args);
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
    let first_export_core = canonical_core_base + canonical.len();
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
#[cfg(all(test, not(suss_generator)))]
#[path = "async_component_entry_tests.rs"]
mod entry_tests;
