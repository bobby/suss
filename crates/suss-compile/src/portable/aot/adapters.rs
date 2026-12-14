use super::*;

/// Canonical callback entrypoints for non-suspending source functions. They
/// complete the task exactly once, then report EXIT. No continuation exists:
/// suspension points must use the future rooted-continuation lowering instead.
pub(super) fn async_adapter(
    exports: &[&Export],
    dynamic_memory: bool,
    registry: &composite::Registry,
) -> Vec<u8> {
    let resolve = registry.resolve;
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    for (index, export) in exports.iter().enumerate() {
        types.ty().function(
            export.core_params(resolve),
            export.result.and_then(|ty| ty.core_result(resolve)),
        );
        let result_flat = export
            .result
            .into_iter()
            .flat_map(|ty| ty.flat(resolve))
            .collect::<Vec<_>>();
        let completion_params = if result_flat.len() > Resolve::MAX_FLAT_PARAMS {
            vec![ValType::I32]
        } else {
            result_flat
        };
        types.ty().function(completion_params, []);
        imports.import(
            "suss.aot",
            &export.name,
            EntityType::Function(2 * index as u32),
        );
        imports.import(
            "suss.completion",
            &export.name,
            EntityType::Function(2 * index as u32 + 1),
        );
    }
    if exports
        .iter()
        .any(|export| export.result.is_some_and(|ty| ty.indirect_result(resolve)))
    {
        imports.import(
            "suss.aot",
            "suss.canonical.memory",
            EntityType::Memory(MemoryType {
                minimum: 1,
                maximum: Some(if dynamic_memory { 65536 } else { 1 }),
                memory64: false,
                shared: false,
                page_size_log2: None,
            }),
        );
    }
    let mut loaders = std::collections::BTreeMap::new();
    for (index, export) in exports.iter().enumerate() {
        if let Some(Boundary::Generic(id)) = export.result {
            let flat = Boundary::Generic(id).flat(resolve);
            if flat.len() > 1 && flat.len() <= Resolve::MAX_FLAT_PARAMS {
                let ty = types.len();
                types.ty().function([ValType::I32], flat);
                let function = 2 * exports.len() as u32 + loaders.len() as u32;
                imports.import(
                    "suss.aot",
                    &format!("flat.{}", export.name),
                    EntityType::Function(ty),
                );
                loaders.insert(index, function);
            }
        }
    }
    let mut posts = std::collections::BTreeMap::new();
    if exports
        .iter()
        .any(|export| export.result.is_some_and(|ty| ty.needs_post(resolve)))
    {
        let ty = types.len();
        types.ty().function([ValType::I32], []);
        for (index, export) in exports
            .iter()
            .enumerate()
            .filter(|(_, export)| export.result.is_some_and(|ty| ty.needs_post(resolve)))
        {
            let function = 2 * exports.len() as u32 + loaders.len() as u32 + posts.len() as u32;
            let name = format!("post.{}", export.name);
            imports.import("suss.aot", &name, EntityType::Function(ty));
            posts.insert(index, function);
        }
    }
    let imported = 2 * exports.len() as u32 + loaders.len() as u32 + posts.len() as u32;
    let mut functions = FunctionSection::new();
    let mut public = ExportSection::new();
    let mut code = CodeSection::new();
    for (index, export) in exports.iter().enumerate() {
        let entry_type = types.len();
        types
            .ty()
            .function(export.core_params(resolve), [ValType::I32]);
        functions.function(entry_type);
        public.export(
            &format!("entry.{index}"),
            ExportKind::Func,
            imported + index as u32,
        );
        let flat_params = export.core_params(resolve).len();
        let mut body = Function::new([(1, ValType::I32)]);
        for parameter in 0..flat_params {
            body.instruction(&Instruction::LocalGet(parameter as u32));
        }
        body.instruction(&Instruction::Call(2 * index as u32));
        if let Some(Boundary::Option(ty)) = export.result {
            body.instruction(&Instruction::LocalSet(flat_params as u32))
                .instruction(&Instruction::LocalGet(flat_params as u32))
                .instruction(&Instruction::I32Load8U(MemArg {
                    offset: 0,
                    align: 0,
                    memory_index: 0,
                }))
                .instruction(&Instruction::LocalGet(flat_params as u32))
                .instruction(&ty.payload_load());
        }
        if let Some(Boundary::Generic(id)) = export.result {
            let flat = Boundary::Generic(id).flat(resolve);
            if flat.len() > 1 {
                body.instruction(&Instruction::LocalSet(flat_params as u32))
                    .instruction(&Instruction::LocalGet(flat_params as u32));
                if let Some(loader) = loaders.get(&index) {
                    body.instruction(&Instruction::Call(*loader));
                }
            }
        } else if export.result.is_some_and(|ty| ty.needs_post(resolve)) {
            body.instruction(&Instruction::LocalSet(flat_params as u32));
            let optional = export.result.is_some_and(Boundary::string_option);
            if optional {
                body.instruction(&Instruction::LocalGet(flat_params as u32))
                    .instruction(&Instruction::I32Load8U(MemArg {
                        offset: 0,
                        align: 0,
                        memory_index: 0,
                    }));
            }
            body.instruction(&Instruction::LocalGet(flat_params as u32))
                .instruction(&Instruction::I32Load(MemArg {
                    offset: if optional { 4 } else { 0 },
                    align: 2,
                    memory_index: 0,
                }))
                .instruction(&Instruction::LocalGet(flat_params as u32))
                .instruction(&Instruction::I32Load(MemArg {
                    offset: if optional { 8 } else { 4 },
                    align: 2,
                    memory_index: 0,
                }));
        }
        body.instruction(&Instruction::Call(2 * index as u32 + 1));
        if let Some(post) = posts.get(&index) {
            // task-return consumes canonical bytes before the non-suspending
            // completion call returns. Release transfer ownership exactly once.
            body.instruction(&Instruction::LocalGet(flat_params as u32))
                .instruction(&Instruction::Call(*post));
        }
        body.instruction(&Instruction::I32Const(0))
            .instruction(&Instruction::End);
        code.function(&body);
    }
    let callback_type = types.len();
    types.ty().function([ValType::I32; 3], [ValType::I32]);
    functions.function(callback_type);
    public.export(
        "callback",
        ExportKind::Func,
        imported + exports.len() as u32,
    );
    let mut callback = Function::new([]);
    callback
        .instruction(&Instruction::Unreachable)
        .instruction(&Instruction::End);
    code.function(&callback);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&public)
        .section(&code);
    module.finish()
}

