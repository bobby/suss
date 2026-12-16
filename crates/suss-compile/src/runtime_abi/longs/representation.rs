//! The canonical signed i31, boxed i64, and boxed double representation.
use super::*;

const I31_MIN: i64 = -(1 << 30);
const I31_SPAN: i64 = 1 << 31;

pub(super) fn i31() -> HeapType {
    HeapType::I31
}
pub(super) fn long() -> HeapType {
    HeapType::Concrete(LONG)
}
pub(super) fn double() -> HeapType {
    HeapType::Concrete(NUMBER)
}

/// `[i64] -> [i32]`: whether a long fits an i31.
pub(in crate::runtime_abi) fn fits_i31() -> [Instruction<'static>; 4] {
    use Instruction::*;
    [I64Const(-I31_MIN), I64Add, I64Const(I31_SPAN), I64LtU]
}

/// `[] -> [i32]`: whether a local holds a number, inline for helpers that
/// can't call `number-test`.
pub(in crate::runtime_abi) fn number_test(local: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    [
        LocalGet(local),
        RefTestNonNull(i31()),
        LocalGet(local),
        RefTestNonNull(long()),
        I32Or,
        LocalGet(local),
        RefTestNonNull(double()),
        I32Or,
        LocalGet(local), RefTestNonNull(HeapType::Concrete(BIGINT)), I32Or,
        LocalGet(local), RefTestNonNull(HeapType::Concrete(RATIO)), I32Or,
        LocalGet(local), RefTestNonNull(HeapType::Concrete(DECIMAL)), I32Or,
    ].to_vec()
}

/// Defines the representation helpers before any runtime code that uses them.
pub(in crate::runtime_abi) fn intrinsics(b: &mut Builder) {
    use Instruction::*;
    let mut code = vec![LocalGet(0)];
    code.extend(fits_i31());
    code.extend(box_i64(0));
    b.function("long-box", &[ValType::I64], &[VALUE], &code);
    b.function(
        "long-test",
        &[VALUE],
        &[ValType::I32],
        &[
            LocalGet(0),
            RefTestNonNull(i31()),
            LocalGet(0),
            RefTestNonNull(long()),
            I32Or,
        ],
    );
    b.function(
        "double-test",
        &[VALUE],
        &[ValType::I32],
        &[LocalGet(0), RefTestNonNull(double())],
    );
    b.function(
        "number-test",
        &[VALUE],
        &[ValType::I32],
        &number_test(0),
    );
    // Traps unless the value is a long.
    let long_unbox = b.function(
        "long-unbox",
        &[VALUE],
        &[ValType::I64],
        &long_to_i64(0),
    );
    // Any number as a double; traps unless the value is a number.
    b.function(
        "number-unbox",
        &[VALUE],
        &[ValType::F64],
        &[
            LocalGet(0),
            RefTestNonNull(double()),
            If(BlockType::Result(ValType::F64)),
            LocalGet(0),
            RefCastNonNull(double()),
            StructGet {
                struct_type_index: NUMBER,
                field_index: 0,
            },
            Else,
            LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Result(ValType::F64)),
            LocalGet(0), Call(b.names["bigint-double"]), Else,
            LocalGet(0), Call(b.names["ratio-test"]), If(BlockType::Result(ValType::F64)),
            LocalGet(0), Call(b.names["ratio-double"]), Else,
            LocalGet(0), Call(b.names["decimal-test"]), If(BlockType::Result(ValType::F64)),
            LocalGet(0), Call(b.names["decimal-double"]), Else,
            LocalGet(0), Call(long_unbox), F64ConvertI64S,
            End, End, End, End,
        ],
    );
    // A runtime count, index or code unit computed as an integral double.
    b.function(
        "long-box-f64",
        &[ValType::F64],
        &[VALUE],
        &[LocalGet(0), I64TruncSatF64S, Call(b.names["long-box"])],
    );
    b.function(
        "long-box-i32",
        &[ValType::I32],
        &[VALUE],
        &[LocalGet(0), I64ExtendI32S, Call(b.names["long-box"])],
    );
    b.function(
        "long-box-u32",
        &[ValType::I32],
        &[VALUE],
        &[LocalGet(0), I64ExtendI32U, Call(b.names["long-box"])],
    );
}

