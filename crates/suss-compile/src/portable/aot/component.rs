//! Assemble selected exports and link their canonical adapters.
use super::*;

/// Assemble explicitly mapped synchronous host calls with owned value codecs.
pub fn component_with_imports(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: WorldId,
    mappings: &[(String, Symbol)],
    import_mappings: &[(String, Symbol)],
    optimize: bool,
) -> Result<Vec<u8>, Diagnostic> {
    validate_import_boundary(resolve, world, import_mappings)?;
    let host_imports = if import_mappings.is_empty() {
        Vec::new()
    } else {
        imports::selected(resolve, world, import_mappings)?
    };
    let resource_plan = resources::Plan::selected(resolve, world)?;
    if (!host_imports.is_empty() || resource_plan.is_some()) && optimize {
        return Err(error(
            "Optimized synchronous import adapters remain unimplemented",
        ));
    }
    let last = fragments
        .last()
        .ok_or_else(|| error("AOT needs a prepared source fragment"))?;
    let selected = &resolve.worlds[world];
    let mut exports = Vec::new();
    let mut public_exports = Vec::new();
    let mut used = std::collections::BTreeSet::new();
    let mut add_function =
        |name: String, function: &wit_parser::Function| -> Result<u32, Diagnostic> {
            let matching = mappings
                .iter()
                .filter(|(export, _)| export == &name)
                .collect::<Vec<_>>();
            if matching.len() != 1 {
                return Err(error(format!(
                    "WIT export {name} needs exactly one explicit Suss var mapping"
                )));
            }
            used.insert(name.clone());
            let global = last
                .environment
                .resolve(Phase::Runtime, &matching[0].1, 0..0)?
                .global()
                .clone();
            let index = exports.len() as u32;
            let params = function
                .params
                .iter()
                .map(|param| {
                    Ok((
                        param.name.clone(),
                        boundary(resolve, param.ty, resource_plan.is_some())?,
                    ))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let indirect_params = if params
                .iter()
                .map(|(_, ty)| ty.flat(resolve).len())
                .sum::<usize>()
                > Resolve::MAX_FLAT_PARAMS
            {
                Some(parameters::Layout::new(resolve, function)?)
            } else {
                None
            };
            exports.push(Export {
                name,
                wit: function.clone(),
                global,
                params,
                indirect_params,
                result: function
                    .result
                    .map(|ty| boundary(resolve, ty, resource_plan.is_some()))
                    .transpose()?,
                asynchronous: function.kind == FunctionKind::AsyncFreestanding,
            });
            Ok(index)
        };
    for (key, item) in &selected.exports {
        // Upstream resolution supplies the exact selected alias or package /
        // interface / version; never reconstruct it from unqualified names.
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(function) => {
                let index = add_function(name.clone(), function)?;
                public_exports.push(PublicExport::Function { name, index });
            }
            WorldItem::Interface {
                id, external_id, ..
            } => {
                let interface = &resolve.interfaces[*id];
                let mut functions = Vec::new();
                for (function_name, function) in &interface.functions {
                    let index = add_function(format!("{name}#{function_name}"), function)?;
                    functions.push((function_name.clone(), index));
                }
                public_exports.push(PublicExport::Interface {
                    name,
                    implements: resolve.implements_value(key, item),
                    external_id: external_id.clone(),
                    types: interface
                        .types
                        .iter()
                        .map(|(name, ty)| (name.clone(), *ty))
                        .collect(),
                    functions,
                });
            }
            WorldItem::Type { .. } => {
                return Err(error("Portable AOT type exports remain unimplemented"));
            }
        }
    }
    if mappings.iter().any(|(name, _)| !used.contains(name)) {
        return Err(error("Unknown WIT export mapping"));
    }
    let mut registry = composite::Registry::new(resolve);
    if resource_plan.is_some() {
        registry = registry.permit_resources();
    }
    for export in &exports {
        for ty in export.params.iter().map(|(_, ty)| *ty).chain(export.result) {
            if let Boundary::Generic(id) = ty {
                registry.add(id)?;
            }
        }
    }
    let import_globals = host_imports
        .iter()
        .map(|import| {
            last.environment
                .resolve(Phase::Runtime, &import.source, 0..0)
                .map(|value| value.global().clone())
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let resource_bindings = if let Some(plan) = &resource_plan {
        plan.operations()
            .into_iter()
            .map(|name| {
                last.environment
                    .resolve(
                        Phase::Runtime,
                        &Symbol::namespaced("suss.resource", name),
                        0..0,
                    )
                    .map(|value| value.global().clone())
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
    } else {
        vec![]
    };
    let error_context_bindings=if error_contexts::selected(resolve,world) {
        registry.add(Type::ErrorContext)?;
        error_contexts::OPERATIONS.iter().map(|name|last.environment.resolve(Phase::Runtime,&Symbol::namespaced("suss.error-context",*name),0..0).map(|v|v.global().clone())).collect::<Result<Vec<_>,Diagnostic>>()?
    } else {vec![]};
    let resource_count = resource_plan
        .as_ref()
        .map_or(0, |plan| plan.resources.len() as u32);
    for import in &host_imports {
        for ty in import
            .wit
            .params
            .iter()
            .map(|p| p.ty)
            .chain(import.wit.result)
        {
            registry.add(ty)?;
        }
    }
    let generic_schema = !registry.nodes.is_empty();
    // Compile the design's tagged option schema through the ordinary source
    // pipeline, preserving nominal persistent-vector and keyword identities.
    // This fragment has no definitions or user macro expansion.
    let option_schema = exports.iter().any(|export| {
        export.params.iter().any(|(_, ty)| ty.optional())
            || export.result.is_some_and(Boundary::optional)
    });
    let list_schema = exports.iter().any(|export| {
        export.params.iter().any(|(_, ty)| ty.list().is_some())
            || export.result.is_some_and(|ty| ty.list().is_some())
    });
    let mut fragments = fragments.to_vec();
    if option_schema {
        fragments.push(super::super::prepare_privileged_fragment(
            r#"(let [identical suss.core/identical?
                        make-array suss.core/array get-array suss.core/aget
                        vector-class suss.core/PersistentVector
                        keyword-class suss.core/Keyword
                        root (.-EMPTY_NODE suss.core/PersistentVector)
                        none [:none] some-tag :some]
                (fn [lifting value]
                    (if lifting
                        (if (identical nil value) none
                            (new vector-class nil 2 5 root (make-array some-tag value) nil))
                        (if (suss.core/instance? vector-class value)
                            (let [length (.-cnt value) tail (.-tail value)]
                                (if (if (identical length 1) true (identical length 2))
                                    (let [tag (get-array tail 0)]
                                        (if (if (suss.core/instance? keyword-class tag)
                                                (identical nil (.-ns tag)) false)
                                            (if (identical length 1)
                                                (if (identical (.-name tag) "none") nil
                                                    (throw "WIT option requires [:none] or [:some value]"))
                                                (if (identical (.-name tag) "some")
                                                    (let [payload (get-array tail 1)]
                                                        (if (identical nil payload)
                                                            (throw "WIT scalar option payload cannot be nil")
                                                            payload))
                                                    (throw "WIT option requires [:none] or [:some value]")))
                                            (throw "WIT option requires [:none] or [:some value]")))
                                    (throw "WIT option requires [:none] or [:some value]")))
                            (throw "WIT option requires [:none] or [:some value]")))))"#,
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    if list_schema {
        fragments.push(super::super::prepare_privileged_fragment(
            list_schema::SOURCE,
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    if generic_schema {
        fragments.push(super::super::prepare_privileged_fragment(
            &registry.source(),
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    // Reject every artifact before assembling any initialization start function.
    let mut source_manifests = Vec::with_capacity(fragments.len());
    for fragment in &mut fragments {
        runtime_abi::verify_artifact(&fragment.wasm, &runtime_abi::Manifest::default())
            .map_err(error)?;
        source_manifests.push(
            artifact_identity::verify(
                &fragment.wasm,
                artifact_identity::Expected {
                    phase: Some(Phase::Runtime),
                    ..Default::default()
                },
            )
            .map_err(error)?,
        );
        fragment.wasm = artifact_identity::without_identity(&fragment.wasm).map_err(error)?;
    }
    let source_provenance = provenance::encode(&source_manifests).map_err(error)?;
    let cells = fragments
        .iter()
        .flat_map(|fragment| fragment.cells.iter().cloned())
        .collect::<Vec<_>>();
    let bindings = core_bindings::compile_with_cells(Phase::Runtime, &cells)?;
    let has_host_adapter = !host_imports.is_empty() || resource_plan.is_some() || registry.has_error_contexts();
    let has_memory = has_host_adapter || exports.iter().any(Export::uses_memory);
    let initialization = super::super::initialization::Plan::new(
        &fragments,
        usize::from(option_schema) + usize::from(list_schema) + usize::from(generic_schema),
    )?;
    let load_count = u32::from(initialization.module.is_some());
    let adapter = adapter(
        &exports,
        &initialization.names,
        option_schema,
        list_schema,
        &registry,
        &host_imports,
        &import_globals,
        resource_plan.as_ref(),
        &resource_bindings,
        &error_context_bindings,
        AdapterInitialization::Source,
    )?;
    let asynchronous = exports
        .iter()
        .filter(|export| export.asynchronous)
        .collect::<Vec<_>>();
    let fragment_links = fragment_links(fragments.iter())?;
    let local_ordinals = resource_plan
        .as_ref()
        .map_or_else(Vec::new, |p| p.local_ordinals());
    let local_count = local_ordinals.len() as u32;
    let local_layout = u32::from(local_count != 0);
    let mut component = Component::new();
    if local_count != 0 {
        // Instantiate storage/destructors before declaring local resource types.
        // The source adapter can then import resource.new/rep/drop without a
        // mutable destructor shim or a hole during Runtime initialization.
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &runtime_abi::module(),
        });
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &resources::backing_module(&local_ordinals),
        });
        let mut early = InstanceSection::new();
        early.instantiate(0, std::iter::empty::<(&str, ModuleArg)>());
        early.instantiate(1, [("suss.runtime", ModuleArg::Instance(0))]);
        component.section(&early);
        let mut aliases = ComponentAliasSection::new();
        for ordinal in &local_ordinals {
            aliases.alias(Alias::CoreInstanceExport {
                instance: 1,
                kind: ExportKind::Func,
                name: &format!("destructor.{ordinal}"),
            });
        }
        component.section(&aliases);
    }
    let randomness = random::Capability::selected(resolve, world)?;
    let random_count = u32::from(randomness.is_some());
    if !host_imports.is_empty() && randomness.is_some() {
        return Err(error(
            "Mixed automatic randomness and explicit host import mappings remain unimplemented",
        ));
    }
    let host_count = host_imports.len() as u32;
    let component_function_base = random_count + host_count;
    let mut resolved_types = super::super::command::shape::Types::new(resolve);
    for (index, ordinal) in local_ordinals.iter().enumerate() {
        resolved_types.define_resource(
            &mut component,
            resource_plan.as_ref().unwrap().resources[*ordinal as usize].id,
            index as u32,
        );
    }

    let (interface_imports, mut host_functions, mut next_host_function) =
        imports::encode_interfaces(
            resolve,
            world,
            &host_imports,
            &mut component,
            &mut resolved_types,
        )?;
    let imported_instance_count = random_count + interface_imports;
    let random_type = randomness
        .as_ref()
        .map(|capability| capability.encode(resolve, &mut resolved_types))
        .transpose()?;
    encode_root_types(
        resolve,
        Some(world),
        &host_imports
            .iter()
            .map(|import| &import.wit)
            .collect::<Vec<_>>(),
        &selected
            .exports
            .values()
            .filter_map(|item| match item {
                WorldItem::Function(function) => Some(function),
                _ => None,
            })
            .collect::<Vec<_>>(),
        &mut component,
        &mut resolved_types,
    )?;
    let mut public_types = std::collections::BTreeMap::new();
    for export in &public_exports {
        if let PublicExport::Interface {
            types, functions, ..
        } = export
        {
            for id in interface_exports::named_types(resolve, types, functions, &exports) {
                public_types.insert(id, resolved_types.named(id)?);
            }
        }
    }
    let mut function_types = Vec::new();
    let mut result_types = Vec::new();
    for export in &exports {
        result_types.push(
            export
                .wit
                .result
                .map(|ty| resolved_types.value(ty))
                .transpose()?,
        );
        // Export capability checks already selected the lifetime adapter for
        // synchronous resource members. Keep their resolved implicit receivers
        // while leaving the command encoder's unadapted-member guard intact.
        function_types.push(resolved_types.resolved_function(&export.wit)?);
    }
    let host_types = host_imports
        .iter()
        .filter(|import| import.interface.is_none())
        .map(|import| resolved_types.function(&import.wit))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    resolved_types.flush(&mut component);
    if let (Some(capability), Some(ty)) = (&randomness, random_type) {
        let mut imports = ComponentImportSection::new();
        imports.import(
            component_name(
                &capability.name,
                capability.implements.as_deref(),
                capability.external_id.as_deref(),
            ),
            ComponentTypeRef::Instance(ty),
        );
        component.section(&imports);
        let mut aliases = ComponentAliasSection::new();
        aliases.alias(Alias::InstanceExport {
            instance: interface_imports,
            kind: ComponentExportKind::Func,
            name: "get-random-u64",
        });
        component.section(&aliases);
        let mut lower = CanonicalFunctionSection::new();
        lower.lower(0, std::iter::empty::<CanonicalOption>());
        component.section(&lower);
    }
    if !host_imports.is_empty() {
        let mut imports = ComponentImportSection::new();
        for ((ordinal, import), ty) in host_imports
            .iter()
            .enumerate()
            .filter(|(_, import)| import.interface.is_none())
            .zip(host_types)
        {
            imports.import(
                component_name(&import.name, None, import.wit.external_id.as_deref()),
                ComponentTypeRef::Func(ty),
            );
            host_functions[ordinal] = Some(next_host_function);
            next_host_function += 1;
        }
        component.section(&imports);
    }
    debug_assert_eq!(next_host_function, host_count);
    let mut modules = std::iter::once(("suss.runtime".to_owned(), runtime_abi::module()))
        .chain(std::iter::once((
            "suss.bindings.runtime".to_owned(),
            bindings.wasm,
        )))
        .chain(
            fragments
                .iter()
                .enumerate()
                .map(|(index, fragment)| (format!("suss.fragment.{index}"), fragment.wasm.clone())),
        )
        .chain(
            initialization
                .module
                .iter()
                .map(|module| (super::super::initialization::MODULE.to_owned(), module.clone())),
        )
        .chain(std::iter::once(("suss.aot".to_owned(), adapter)))
        .collect::<Vec<_>>();
    // ADR-0005 (#357): optimizing merges these into one module, which keeps
    // only the adapter's exports and imports only the allocator, if any.
    if optimize {
        #[cfg(suss_host)]
        {
            // A merged module has one name, so a fragment's link and slot
            // imports name their definer's fragment instead.
            for (index, links) in fragment_links.iter().enumerate() {
                if !links.is_empty() {
                    let module = &mut modules[2 + index].1;
                    *module = optimize::rename_import_modules(module, |name| {
                        links
                            .get(name)
                            .map(|definer| format!("suss.fragment.{definer}"))
                    })?;
                }
            }
            if randomness.is_some() {
                // wasm-merge preserves this instantiation/start order.
                modules.insert(1, ("suss.random.wire".to_owned(), random::wire()));
            }
            modules = vec![("suss.aot".to_owned(), optimize::merge(&modules)?)];
        }
        #[cfg(not(suss_host))]
        return Err(error("--optimize needs the native compiler host"));
    }
    // Module and instance indices of the two layouts. Unoptimized: runtime,
    // bindings, fragments, adapter, then the allocator and bridge modules;
    // the allocator's instance precedes the adapter's. Optimized: the merged
    // module stands for all of the first group.
    let separate = modules.len() > 1;
    let adapter_module = modules.len() as u32 - 1 + local_layout;
    let wire_module = if separate && randomness.is_some() {
        let index = modules.len() as u32 + local_layout;
        modules.push(("suss.random.wire".to_owned(), random::wire()));
        Some(index)
    } else {
        None
    };
    let memory_module = modules.len() as u32 + local_layout;
    let bridge_module = memory_module + u32::from(has_memory);
    for (_, module) in modules.iter().skip(local_layout as usize) {
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: module,
        });
    }
    if has_memory {
        let memory = super::super::command::memory::module();
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &memory,
        });
    }
    if !asynchronous.is_empty() {
        let bridge = async_adapter(&asynchronous, has_memory, &registry);
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &bridge,
        });
    }
    let mut instances = InstanceSection::new();
    let mut args = vec![];
    if randomness.is_some() {
        instances.export_items([("word", ExportKind::Func, local_count)]);
    }
    // Imported provider instance, followed by the runtime and its installer.
    let runtime_instance = if local_count != 0 { 0 } else { random_count };
    let bindings_instance = 1 + 2 * random_count + local_layout;
    let fragment_instance = 2 + 2 * random_count + local_layout;
    if separate {
        if local_count == 0 {
            instances.instantiate(0, std::iter::empty::<(&str, ModuleArg)>());
        }
        if let Some(wire) = wire_module {
            instances.instantiate(
                wire,
                [
                    ("suss.random", ModuleArg::Instance(2 * local_layout)),
                    ("suss.runtime", ModuleArg::Instance(runtime_instance)),
                ],
            );
        }
        instances.instantiate(
            1 + local_layout,
            [("suss.runtime", ModuleArg::Instance(runtime_instance))],
        );
        for (index, links) in fragment_links.iter().enumerate() {
            let mut args = vec![
                (
                    "suss.runtime".to_owned(),
                    ModuleArg::Instance(runtime_instance),
                ),
                (
                    "suss.bindings.runtime".to_owned(),
                    ModuleArg::Instance(bindings_instance),
                ),
            ];
            args.extend(links.iter().map(|(module, definer)| {
                (
                    module.clone(),
                    ModuleArg::Instance(fragment_instance + *definer as u32),
                )
            }));
            instances.instantiate(2 + index as u32 + local_layout, args);
        }
        if load_count != 0 {
            let load = 2 + fragments.len() as u32 + local_layout;
            instances.instantiate(
                load,
                initialization.arguments(runtime_instance, bindings_instance, fragment_instance),
            );
            args.push((
                super::super::initialization::MODULE.to_owned(),
                ModuleArg::Instance(fragment_instance + fragments.len() as u32),
            ));
        }
        args.push((
            "suss.runtime".to_owned(),
            ModuleArg::Instance(runtime_instance),
        ));
        args.push((
            "suss.bindings.runtime".to_owned(),
            ModuleArg::Instance(bindings_instance),
        ));
        args.extend((0..fragments.len()).map(|index| {
            (
                format!("suss.fragment.{index}"),
                ModuleArg::Instance(fragment_instance + index as u32),
            )
        }));
    }
    if !separate && randomness.is_some() {
        args.push(("suss.random".to_owned(), ModuleArg::Instance(0)));
    }
    if local_count != 0 {
        args.push(("suss.resource.backing".to_owned(), ModuleArg::Instance(1)));
    }
    let first_own = if separate {
        fragment_instance + fragments.len() as u32 + load_count
    } else {
        random_count
    };
    if has_memory {
        instances.instantiate(memory_module, std::iter::empty::<(&str, ModuleArg)>());
        args.push(("suss.memory".to_owned(), ModuleArg::Instance(first_own)));
    }
    let adapter_instance = first_own + u32::from(has_memory) + u32::from(has_host_adapter);
    if !has_host_adapter {
        instances.instantiate(adapter_module, args);
        component.section(&instances);
        // Memory must be aliased before canonical task-return uses Unicode results.
        // Alias realloc first so its core function index is stable across sync/async.
        let mut memory_aliases = ComponentAliasSection::new();
        if has_memory
            || exports
                .iter()
                .any(|export| export.result.is_some_and(|ty| ty.indirect_result(resolve)))
        {
            memory_aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance,
                kind: ExportKind::Memory,
                name: "suss.canonical.memory",
            });
        }
        if has_memory {
            memory_aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance - 1,
                kind: ExportKind::Func,
                name: "cabi_realloc",
            });
        }
        if !memory_aliases.is_empty() {
            component.section(&memory_aliases);
        }
    } else {
        // Canon lower needs memory/realloc before the adapter start function
        // can call a provider during guest source initialization.
        component.section(&instances);
        let mut aliases = ComponentAliasSection::new();
        aliases.alias(Alias::CoreInstanceExport {
            instance: first_own,
            kind: ExportKind::Memory,
            name: "memory",
        });
        aliases.alias(Alias::CoreInstanceExport {
            instance: first_own,
            kind: ExportKind::Func,
            name: "cabi_realloc",
        });
        component.section(&aliases);
        let mut lowered = CanonicalFunctionSection::new();
        for function in &host_functions {
            lowered.lower(
                function.expect("resolved host function index"),
                [
                    CanonicalOption::Memory(0),
                    CanonicalOption::Realloc(local_count + random_count),
                    CanonicalOption::UTF16,
                ],
            );
        }
        component.section(&lowered);
        let mut drops = CanonicalFunctionSection::new();
        if let Some(plan) = &resource_plan {
            for resource in &plan.resources {
                drops.resource_drop(
                    resolved_types
                        .existing(resource.id)
                        .ok_or_else(|| error("Resource provider type identity is missing"))?,
                );
            }
        }
        if resource_count != 0 {
            component.section(&drops);
        }
        let mut installed = InstanceSection::new();
        let mut provider_functions = host_imports
            .iter()
            .enumerate()
            .map(|(index, import)| {
                (
                    import.name.clone(),
                    ExportKind::Func,
                    local_count + random_count + 1 + index as u32,
                )
            })
            .collect::<Vec<_>>();
        provider_functions.extend((0..resource_count).map(|i| {
            (
                resources::drop_name(i as usize),
                ExportKind::Func,
                local_count + random_count + 1 + host_count + i,
            )
        }));
        if !local_ordinals.is_empty() {
            let first = local_count + random_count + 1 + host_count + resource_count;
            let mut intrinsics = CanonicalFunctionSection::new();
            for (index, ordinal) in local_ordinals.iter().enumerate() {
                let ty = resolved_types
                    .existing(resource_plan.as_ref().unwrap().resources[*ordinal as usize].id)
                    .expect("local type declared");
                intrinsics.resource_new(ty);
                intrinsics.resource_rep(ty);
                provider_functions.push((
                    resources::new_name(*ordinal),
                    ExportKind::Func,
                    first + 2 * index as u32,
                ));
                provider_functions.push((
                    resources::rep_name(*ordinal),
                    ExportKind::Func,
                    first + 2 * index as u32 + 1,
                ));
            }
            component.section(&intrinsics);
        }
        if registry.has_error_contexts() {
            let first=3*local_count+random_count+1+host_count+resource_count;
            let mut contexts=CanonicalFunctionSection::new();
            contexts.error_context_new([CanonicalOption::Memory(0),CanonicalOption::UTF16]);
            contexts.error_context_debug_message([CanonicalOption::Memory(0),CanonicalOption::Realloc(local_count+random_count),CanonicalOption::UTF16]);
            contexts.error_context_drop();
            component.section(&contexts);
            provider_functions.extend([error_contexts::NEW,error_contexts::DEBUG,error_contexts::DROP].into_iter().enumerate().map(|(i,name)|(name.to_owned(),ExportKind::Func,first+i as u32)));
        }
        installed.export_items(provider_functions);
        args.push((
            "suss.host".to_owned(),
            ModuleArg::Instance(adapter_instance - 1),
        ));
        installed.instantiate(adapter_module, args);
        component.section(&installed);
    }
    let completion_base =
        3 * local_count + random_count + host_count + resource_count + u32::from(has_memory)+3*u32::from(registry.has_error_contexts());
    // Task-return builtins precede bridge instantiation, so the bridge can call
    // the canonical completion operation directly without a mutable shim.
    let mut completion = CanonicalFunctionSection::new();
    for (index, export) in exports.iter().enumerate() {
        if export.asynchronous {
            // task.return takes the flattened result as parameters; a scalar
            // option is a tag and payload, not the adapter's return pointer.
            let string_boundary = export.params.iter().any(|(_, ty)| ty.uses_strings(resolve))
                || export.result.is_some_and(|ty| ty.uses_strings(resolve));
            // Pinned task-return checks encoding against the lifted export even
            // for scalar/void results whose inputs required Unicode lowering.
            let mut options = vec![];
            if string_boundary {
                options.push(CanonicalOption::UTF16);
            }
            if export.result.is_some_and(Boundary::uses_memory) {
                options.push(CanonicalOption::Memory(0));
            }
            completion.task_return(result_types[index], options);
        }
    }
    let bridge_instance = if asynchronous.is_empty() {
        None
    } else {
        component.section(&completion);
        let mut bridge_instances = InstanceSection::new();
        bridge_instances.export_items(asynchronous.iter().enumerate().map(|(index, export)| {
            (
                export.name.as_str(),
                ExportKind::Func,
                completion_base + index as u32,
            )
        }));
        bridge_instances.instantiate(
            bridge_module,
            [
                ("suss.aot", ModuleArg::Instance(adapter_instance)),
                ("suss.completion", ModuleArg::Instance(adapter_instance + 1)),
            ],
        );
        component.section(&bridge_instances);
        Some(adapter_instance + 2)
    };
    let mut aliases = ComponentAliasSection::new();
    let mut canonical = CanonicalFunctionSection::new();
    let mut public = ComponentExportSection::new();
    let mut exported_instances = ComponentInstanceSection::new();
    let mut nested_interfaces = Vec::new();
    let mut core_function = completion_base + asynchronous.len() as u32;
    let callback = bridge_instance.map(|instance| {
        aliases.alias(Alias::CoreInstanceExport {
            instance,
            kind: ExportKind::Func,
            name: "callback",
        });
        let index = core_function;
        core_function += 1;
        index
    });
    let mut asynchronous_index = 0;
    for (index, export) in exports.iter().enumerate() {
        let entry_name = if export.asynchronous {
            let name = format!("entry.{asynchronous_index}");
            asynchronous_index += 1;
            name
        } else {
            export.name.clone()
        };
        aliases.alias(Alias::CoreInstanceExport {
            instance: if export.asynchronous {
                bridge_instance.unwrap()
            } else {
                adapter_instance
            },
            kind: ExportKind::Func,
            name: &entry_name,
        });
        let entry = core_function;
        core_function += 1;
        let string_boundary = export.params.iter().any(|(_, ty)| ty.uses_strings(resolve))
            || export.result.is_some_and(|ty| ty.uses_strings(resolve));
        let mut options = vec![];
        if export.uses_memory() {
            options.extend([
                CanonicalOption::Memory(0),
                CanonicalOption::Realloc(local_count + random_count),
            ]);
            if string_boundary {
                options.push(CanonicalOption::UTF16);
            }
        } else if !export.asynchronous
            && export.result.is_some_and(|ty| ty.indirect_result(resolve))
        {
            options.push(CanonicalOption::Memory(0));
        }
        if export.asynchronous {
            options.extend([
                CanonicalOption::Async,
                CanonicalOption::Callback(callback.unwrap()),
            ]);
        } else if export.result.is_some_and(|ty| ty.needs_post(resolve)) {
            let post_name = format!("post.{}", export.name);
            aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance,
                kind: ExportKind::Func,
                name: &post_name,
            });
            options.push(CanonicalOption::PostReturn(core_function));
            core_function += 1;
        }
        canonical.lift(entry, function_types[index], options);
    }
    for export in public_exports {
        match export {
            PublicExport::Function { name, index } => {
                public.export(
                    component_name(
                        &name,
                        None,
                        exports[index as usize].wit.external_id.as_deref(),
                    ),
                    ComponentExportKind::Func,
                    component_function_base + index,
                    None,
                );
            }
            PublicExport::Interface {
                name,
                implements,
                external_id,
                types,
                functions,
            } => {
                let index = imported_instance_count + exported_instances.len();
                if functions.iter().any(|(_, index)| {
                    !matches!(
                        exports[*index as usize].wit.kind,
                        FunctionKind::Freestanding | FunctionKind::AsyncFreestanding
                    )
                }) {
                    let (nested, arguments) = interface_exports::component(
                        resolve,
                        &types,
                        &functions,
                        &exports,
                        &public_types,
                        component_function_base,
                    )?;
                    exported_instances.instantiate(nested_interfaces.len() as u32, arguments);
                    nested_interfaces.push(nested);
                } else {
                    exported_instances.export_items(
                        types
                            .iter()
                            .map(|(name, id)| {
                                (
                                    component_name(name, None, None),
                                    ComponentExportKind::Type,
                                    public_types[id],
                                )
                            })
                            .chain(functions.iter().map(|(name, function)| {
                                (
                                    component_name(
                                        name,
                                        None,
                                        exports[*function as usize].wit.external_id.as_deref(),
                                    ),
                                    ComponentExportKind::Func,
                                    component_function_base + *function,
                                )
                            }))
                            .collect::<Vec<_>>(),
                    );
                }
                public.export(
                    component_name(&name, implements.as_deref(), external_id.as_deref()),
                    ComponentExportKind::Instance,
                    index,
                    None,
                );
            }
        }
    }
    component.section(&aliases).section(&canonical);
    for nested in &nested_interfaces {
        component.section(&NestedComponentSection(nested));
    }
    component.section(&exported_instances).section(&public);
    component.section(&CustomSection {
        name: std::borrow::Cow::Borrowed(provenance::SECTION),
        data: std::borrow::Cow::Owned(source_provenance),
    });
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .map_err(|failure| error(format!("Invalid portable AOT component: {failure}")))?;
    Ok(bytes)
}