#[derive(Clone, Copy)]
pub(super) enum AdapterInitialization { Source, Bindings }
pub(super) fn adapter(
    exports: &[Export],
    initializers: &[String],
    option_schema: bool,
    list_schema: bool,
    registry: &composite::Registry,
    host_imports: &[imports::Import],
    import_globals: &[super::super::resolve::Global],
    resource_plan: Option<&resources::Plan>,
    resource_bindings: &[super::super::resolve::Global],
    initialization: AdapterInitialization,
) -> Result<Vec<u8>, Diagnostic> {
    let resolve = registry.resolve;
    let generic_schema = !registry.nodes.is_empty();
    let fragment_count = initializers.len();
    // Resource-only providers still need lifetime closures and canonical drop
    // functions, even when no provider function is mapped into source.
    let has_host_adapter = !host_imports.is_empty() || resource_plan.is_some();
    let has_memory = has_host_adapter || exports.iter().any(Export::uses_memory);
    let helpers = if has_memory { HELPERS + 4 } else { HELPERS }
        + if generic_schema {
            4
        } else if list_schema {
            2
        } else {
            0
        };
    let mut types = runtime_abi::prelude();
    let mut imports = ImportSection::new();
    let mut signatures = vec![
        ("binding-get", vec![VALUE], vec![VALUE]),
        ("number-box", vec![ValType::F64], vec![VALUE]),
        ("invoke", vec![VALUE, VALUE], vec![VALUE]),
        ("language-error-new", vec![VALUE], vec![VALUE]),
        ("string-new", vec![ValType::I32], vec![VALUE]),
        (
            "string-set-unit",
            vec![VALUE, ValType::I32, ValType::I32],
            vec![ValType::I32],
        ),
        ("number-unbox", vec![VALUE], vec![ValType::F64]),
        ("bigint-from-u64", vec![ValType::I64], vec![VALUE]),
        ("bigint-fits-u64", vec![VALUE], vec![ValType::I32]),
        ("bigint-low-long", vec![VALUE], vec![ValType::I64]),
    ];
    if has_memory {
        signatures.extend([
            ("string-length", vec![VALUE], vec![ValType::I32]),
            ("string-unit", vec![VALUE, ValType::I32], vec![ValType::I32]),
        ]);
    }
    for (index, (name, params, results)) in signatures.into_iter().enumerate() {
        types.ty().function(params, results);
        imports.import(
            "suss.runtime",
            name,
            EntityType::Function(runtime_abi::TYPE_COUNT + index as u32),
        );
    }
    if has_memory {
        for (index, (name, params, results)) in [
            ("cabi_realloc", vec![ValType::I32; 4], vec![ValType::I32]),
            ("release", vec![ValType::I32; 2], vec![]),
        ]
        .into_iter()
        .enumerate()
        {
            types.ty().function(params, results);
            imports.import(
                "suss.memory",
                name,
                EntityType::Function(runtime_abi::TYPE_COUNT + HELPERS + 2 + index as u32),
            );
        }
        imports.import(
            "suss.memory",
            "memory",
            EntityType::Memory(MemoryType {
                minimum: 1,
                maximum: Some(65536),
                memory64: false,
                shared: false,
                page_size_log2: None,
            }),
        );
    }
    if list_schema || generic_schema {
        for (index, (name, params)) in [
            ("object-array-new", vec![VALUE]),
            ("array-set", vec![VALUE; 3]),
        ]
        .into_iter()
        .enumerate()
        {
            types.ty().function(params, [VALUE]);
            imports.import(
                "suss.runtime",
                name,
                EntityType::Function(runtime_abi::TYPE_COUNT + HELPERS + 4 + index as u32),
            );
        }
    }
    if generic_schema {
        for (index, (name, params)) in [
            ("array-get", vec![VALUE; 2]),
            ("packed-array-length", vec![VALUE]),
        ]
        .into_iter()
        .enumerate()
        {
            let ty = types.len() + runtime_abi::TYPE_COUNT - 1;
            types.ty().function(params, [VALUE]);
            imports.import("suss.runtime", name, EntityType::Function(ty));
            debug_assert_eq!(ty, runtime_abi::TYPE_COUNT + HELPERS + 6 + index as u32);
        }
    }
    types.ty().function([VALUE], []);
    imports.import(
        "suss.runtime",
        "language-exception",
        EntityType::Tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: runtime_abi::TYPE_COUNT + helpers,
        }),
    );
    types.ty().function([], [VALUE]);
    for name in initializers {
        imports.import(
            name,
            "eval",
            EntityType::Function(runtime_abi::TYPE_COUNT + helpers + 1),
        );
    }
    let host_wiring = has_host_adapter.then(|| {
        imports::wire(
            &mut types,
            &mut imports,
            helpers + fragment_count as u32,
            host_imports,
            resolve,
        )
    });
    let resource_first = helpers
        + fragment_count as u32
        + if host_wiring.is_some() {
            2 + host_imports.len() as u32
        } else {
            0
        };
    let resource_wiring =
        resource_plan.map(|plan| resources::wire(&mut types, &mut imports, resource_first, plan));
    let resource_types = resource_plan.map(|_| resources::Types::declare(&mut types));
    // Components forbid duplicate module/name imports. Multiple WIT exports
    // may intentionally map to one live source var, so share only its import.
    let mut global_indices = std::collections::BTreeMap::new();
    for global in exports
        .iter()
        .map(|export| &export.global)
        .chain(import_globals)
        .chain(resource_bindings)
    {
        if !global_indices.contains_key(global) {
            let index = global_indices.len() as u32;
            imports.import(
                global.import_module(),
                &global.import_name(),
                EntityType::Global(GlobalType {
                    val_type: runtime_abi::binding_cell_type(),
                    mutable: false,
                    shared: false,
                }),
            );
            global_indices.insert(global.clone(), index);
        }
    }
    // False, true and undefined follow the binding cells; schema roots follow them.
    let sentinels = global_indices.len() as u32;
    for (name, _) in runtime_abi::SENTINEL_EXPORTS {
        imports.import(
            "suss.runtime",
            name,
            EntityType::Global(GlobalType {
                val_type: runtime_abi::sentinel_type(),
                mutable: false,
                shared: false,
            }),
        );
    }
    let schema_base = sentinels + runtime_abi::SENTINEL_EXPORTS.len() as u32;
    let generic_root = schema_base + u32::from(option_schema) + u32::from(list_schema);
    let imported = helpers
        + fragment_count as u32
        + if host_wiring.is_some() {
            2 + host_imports.len() as u32
        } else {
            0
        }
        + resource_wiring
            .as_ref()
            .map_or(0, |wiring| wiring.import_count);
    let initialization_guard = matches!(initialization, AdapterInitialization::Bindings).then(|| {
        let ty = types.len() + runtime_abi::TYPE_COUNT - 1;
        types.ty().function([VALUE, ValType::I32], []);
        imports.import("suss.runtime", "binding-import-initialization", EntityType::Function(ty));
        imported
    });
    let imported = imported + u32::from(initialization_guard.is_some());
    let posts = exports
        .iter()
        .filter(|export| export.result.is_some_and(|ty| ty.needs_post(resolve)))
        .count() as u32;
    let generic_base = imported + exports.len() as u32 + 1 + posts;
    let resource_base =
        composite::function(generic_base, registry.nodes.len(), 0) + host_imports.len() as u32;
    let resource_descriptor = generic_root + u32::from(generic_schema);
    let resource_carrier = resource_types.map(|types| resources::Carrier {
        types,
        helpers: resources::Helpers {
            object_new: resource_wiring.as_ref().unwrap().object_new,
            string_new: 4,
            string_set: 5,
            error_new: 3,
            error_tag: 0,
            futures: Some(resource_wiring.as_ref().unwrap().futures),
        },
        descriptor: resource_descriptor,
        scope: resource_descriptor + 1,
        borrow_scope: resource_descriptor + 2,
        check_function: resource_base + 1,
        close_function: resource_base + 2,
    });
    let local_base = resource_base + 10 + registry.nodes.len() as u32;
    let await_borrows_function = local_base + 3 * u32::from(resource_wiring.as_ref().is_some_and(|w| w.local.is_some())) + 2;
    let resource_codec = resource_plan.map(|plan| resources::Codec {
        plan,
        resolve,
        drop_calls: &resource_wiring.as_ref().unwrap().drop_calls,
        make_function: resource_base,
        make_borrow_function: resource_base + 9,
        check_function: resource_base + 1,
        state_type: resource_types.unwrap().state,
        async_borrow: false,
        local_borrow_drop: resource_wiring
            .as_ref()
            .and_then(|w| w.local.as_ref())
            .map(|_| local_base),
    });
    let mut functions = FunctionSection::new();
    let mut public = ExportSection::new();
    let mut code = CodeSection::new();
    for (index, export) in exports.iter().enumerate() {
        let ty = types.len() + runtime_abi::TYPE_COUNT - 1;
        types.ty().function(
            export.core_params(resolve),
            export.result.and_then(|ty| ty.core_result(resolve)),
        );
        functions.function(ty);
        public.export(&export.name, ExportKind::Func, imported + index as u32);
        let parameter_base = u32::from(export.indirect_params.is_some());
        let result = parameter_base + export.flat_params(resolve).len() as u32;
        let integer = result + 1;
        // integer + 1 is an unused f64 local.
        let pointer = integer + 2;
        let length = pointer + 1;
        let position = length + 1;
        let unit = position + 1;
        let flat_locals = if export.indirect_params.is_some() {
            export
                .flat_params(resolve)
                .into_iter()
                .map(|ty| (1, ty))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let mut locals = flat_locals;
        locals.extend([
            (1, VALUE),
            (1, ValType::I32),
            (1, ValType::F64),
            (4, ValType::I32),
            (2, VALUE),
            (4, ValType::I32),
            (1, ValType::I64),
            (1, VALUE),
        ]);
        if generic_schema {
            locals.push((export.params.len() as u32, ValType::I32));
        }
        let context_base = unit
            + 9
            + if generic_schema {
                export.params.len() as u32
            } else {
                0
            };
        let result_moves = resource_plan
            .filter(|plan| plan.owned_result(resolve, &export.wit))
            .map(|_| {
                locals.push((1, VALUE));
                context_base
            });
        let borrow_context = resource_plan
            .filter(|plan| plan.borrowed_parameters(resolve, &export.wit))
            .map(|_| {
                let first = context_base + u32::from(result_moves.is_some());
                locals.push((5, VALUE));
                let returned = export
                    .result
                    .and_then(|ty| ty.core_result(resolve))
                    .map(|ty| {
                        locals.push((1, ty));
                        first + 5
                    });
                resources::BorrowContext {
                    previous: first,
                    token: first + 1,
                    error: first + 2,
                    cursor: first + 3,
                    state: first + 4,
                    returned,
                }
            });
        let mut body = Function::new(locals);
        if let Some(context) = &borrow_context {
            resource_carrier
                .as_ref()
                .unwrap()
                .begin_borrow(&mut body, context);
        }
        if let Some(layout) = &export.indirect_params {
            layout.read(&mut body, &export.params, resolve);
        }
        let wide = unit + 7;
        let scratch = unit + 8;
        let generic_inputs = scratch + 1;
        let string_locals = strings::Locals {
            value: result,
            pointer,
            length,
            index: position,
            unit,
        };
        let string_helpers = strings::Helpers {
            new: 4,
            length: HELPERS,
            unit: HELPERS + 1,
            set_unit: 5,
            realloc: HELPERS + 2,
        };
        let list_locals = lists::Locals {
            value: result,
            container: unit + 1,
            array: unit + 2,
            pointer: unit + 3,
            length: unit + 4,
            index: unit + 5,
            output: unit + 6,
            integer,
            sentinels,
            wide,
            scratch,
        };
        let list_root = schema_base + u32::from(option_schema);
        body.instruction(&Instruction::GlobalGet(global_indices[&export.global]))
            .instruction(&Instruction::Call(0));
        let mut parameter = parameter_base;
        for (ordinal, (_, ty)) in export.params.iter().enumerate() {
            match ty {
                Boundary::Generic(id) => {
                    let node = registry.index(Type::Id(*id));
                    if let Some(layout) = &export.indirect_params {
                        body.instruction(&Instruction::LocalGet(0))
                            .instruction(&Instruction::I32Const(layout.offset(ordinal) as i32))
                            .instruction(&Instruction::I32Add);
                    } else {
                        let local = generic_inputs + ordinal as u32;
                        body.instruction(&Instruction::I32Const(0))
                            .instruction(&Instruction::I32Const(0))
                            .instruction(&Instruction::I32Const(registry.nodes[node].align as i32))
                            .instruction(&Instruction::I32Const(registry.nodes[node].size as i32))
                            .instruction(&Instruction::Call(HELPERS + 2))
                            .instruction(&Instruction::LocalSet(local));
                        for field in 0..ty.flat(resolve).len() {
                            body.instruction(&Instruction::LocalGet(parameter + field as u32));
                        }
                        body.instruction(&Instruction::LocalGet(local))
                            .instruction(&Instruction::Call(composite::function(
                                generic_base,
                                node,
                                composite::STORE_FLAT,
                            )))
                            .instruction(&Instruction::LocalGet(local));
                    }
                    body.instruction(&Instruction::Call(composite::function(
                        generic_base,
                        node,
                        composite::COPY,
                    )));
                    parameter += ty.flat(resolve).len() as u32;
                }
                Boundary::List(element) => {
                    lists::copy_in(
                        &mut body,
                        *element,
                        parameter,
                        &list_locals,
                        &string_locals,
                        &string_helpers,
                        list_root,
                        &export.name,
                    );
                    parameter += 2;
                }
                Boundary::String => {
                    body.instruction(&Instruction::LocalGet(parameter))
                        .instruction(&Instruction::LocalSet(pointer))
                        .instruction(&Instruction::LocalGet(parameter + 1))
                        .instruction(&Instruction::LocalSet(length));
                    strings::copy_in(&mut body, &string_locals, &string_helpers);
                    body.instruction(&Instruction::LocalGet(result));
                    parameter += 2;
                }
                Boundary::Scalar(ty) => {
                    body.instruction(&Instruction::LocalGet(parameter));
                    lift_scalar(&mut body, ty, sentinels, wide);
                    parameter += 1;
                }
                Boundary::StringOption => {
                    body.instruction(&Instruction::LocalGet(parameter))
                        .instruction(&Instruction::If(BlockType::Result(VALUE)))
                        .instruction(&Instruction::LocalGet(parameter + 1))
                        .instruction(&Instruction::LocalSet(pointer))
                        .instruction(&Instruction::LocalGet(parameter + 2))
                        .instruction(&Instruction::LocalSet(length));
                    strings::copy_in(&mut body, &string_locals, &string_helpers);
                    body.instruction(&Instruction::LocalGet(result))
                        .instruction(&Instruction::Else)
                        .instruction(&runtime_abi::sentinel_value(runtime_abi::NIL))
                        .instruction(&Instruction::End)
                        .instruction(&Instruction::LocalSet(result))
                        .instruction(&Instruction::GlobalGet(schema_base))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&Instruction::LocalGet(result))
                        .instruction(&Instruction::ArrayNewFixed {
                            array_type_index: runtime_abi::ARGS,
                            array_size: 2,
                        })
                        .instruction(&Instruction::Call(2));
                    parameter += 3;
                }
                Boundary::Option(ty) => {
                    body.instruction(&Instruction::LocalGet(parameter))
                        .instruction(&Instruction::If(BlockType::Result(VALUE)))
                        .instruction(&Instruction::LocalGet(parameter + 1));
                    lift_scalar(&mut body, ty, sentinels, wide);
                    body.instruction(&Instruction::Else)
                        .instruction(&runtime_abi::sentinel_value(runtime_abi::NIL))
                        .instruction(&Instruction::End);
                    // Consume the lifted scalar exactly once, then form its
                    // [:none]/[:some value] source representation.
                    body.instruction(&Instruction::LocalSet(result))
                        .instruction(&Instruction::GlobalGet(schema_base))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&Instruction::LocalGet(result))
                        .instruction(&Instruction::ArrayNewFixed {
                            array_type_index: runtime_abi::ARGS,
                            array_size: 2,
                        })
                        .instruction(&Instruction::Call(2));
                    parameter += 2;
                }
            }
        }
        body.instruction(&Instruction::ArrayNewFixed {
            array_type_index: runtime_abi::ARGS,
            array_size: export.params.len() as u32,
        });
        // Every source argument now owns its GC value; release canonical input
        // buffers before invoking code that can throw a language exception.
        let mut parameter = parameter_base;
        for (ordinal, (_, ty)) in export.params.iter().enumerate() {
            if let Boundary::Generic(id) = ty {
                let node = registry.index(Type::Id(*id));
                if let Some(layout) = &export.indirect_params {
                    body.instruction(&Instruction::LocalGet(0))
                        .instruction(&Instruction::I32Const(layout.offset(ordinal) as i32))
                        .instruction(&Instruction::I32Add)
                        .instruction(&Instruction::Call(composite::function(
                            generic_base,
                            node,
                            composite::FREE,
                        )));
                } else {
                    let local = generic_inputs + ordinal as u32;
                    body.instruction(&Instruction::LocalGet(local))
                        .instruction(&Instruction::Call(composite::function(
                            generic_base,
                            node,
                            composite::FREE,
                        )))
                        .instruction(&Instruction::LocalGet(local))
                        .instruction(&Instruction::I32Const(registry.nodes[node].size as i32))
                        .instruction(&Instruction::Call(HELPERS + 3));
                }
            }
            if let Some(element) = ty.list() {
                lists::release_input(&mut body, element, parameter, &list_locals);
            }
            if ty.string() {
                body.instruction(&Instruction::LocalGet(parameter))
                    .instruction(&Instruction::LocalGet(parameter + 1))
                    .instruction(&Instruction::I32Const(2))
                    .instruction(&Instruction::I32Mul)
                    .instruction(&Instruction::Call(HELPERS + 3));
            }
            if ty.string_option() {
                body.instruction(&Instruction::LocalGet(parameter))
                    .instruction(&Instruction::If(BlockType::Empty))
                    .instruction(&Instruction::LocalGet(parameter + 1))
                    .instruction(&Instruction::LocalGet(parameter + 2))
                    .instruction(&Instruction::I32Const(2))
                    .instruction(&Instruction::I32Mul)
                    .instruction(&Instruction::Call(HELPERS + 3))
                    .instruction(&Instruction::End);
            }
            parameter += ty.flat(resolve).len() as u32;
        }
        if let Some(layout) = &export.indirect_params {
            body.instruction(&Instruction::LocalGet(0))
                .instruction(&Instruction::I32Const(layout.size as i32))
                .instruction(&Instruction::Call(HELPERS + 3));
        }
        body.instruction(&Instruction::Call(2))
            .instruction(&Instruction::LocalSet(result));
        match export.result {
            None => {}
            Some(Boundary::Generic(id)) => {
                let node = registry.index(Type::Id(id));
                composite::schema_call(&mut body, generic_root, node, true, result);
                body.instruction(&Instruction::LocalSet(result))
                    .instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::Call(composite::function(
                        generic_base,
                        node,
                        composite::VALIDATE,
                    )));
                if let Some(queue) = result_moves {
                    body.instruction(&Instruction::LocalGet(result))
                        .instruction(&Instruction::RefNull(HeapType::Abstract {
                            shared: false,
                            ty: AbstractHeapType::Eq,
                        }))
                        .instruction(&Instruction::Call(resource_base + 10 + node as u32))
                        .instruction(&Instruction::LocalSet(queue));
                }
                body.instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(registry.nodes[node].align as i32))
                    .instruction(&Instruction::I32Const(registry.nodes[node].size as i32))
                    .instruction(&Instruction::Call(HELPERS + 2))
                    .instruction(&Instruction::LocalSet(pointer))
                    .instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::LocalGet(pointer))
                    .instruction(&Instruction::Call(composite::function(
                        generic_base,
                        node,
                        composite::WRITE,
                    )))
                    .instruction(&Instruction::LocalGet(pointer));
                if Boundary::Generic(id).flat(resolve).len() <= 1 {
                    body.instruction(&Instruction::Call(composite::function(
                        generic_base,
                        node,
                        composite::LOAD_FLAT,
                    )))
                    .instruction(&Instruction::LocalGet(pointer))
                    .instruction(&Instruction::Call(composite::function(
                        generic_base,
                        node,
                        composite::FREE,
                    )))
                    .instruction(&Instruction::LocalGet(pointer))
                    .instruction(&Instruction::I32Const(registry.nodes[node].size as i32))
                    .instruction(&Instruction::Call(HELPERS + 3));
                }
            }
            Some(Boundary::List(element)) => {
                lists::copy_out(
                    &mut body,
                    element,
                    &list_locals,
                    &string_locals,
                    &string_helpers,
                    list_root,
                    &export.name,
                );
            }
            Some(Boundary::String) => {
                strings::validate(&mut body, &string_locals, &string_helpers, |body| {
                    boundary_error_message(
                        body,
                        result,
                        &format!(
                            "WIT export {} returned an incompatible Unicode string",
                            export.name
                        ),
                    );
                });
                strings::copy_out(&mut body, &string_locals, &string_helpers);
                body.instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::LocalGet(pointer))
                    .instruction(&Instruction::I32Store(MemArg {
                        offset: 0,
                        align: 2,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::LocalGet(length))
                    .instruction(&Instruction::I32Store(MemArg {
                        offset: 4,
                        align: 2,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::I32Const(0));
            }
            Some(Boundary::StringOption) => {
                body.instruction(&Instruction::GlobalGet(schema_base))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                    .instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::ArrayNewFixed {
                        array_type_index: runtime_abi::ARGS,
                        array_size: 2,
                    })
                    .instruction(&Instruction::Call(2))
                    .instruction(&Instruction::LocalSet(result));
                // A nil result is WIT option none.
                body.instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::RefIsNull)
                    .instruction(&Instruction::If(BlockType::Empty));
                for (offset, align) in [(0, 0), (4, 2), (8, 2)] {
                    body.instruction(&Instruction::I32Const(0))
                        .instruction(&Instruction::I32Const(0));
                    if offset == 0 {
                        body.instruction(&Instruction::I32Store8(MemArg {
                            offset,
                            align,
                            memory_index: 0,
                        }));
                    } else {
                        body.instruction(&Instruction::I32Store(MemArg {
                            offset,
                            align,
                            memory_index: 0,
                        }));
                    }
                }
                body.instruction(&Instruction::Else);
                strings::validate(&mut body, &string_locals, &string_helpers, |body| {
                    boundary_error_message(
                        body,
                        result,
                        &format!(
                            "WIT export {} returned an incompatible Unicode string option payload",
                            export.name
                        ),
                    );
                });
                strings::copy_out(&mut body, &string_locals, &string_helpers);
                body.instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(1))
                    .instruction(&Instruction::I32Store8(MemArg {
                        offset: 0,
                        align: 0,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::LocalGet(pointer))
                    .instruction(&Instruction::I32Store(MemArg {
                        offset: 4,
                        align: 2,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::LocalGet(length))
                    .instruction(&Instruction::I32Store(MemArg {
                        offset: 8,
                        align: 2,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::End)
                    .instruction(&Instruction::I32Const(0));
            }
            Some(Boundary::Scalar(ty)) => lower_scalar(
                &mut body,
                ty,
                result,
                integer,
                wide,
                &export.name,
                sentinels,
            ),
            Some(Boundary::Option(ty)) => {
                debug_assert!(option_schema);
                body.instruction(&Instruction::GlobalGet(schema_base))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                    .instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::ArrayNewFixed {
                        array_type_index: runtime_abi::ARGS,
                        array_size: 2,
                    })
                    .instruction(&Instruction::Call(2))
                    .instruction(&Instruction::LocalSet(result));
                // Scalar option returns use a fixed canonical return area. No
                // allocation, ownership transfer or post-return free is needed.
                // A nil result is WIT option none.
                body.instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::RefIsNull)
                    .instruction(&Instruction::If(BlockType::Empty))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Store8(MemArg {
                        offset: 0,
                        align: 0,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::Else)
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(1))
                    .instruction(&Instruction::I32Store8(MemArg {
                        offset: 0,
                        align: 0,
                        memory_index: 0,
                    }))
                    .instruction(&Instruction::I32Const(0));
                lower_scalar(
                    &mut body,
                    ty,
                    result,
                    integer,
                    wide,
                    &export.name,
                    sentinels,
                );
                let store = ty.payload_store();
                body.instruction(&store)
                    .instruction(&Instruction::End)
                    .instruction(&Instruction::I32Const(0));
            }
        }
        if let Some(context) = &borrow_context {
            resource_carrier
                .as_ref()
                .unwrap()
                .finish_borrow(&mut body, context);
        }
        if let Some(queue) = result_moves {
            body.instruction(&Instruction::LocalGet(queue))
                .instruction(&Instruction::Call(resource_base + 5));
        }
        body.instruction(&Instruction::End);
        code.function(&body);
    }
    let start_type = types.len() + runtime_abi::TYPE_COUNT - 1;
    types.ty().function([], []);
    functions.function(start_type);
    let mut start = Function::new([(1, VALUE)]);
    let schema_count =
        usize::from(option_schema) + usize::from(list_schema) + usize::from(generic_schema);
    let initialize_resources = |start: &mut Function| {
        if let Some(carrier) = &resource_carrier {
            resources::initialize_descriptor(
                start,
                carrier.helpers,
                resource_wiring.as_ref().unwrap().descriptor_new,
                resource_descriptor,
            );
            let mut operations = vec![(resource_base + 3, 1), (resource_base + 8, 1), (await_borrows_function + 1, 1)];
            if resource_wiring.as_ref().unwrap().local.is_some() {
                operations.extend([(local_base + 1, 3), (local_base + 2, 1)]);
            }
            for (binding, (invoker, arity)) in resource_bindings.iter().zip(operations) {
                resources::install_operation(
                    start,
                    global_indices[binding],
                    invoker,
                    arity,
                    host_wiring.as_ref().expect("resource host wiring"),
                );
            }
        }
    };
    if matches!(initialization, AdapterInitialization::Bindings) {
        debug_assert!(!option_schema && !list_schema);
        debug_assert_eq!(fragment_count, usize::from(generic_schema));
        if generic_schema {
            start.instruction(&Instruction::Call(helpers)).instruction(&Instruction::GlobalSet(generic_root));
        }
        initialize_resources(&mut start);
        if let Some(wiring) = &host_wiring {
            imports::install(&mut start, host_imports, import_globals, &global_indices, wiring,
                composite::function(generic_base, registry.nodes.len(), 0));
        }
        // Synchronous closures become available after Runtime core initialization;
        // seal them immediately, before any user initializer can run.
        for global in import_globals.iter().chain(resource_bindings) {
            start.instruction(&Instruction::GlobalGet(global_indices[global]))
                .instruction(&Instruction::I32Const(1))
                .instruction(&Instruction::Call(initialization_guard.unwrap()));
        }
    } else {
    for index in 0..fragment_count - schema_count {
        start
            .instruction(&Instruction::Call(helpers + index as u32))
            .instruction(&Instruction::Drop);
        if option_schema && index == 0 {
            // The first fragment provides compiled Runtime core. Capture schema
            // closures and constructors before any user initializer can redefine
            // those public cells. This private root is never exported.
            start
                .instruction(&Instruction::Call(
                    helpers + (fragment_count - schema_count) as u32,
                ))
                .instruction(&Instruction::GlobalSet(schema_base));
        }
        if list_schema && index == 0 {
            start
                .instruction(&Instruction::Call(
                    helpers + fragment_count as u32 - 1 - u32::from(generic_schema),
                ))
                .instruction(&Instruction::GlobalSet(
                    schema_base + u32::from(option_schema),
                ));
        }
        if generic_schema && index == 0 {
            start
                .instruction(&Instruction::Call(helpers + fragment_count as u32 - 1))
                .instruction(&Instruction::GlobalSet(generic_root));
        }
        if index == 0 {
            initialize_resources(&mut start);
        }
        if let Some(wiring) = &host_wiring {
            if index == 0 {
                imports::install(
                    &mut start,
                    host_imports,
                    import_globals,
                    &global_indices,
                    wiring,
                    composite::function(generic_base, registry.nodes.len(), 0),
                );
            }
        }
    }
    }
    start.instruction(&Instruction::End);
    code.function(&start);
    for export in exports
        .iter()
        .filter(|export| export.result.is_some_and(|ty| ty.needs_post(resolve)))
    {
        // TypeSection counts the shared recursive group as one entry, while
        // core type indices count all TYPE_COUNT members of that group.
        let ty = types.len() + runtime_abi::TYPE_COUNT - 1;
        types.ty().function([ValType::I32], []);
        let index = imported + functions.len();
        functions.function(ty);
        public.export(&format!("post.{}", export.name), ExportKind::Func, index);
        let mut post = Function::new([(3, ValType::I32)]);
        if let Some(Boundary::Generic(id)) = export.result {
            let node = registry.index(Type::Id(id));
            post.instruction(&Instruction::LocalGet(0))
                .instruction(&Instruction::Call(composite::function(
                    generic_base,
                    node,
                    composite::FREE,
                )))
                .instruction(&Instruction::LocalGet(0))
                .instruction(&Instruction::I32Const(registry.nodes[node].size as i32))
                .instruction(&Instruction::Call(HELPERS + 3))
                .instruction(&Instruction::End);
            code.function(&post);
            continue;
        }
        if let Some(element) = export.result.and_then(Boundary::list) {
            lists::post_return(&mut post, element);
            post.instruction(&Instruction::End);
            code.function(&post);
            continue;
        }
        let optional = export.result.is_some_and(Boundary::string_option);
        if optional {
            post.instruction(&Instruction::LocalGet(0))
                .instruction(&Instruction::I32Load8U(MemArg {
                    offset: 0,
                    align: 0,
                    memory_index: 0,
                }))
                .instruction(&Instruction::If(BlockType::Empty));
        }
        post.instruction(&Instruction::LocalGet(0))
            .instruction(&Instruction::I32Load(MemArg {
                offset: if optional { 4 } else { 0 },
                align: 2,
                memory_index: 0,
            }))
            .instruction(&Instruction::LocalGet(0))
            .instruction(&Instruction::I32Load(MemArg {
                offset: if optional { 8 } else { 4 },
                align: 2,
                memory_index: 0,
            }))
            .instruction(&Instruction::I32Const(2))
            .instruction(&Instruction::I32Mul)
            .instruction(&Instruction::Call(HELPERS + 3));
        if optional {
            post.instruction(&Instruction::End);
        }
        post.instruction(&Instruction::End);
        code.function(&post);
    }
    if generic_schema {
        debug_assert_eq!(imported + functions.len(), generic_base);
        registry.emit(
            &mut types,
            &mut functions,
            &mut code,
            generic_base,
            generic_root,
            sentinels,
            resource_codec.as_ref(),
        );
        for export in exports {
            if let Some(Boundary::Generic(id)) = export.result {
                let node = registry.index(Type::Id(id));
                public.export(
                    &format!("flat.{}", export.name),
                    ExportKind::Func,
                    composite::function(generic_base, node, composite::LOAD_FLAT),
                );
            }
        }
    }
    if let Some(wiring) = &host_wiring {
        imports::emit_invokers(
            host_imports,
            registry,
            &mut functions,
            &mut code,
            wiring,
            generic_base,
            generic_root,
            resource_plan.map(|_| (resource_base + 10, resource_base + 5)),
        )?;
    }
    if let Some(carrier) = &resource_carrier {
        debug_assert_eq!(imported + functions.len(), resource_base);
        resources::Shared::export(
            &mut public,
            resource_base,
            &resource_wiring.as_ref().unwrap().drop_calls,
        );
        for (ty, body) in [
            (carrier.types.make, carrier.make()),
            (carrier.types.check, carrier.check()),
            (carrier.types.close, carrier.close()),
            (runtime_abi::INVOKE, carrier.invoke_close()),
            (carrier.types.reserve, carrier.reserve()),
            (carrier.types.commit, carrier.commit()),
            (carrier.types.close, carrier.cleanup_scope()),
            (
                runtime_abi::INVOKE,
                carrier.invoke_scope_cleanup(resource_base + 6),
            ),
            (
                runtime_abi::INVOKE,
                carrier.invoke_scope(
                    resource_base + 7,
                    resource_wiring.as_ref().unwrap().try_invoke,
                    host_wiring.as_ref().unwrap().closure_new,
                ),
            ),
            (carrier.types.make, carrier.make_borrow()),
        ] {
            functions.function(ty);
            code.function(&body);
        }
        registry.emit_resource_arguments(
            &mut functions,
            &mut code,
            carrier.types.gather,
            resource_base + 10,
            resource_base + 4,
            resource_codec.as_ref().unwrap(),
        );
        if let Some(local) = resource_wiring.as_ref().and_then(|w| w.local.as_ref()) {
            debug_assert_eq!(imported + functions.len(), local_base);
            public.export(&resources::shared_name("drop-local-borrow"), ExportKind::Func, local_base);
            resources::emit_local_operations(
                &mut functions,
                &mut code,
                carrier,
                resource_plan.unwrap(),
                local,
                resource_base,
                &resource_wiring.as_ref().unwrap().drop_calls,
            );
        }
    }
    if let Some(carrier) = &resource_carrier {
        for (name, body) in [("acquire-borrows", carrier.acquire_borrows()), ("release-borrows", carrier.release_borrows())] {
            public.export(&resources::shared_name(name), ExportKind::Func, imported + functions.len());
            functions.function(carrier.types.commit);
            code.function(&body);
        }
        debug_assert_eq!(imported + functions.len(), await_borrows_function);
        let wait_type = types.len() + runtime_abi::TYPE_COUNT - 1;
        types.ty().function([VALUE], [VALUE]);
        functions.function(wait_type);
        code.function(&carrier.await_borrows());
        functions.function(runtime_abi::INVOKE);
        code.function(&carrier.invoke_await_borrows(await_borrows_function));
        carrier.emit_async_borrow_functions(&mut types, &mut functions, &mut code, &mut public, imported);
    }
    if let Some(guard) = initialization_guard {
        let index = imported + functions.len();
        functions.function(start_type);
        public.export("finish-initialization", ExportKind::Func, index);
        let mut body = Function::new([]);
        for global in import_globals.iter().chain(resource_bindings) {
            body.instruction(&Instruction::GlobalGet(global_indices[global]))
                .instruction(&Instruction::I32Const(0))
                .instruction(&Instruction::Call(guard));
        }
        body.instruction(&Instruction::End);
        code.function(&body);
    }
    let mut module = Module::new();
    module
        .section(&runtime_abi::Manifest::default().section())
        .section(&types)
        .section(&imports)
        .section(&functions);
    if !has_memory
        && exports
            .iter()
            .any(|export| export.result.is_some_and(Boundary::optional))
    {
        let mut memory = MemorySection::new();
        memory.memory(MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        module.section(&memory);
    }
    if has_memory
        || exports
            .iter()
            .any(|export| export.result.is_some_and(Boundary::optional))
    {
        public.export("suss.canonical.memory", ExportKind::Memory, 0);
    }
    if option_schema || list_schema || generic_schema || resource_plan.is_some() {
        let mut globals = GlobalSection::new();
        for _ in 0..schema_count + 3 * usize::from(resource_plan.is_some()) {
            globals.global(
                GlobalType {
                    val_type: VALUE,
                    mutable: true,
                    shared: false,
                },
                // Schema helper roots hold nil until initialized.
                &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
            );
        }
        module.section(&globals);
    }
    if matches!(initialization, AdapterInitialization::Bindings) {
        public.export("initialize", ExportKind::Func, imported + exports.len() as u32);
    }
    module.section(&public);
    if matches!(initialization, AdapterInitialization::Source) {
        module.section(&StartSection { function_index: imported + exports.len() as u32 });
    }
    if host_wiring.is_some() {
        let first = composite::function(generic_base, registry.nodes.len(), 0);
        let mut elements = ElementSection::new();
        let mut refs = (0..host_imports.len())
            .map(|i| first + i as u32)
            .collect::<Vec<_>>();
        if let Some(wiring) = &resource_wiring {
            refs.extend(wiring.drop_calls.iter().copied());
            refs.extend([resource_base + 3, resource_base + 7, resource_base + 8, await_borrows_function + 1]);
            if wiring.local.is_some() {
                refs.extend([local_base, local_base + 1, local_base + 2]);
            }
        }
        elements.declared(Elements::Functions(std::borrow::Cow::Owned(refs)));
        module.section(&elements);
    }
    module.section(&code);
    Ok(module.finish())
}
/// `wide` is an `i64` scratch local for boxing a long.
pub(super) fn lift_scalar(body: &mut Function, ty: &Scalar, sentinels: u32, wide: u32) {
    match ty {
        Scalar::Char => characters::lift(body, wide),
        Scalar::Bool => {
            for instruction in runtime_abi::boolean_in(sentinels) {
                body.instruction(&instruction);
            }
        }
        Scalar::F32 => {
            body.instruction(&Instruction::F64PromoteF32)
                .instruction(&Instruction::Call(1));
        }
        Scalar::F64 => {
            body.instruction(&Instruction::Call(1));
        }
        Scalar::U64 => {
            // Preserve unsigned canonical bits as a positive exact magnitude.
            body.instruction(&Instruction::LocalTee(wide))
                .instruction(&Instruction::I64Const(0))
                .instruction(&Instruction::I64LtS)
                .instruction(&Instruction::If(BlockType::Result(VALUE)))
                .instruction(&Instruction::LocalGet(wide))
                .instruction(&Instruction::Call(BIGINT_FROM_U64))
                .instruction(&Instruction::Else)
                .instruction(&Instruction::LocalGet(wide));
            for instruction in runtime_abi::long_box_in(wide) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::End);
        }
        Scalar::S64 => {
            for instruction in runtime_abi::long_box_in(wide) {
                body.instruction(&instruction);
            }
        }
        Scalar::U8 | Scalar::S8 | Scalar::U16 | Scalar::S16 | Scalar::U32 | Scalar::S32 => {
            // Normalize canonical subword bits before widening to a long;
            // u32 must stay unsigned.
            match ty {
                Scalar::U8 => {
                    body.instruction(&Instruction::I32Const(255))
                        .instruction(&Instruction::I32And);
                }
                Scalar::S8 => {
                    body.instruction(&Instruction::I32Extend8S);
                }
                Scalar::U16 => {
                    body.instruction(&Instruction::I32Const(65535))
                        .instruction(&Instruction::I32And);
                }
                Scalar::S16 => {
                    body.instruction(&Instruction::I32Extend16S);
                }
                _ => {}
            }
            body.instruction(&if matches!(ty, Scalar::U8 | Scalar::U16 | Scalar::U32) {
                Instruction::I64ExtendI32U
            } else {
                Instruction::I64ExtendI32S
            });
            for instruction in runtime_abi::long_box_in(wide) {
                body.instruction(&instruction);
            }
        }
    }
}

/// `integer` is an `i32` scratch local and `wide` an `i64` one.
pub(super) fn lower_scalar(
    body: &mut Function,
    scalar: Scalar,
    result: u32,
    integer: u32,
    wide: u32,
    name: &str,
    sentinels: u32,
) {
    match scalar {
        Scalar::Char => characters::lower(body, result, integer, name),
        Scalar::Bool => {
            // A WIT bool must be false or true.
            body.instruction(&Instruction::LocalGet(result))
                .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                .instruction(&Instruction::RefEq)
                .instruction(&Instruction::LocalTee(integer))
                .instruction(&Instruction::LocalGet(result))
                .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                .instruction(&Instruction::RefEq)
                .instruction(&Instruction::I32Or)
                .instruction(&Instruction::I32Eqz)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End)
                .instruction(&Instruction::LocalGet(integer));
        }
        Scalar::F32 | Scalar::F64 => {
            // Any number, as a double; f32 rounds.
            for instruction in runtime_abi::number_test(result) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::I32Eqz)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End);
            if matches!(scalar, Scalar::F32) {
                // A long rounds once, as Clojure's float does, not through
                // a double first.
                for instruction in runtime_abi::long_test(result) {
                    body.instruction(&instruction);
                }
                body.instruction(&Instruction::If(BlockType::Result(ValType::F32)));
                for instruction in runtime_abi::long_to_i64(result) {
                    body.instruction(&instruction);
                }
                body.instruction(&Instruction::F32ConvertI64S)
                    .instruction(&Instruction::Else);
                body.instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::Call(NUMBER_UNBOX));
                body.instruction(&Instruction::F32DemoteF64)
                    .instruction(&Instruction::End);
            } else {
                body.instruction(&Instruction::LocalGet(result))
                    .instruction(&Instruction::Call(NUMBER_UNBOX));
            }
        }
        Scalar::U64 => {
            for instruction in runtime_abi::long_test(result) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
            for instruction in runtime_abi::long_to_i64(result) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::LocalTee(wide))
                .instruction(&Instruction::I64Const(0))
                .instruction(&Instruction::I64LtS)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End)
                .instruction(&Instruction::LocalGet(wide))
                .instruction(&Instruction::Else)
                .instruction(&Instruction::LocalGet(result))
                .instruction(&Instruction::RefTestNonNull(HeapType::Concrete(
                    runtime_abi::BIGINT,
                )))
                .instruction(&Instruction::I32Eqz)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End)
                .instruction(&Instruction::LocalGet(result))
                .instruction(&Instruction::Call(BIGINT_FITS_U64))
                .instruction(&Instruction::I32Eqz)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End)
                .instruction(&Instruction::LocalGet(result))
                .instruction(&Instruction::Call(BIGINT_LOW_LONG))
                .instruction(&Instruction::End);
        }
        scalar => {
            // A long within the type's range; a double is not converted.
            let (min, max) = scalar.integer_bounds().unwrap();
            for instruction in runtime_abi::long_test(result) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::I32Eqz)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End);
            for instruction in runtime_abi::long_to_i64(result) {
                body.instruction(&instruction);
            }
            body.instruction(&Instruction::LocalTee(wide))
                .instruction(&Instruction::I64Const(min))
                .instruction(&Instruction::I64LtS)
                .instruction(&Instruction::LocalGet(wide))
                .instruction(&Instruction::I64Const(max))
                .instruction(&Instruction::I64GtS)
                .instruction(&Instruction::I32Or)
                .instruction(&Instruction::If(BlockType::Empty));
            boundary_error(body, result, name);
            body.instruction(&Instruction::End)
                .instruction(&Instruction::LocalGet(wide));
            if !matches!(scalar, Scalar::U64 | Scalar::S64) {
                body.instruction(&Instruction::I32WrapI64);
            }
        }
    }
}

pub(super) fn boundary_error(body: &mut Function, local: u32, name: &str) {
    boundary_error_message(
        body,
        local,
        &format!("WIT export {name} returned an incompatible scalar value"),
    );
}
pub(super) fn boundary_error_message(body: &mut Function, local: u32, message: &str) {
    let message = message.encode_utf16().collect::<Vec<_>>();
    body.instruction(&Instruction::I32Const(message.len() as i32))
        .instruction(&Instruction::Call(4))
        .instruction(&Instruction::LocalSet(local));
    for (index, unit) in message.into_iter().enumerate() {
        body.instruction(&Instruction::LocalGet(local))
            .instruction(&Instruction::I32Const(index as i32))
            .instruction(&Instruction::I32Const(unit as i32))
            .instruction(&Instruction::Call(5))
            .instruction(&Instruction::Drop);
    }
    body.instruction(&Instruction::LocalGet(local))
        .instruction(&Instruction::Call(3))
        .instruction(&Instruction::Throw(0));
}