pub(super) fn both(test: HeapType) -> [Instruction<'static>; 5] {
    use Instruction::*;
    [
        LocalGet(0),
        RefTestNonNull(test),
        LocalGet(1),
        RefTestNonNull(test),
        I32And,
    ]
}
/// `[] -> [i32]`: whether locals 0 and 1 are both longs.
pub(in crate::runtime_abi) fn both_longs(b: &Builder) -> [Instruction<'static>; 5] {
    use Instruction::*;
    let test = b.names["long-test"];
    [LocalGet(0), Call(test), LocalGet(1), Call(test), I32And]
}
pub(in crate::runtime_abi) fn both_integers(b: &Builder) -> [Instruction<'static>; 5] {
    [Instruction::LocalGet(0), Instruction::Call(b.names["integer-test"]),
     Instruction::LocalGet(1), Instruction::Call(b.names["integer-test"]), Instruction::I32And]
}
pub(super) fn small_i64(local: u32) -> [Instruction<'static>; 4] {
    use Instruction::*;
    let [get, cast, untag] = small_i32(local);
    [get, cast, untag, I64ExtendI32S]
}

pub(super) fn small_i32(local: u32) -> [Instruction<'static>; 3] {
    use Instruction::*;
    [LocalGet(local), RefCastNonNull(i31()), I31GetS]
}

pub(super) fn boxed_i64(local: u32) -> [Instruction<'static>; 3] {
    use Instruction::*;
    [
        LocalGet(local),
        RefCastNonNull(long()),
        StructGet { struct_type_index: LONG, field_index: 0 },
    ]
}

/// Decode a long inline, trapping on any other value.
pub fn long_to_i64(local: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = vec![LocalGet(local), RefTestNonNull(i31()), If(BlockType::Result(ValType::I64))];
    code.extend(small_i64(local));
    code.push(Else);
    code.extend(boxed_i64(local));
    code.push(End);
    code
}

/// Finish boxing an i64 local after the range predicate is on the stack.
pub(super) fn box_i64(local: u32) -> [Instruction<'static>; 8] {
    use Instruction::*;
    [
        If(BlockType::Result(VALUE)),
        LocalGet(local), I32WrapI64, RefI31,
        Else, LocalGet(local), StructNew(LONG), End,
    ]
}

/// Finish boxing an i32 local after the range predicate is on the stack.
pub(super) fn box_i32(local: u32) -> [Instruction<'static>; 8] {
    use Instruction::*;
    [
        If(BlockType::Result(VALUE)),
        LocalGet(local), RefI31,
        Else, LocalGet(local), I64ExtendI32S, StructNew(LONG), End,
    ]
}

pub(super) fn fits_i31_i32() -> [Instruction<'static>; 4] {
    use Instruction::*;
    [I32Const((-I31_MIN) as i32), I32Add, I32Const(I31_SPAN as i32), I32LtU]
}

pub(super) fn box_hash(local: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    // For an i32, the shifted value fits if the wrapping sum is nonnegative.
    let mut code = vec![I32Const((-I31_MIN) as i32), I32Add, I32Const(0), I32GeS];
    code.extend(box_i32(local));
    code
}

/// `[] -> [f64]`: the number in `local` as a double; traps unless it is one.
pub fn number_to_f64(local: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    vec![
        LocalGet(local),
        RefTestNonNull(HeapType::Concrete(NUMBER)),
        If(BlockType::Result(ValType::F64)),
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(NUMBER)),
        StructGet {
            struct_type_index: NUMBER,
            field_index: 0,
        },
        Else,
        LocalGet(local),
        RefTestNonNull(i31()),
        If(BlockType::Result(ValType::F64)),
        LocalGet(local),
        RefCastNonNull(HeapType::I31),
        I31GetS,
        F64ConvertI32S,
        Else,
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(LONG)),
        StructGet {
            struct_type_index: LONG,
            field_index: 0,
        },
        F64ConvertI64S,
        End,
        End,
    ]
}
/// `[] -> [i32]`: whether a local holds a long.
pub fn long_test(local: u32) -> [Instruction<'static>; 5] {
    use Instruction::*;
    [
        LocalGet(local),
        RefTestNonNull(i31()),
        LocalGet(local),
        RefTestNonNull(long()),
        I32Or,
    ]
}
/// `[i64] -> [eqref]`: box a long using a scratch i64 local.
pub fn long_box_in(scratch: u32) -> Vec<Instruction<'static>> {
    let mut code = vec![Instruction::LocalTee(scratch)];
    code.extend(fits_i31());
    code.extend(box_i64(scratch));
    code
}
