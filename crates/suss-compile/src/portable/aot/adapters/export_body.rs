//! Lift one export's inputs, call the captured binding and lower its result.
use super::*;

pub(super) struct Indices {
    pub sentinels: u32,
    pub schema_base: u32,
    pub generic_root: u32,
    pub generic_base: u32,
    pub resource_base: u32,
    pub option_schema: bool,
}

pub(super) fn emit(
    export: &Export,
    binding: u32,
    registry: &composite::Registry,
    indices: Indices,
    resource_plan: Option<&resources::Plan>,
    resource_carrier: Option<&resources::Carrier>,
) -> Function {
    let Indices {
        sentinels,
        schema_base,
        generic_root,
        generic_base,
        resource_base,
        option_schema,
    } = indices;
    let resolve = registry.resolve;
    let generic_schema = !registry.nodes.is_empty();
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
    body.instruction(&Instruction::GlobalGet(binding))
        .instruction(&Instruction::Call(0));
    let mut parameter = parameter_base;
    for (ordinal, (_, ty)) in export.params.iter().enumerate() {
        match ty {
            Boundary::Generic(id) => {
                let node = registry.index(*id);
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
            let node = registry.index(*id);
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
            let node = registry.index(id);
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
    body
}
