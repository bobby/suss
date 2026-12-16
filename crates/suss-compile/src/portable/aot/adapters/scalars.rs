//! Convert primitive values and report typed boundary errors.
use super::*;

/// `wide` is an `i64` scratch local for boxing a long.
pub(in crate::portable::aot) fn lift_scalar(
    body: &mut Function,
    ty: &Scalar,
    sentinels: u32,
    wide: u32,
) {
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
pub(in crate::portable::aot) fn lower_scalar(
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

pub(in crate::portable::aot) fn boundary_error(body: &mut Function, local: u32, name: &str) {
    boundary_error_message(
        body,
        local,
        &format!("WIT export {name} returned an incompatible scalar value"),
    );
}
pub(in crate::portable::aot) fn boundary_error_message(
    body: &mut Function,
    local: u32,
    message: &str,
) {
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
