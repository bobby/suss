use super::*;

use Instruction::*;

impl FunctionPlan<'_> {
    pub(super) fn scalars(&self, function: &mut Function, inst: &ir::Instruction, boxed: &mut std::collections::HashSet<usize>) {
        let Self { context, locals, offset, field_index_local, long_locals, storage_locals, .. } = *self;
        let mut code = Vec::new();
        let index = |name: &str| context.index(name);
        let sentinels = context.globals.len() as u32;
        match &inst.operation {
            Operation::NilTest(value) => {
                function
                    .instruction(&LocalGet(value.0 as u32 + offset))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&RefEq)
                    .instruction(&LocalGet(value.0 as u32 + offset))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::UNDEFINED, sentinels))
                    .instruction(&RefEq)
                    .instruction(&I32Or);
                if locals.of(inst.result) == unboxed::Repr::Flag {
                    function.instruction(&LocalSet(locals.raw(inst.result)));
                } else {
                    for instruction in runtime_abi::boolean_in(sentinels) {
                        function.instruction(&instruction);
                    }
                    function.instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
            }
            Operation::Bitwise {
                operation,
                arguments,
            } => {
                // Two i31 operands (#361): and, or and xor of sign-extended
                // 31-bit values, and an arithmetic right shift by 0..31,
                // are i31 values again, for longs and JS int32 alike. An
                // unsigned shift of a nonnegative value is the same shift.
                use crate::portable::hir::Bitwise;
                let inline = match operation {
                    Bitwise::And | Bitwise::Int32And => Some(I32And),
                    Bitwise::Or | Bitwise::Int32Or => Some(I32Or),
                    Bitwise::Xor | Bitwise::Int32Xor => Some(I32Xor),
                    Bitwise::Right | Bitwise::Int32Right => Some(I32ShrS),
                    Bitwise::Unsigned | Bitwise::Int32Unsigned => Some(I32ShrU),
                    _ => None,
                }
                .filter(|_| arguments.len() == 2);
                if let Some(op) = inline {
                    let [a, b] = [arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset];
                    i31_operands(function, a, b);
                    if matches!(op, I32ShrS | I32ShrU) {
                        // Only once both are i31: a shift by 0..31, and for
                        // an unsigned shift, a nonnegative value. (`i32.and`
                        // evaluates both sides, so these casts are guarded.)
                        let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                        function
                            .instruction(&If(BlockType::Result(ValType::I32)))
                            .instruction(&LocalGet(b))
                            .instruction(&RefCastNonNull(i31))
                            .instruction(&I31GetU)
                            .instruction(&I32Const(32))
                            .instruction(&I32LtU);
                        if matches!(op, I32ShrU) {
                            function
                                .instruction(&LocalGet(a))
                                .instruction(&RefCastNonNull(i31))
                                .instruction(&I31GetS)
                                .instruction(&I32Const(0))
                                .instruction(&I32GeS)
                                .instruction(&I32And);
                        }
                        function.instruction(&Else).instruction(&I32Const(0)).instruction(&End);
                    }
                    function.instruction(&If(BlockType::Result(VALUE)));
                    i31_values(function, a, b);
                    function
                        .instruction(&op)
                        .instruction(&RefI31)
                        .instruction(&Else)
                        .instruction(&LocalGet(a))
                        .instruction(&LocalGet(b))
                        .instruction(&Call(index(operation.export())))
                        .instruction(&End)
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                } else {
                    for argument in arguments {
                        function.instruction(&LocalGet(argument.0 as u32 + offset));
                    }
                    function
                        .instruction(&Call(index(operation.export())))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                if matches!(locals.of(inst.result), unboxed::Repr::Long | unboxed::Repr::Double | unboxed::Repr::Flag) {
                    // A checked numeric helper has completed the original
                    // operand conversions and returned a long. Reuse its
                    // GC value while keeping subsequent numeric uses raw.
                    locals.unbox_result(&mut code, inst.result);
                    for instruction in code.drain(..) { function.instruction(&instruction); }
                    boxed.insert(inst.result.0);
                }
            }
            Operation::Comparison {
                operation,
                arguments,
            } => {
                // Two i31 operands compare as i32 (#361).
                use crate::portable::hir::Comparison;
                let inline = match operation {
                    Comparison::Less | Comparison::NumberLess => Some(I32LtS),
                    Comparison::LessEqual | Comparison::NumberLessEqual => Some(I32LeS),
                    Comparison::Greater | Comparison::NumberGreater => Some(I32GtS),
                    Comparison::GreaterEqual | Comparison::NumberGreaterEqual => Some(I32GeS),
                    _ => None,
                }
                .filter(|_| arguments.len() == 2);
                if let Some(op) = inline {
                    let [a, b] = [arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset];
                    i31_operands(function, a, b);
                    function.instruction(&If(BlockType::Result(VALUE)));
                    i31_values(function, a, b);
                    function
                        .instruction(&op)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&Else)
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                        .instruction(&End)
                        .instruction(&Else);
                    // In a Clojure numeric comparison (not core's
                    // JS-convention one), operands that are each an i31 or
                    // a boxed long (#385) compare as i64s; anything else
                    // asks the runtime.
                    let clojure = matches!(operation, Comparison::NumberLess | Comparison::NumberLessEqual
                        | Comparison::NumberGreater | Comparison::NumberGreaterEqual);
                    let wide = match op {
                        I32LtS => I64LtS,
                        I32LeS => I64LeS,
                        I32GtS => I64GtS,
                        _ => I64GeS,
                    };
                    let [x, y, _] = long_locals;
                    function.instruction(&Block(BlockType::Result(VALUE))).instruction(&Block(BlockType::Empty));
                    if clojure {
                    long_operand(function, a, x);
                    long_operand(function, b, y);
                    function
                        .instruction(&LocalGet(x))
                        .instruction(&LocalGet(y))
                        .instruction(&wide)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&Else)
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                        .instruction(&End)
                        .instruction(&Br(1));
                    }
                    function
                        .instruction(&End)
                        .instruction(&LocalGet(a))
                        .instruction(&LocalGet(b))
                        .instruction(&Call(index(operation.export())))
                        .instruction(&End)
                        .instruction(&End)
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                } else {
                    for argument in arguments {
                        function.instruction(&LocalGet(argument.0 as u32 + offset));
                    }
                    function
                        .instruction(&Call(index(operation.export())))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
            }
            Operation::Array {
                operation: ArrayOperation::Get,
                arguments,
            } if arguments.len() == 2 => {
                // A packed array reads its storage (#389); anything
                // else, the source array's dense prefix (#361). An
                // object array at an i31 index in range reads inline, as
                // a hinted one does (#446).
                let array = arguments[0].0 as u32 + offset;
                let storage = storage_locals + 6;
                for instruction in object_array_element(array, arguments[1].0 as u32 + offset, storage, field_index_local) {
                    function.instruction(&instruction);
                }
                function
                    .instruction(&LocalGet(storage))
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&ArrayGet(runtime_abi::ARGS))
                    .instruction(&Br(1))
                    .instruction(&End)
                    .instruction(&LocalGet(array))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                    .instruction(&If(BlockType::Result(VALUE)))
                    .instruction(&LocalGet(array))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("packed-array-get-2")))
                    .instruction(&Else)
                    .instruction(&LocalGet(array))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("array-get")))
                    .instruction(&End)
                    .instruction(&End)
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::Array {
                operation: ArrayOperation::Set,
                arguments,
            } if arguments.len() == 3 => {
                // As for one-index reads (#389, #446).
                let storage = storage_locals + 6;
                let value = arguments[2].0 as u32 + offset;
                for instruction in object_array_element(arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset, storage, field_index_local) {
                    function.instruction(&instruction);
                }
                function
                    .instruction(&LocalGet(storage))
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&LocalGet(value))
                    .instruction(&ArraySet(runtime_abi::ARGS))
                    .instruction(&LocalGet(value))
                    .instruction(&Br(1))
                    .instruction(&End)
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                    .instruction(&If(BlockType::Result(VALUE)));
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index("packed-array-set-3"))).instruction(&Else);
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function
                    .instruction(&Call(index("array-set")))
                    .instruction(&End)
                    .instruction(&End)
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::Array {
                operation: ArrayOperation::Length,
                arguments,
            } if arguments.len() == 1 => {
                // alength of a packed array reads its storage's length
                // inline (#442), as an i31 long when it fits; anything
                // else asks the runtime, which boxes or reports it.
                let array = arguments[0].0 as u32 + offset;
                function
                    .instruction(&Block(BlockType::Result(VALUE)))
                    .instruction(&Block(BlockType::Empty))
                    .instruction(&LocalGet(array))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                    .instruction(&I32Eqz)
                    .instruction(&BrIf(0))
                    .instruction(&Block(BlockType::Result(ValType::Ref(RefType { nullable: false,
                        heap_type: HeapType::Abstract { shared: false, ty: AbstractHeapType::Array } }))))
                    .instruction(&LocalGet(array))
                    .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                    .instruction(&StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 })
                    .instruction(&BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF,
                        to_ref_type: RefType { nullable: false,
                            heap_type: HeapType::Abstract { shared: false, ty: AbstractHeapType::Array } } })
                    .instruction(&Drop)
                    .instruction(&Br(1))
                    .instruction(&End)
                    .instruction(&ArrayLen)
                    .instruction(&LocalTee(field_index_local))
                    .instruction(&I32Const(1 << 30))
                    .instruction(&I32GeU)
                    .instruction(&BrIf(0))
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&RefI31)
                    .instruction(&Br(1))
                    .instruction(&End)
                    .instruction(&LocalGet(array))
                    .instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: 1 })
                    .instruction(&Call(index(ArrayOperation::Length.export())))
                    .instruction(&End)
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::Array {
                operation: ArrayOperation::Clone,
                arguments,
            } => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index(ArrayOperation::Clone.export())))
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::Array {
                operation,
                arguments,
            } => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function
                    .instruction(&ArrayNewFixed {
                        array_type_index: runtime_abi::ARGS,
                        array_size: arguments.len() as u32,
                    })
                    .instruction(&Call(index(operation.export())))
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            _ => unreachable!(),
        }
    }
}
