//! Binary magnitude division and quotient/remainder signs.
use super::*;

/// Original binary magnitude division. Remainder scratch and quotient limbs
/// stay private until the final normalized values are published. This GC
/// reference kernel establishes exact semantics before the numeric-helper port.
pub(in crate::runtime_abi) fn division(b: &mut Builder) {
    let array = LIMBS_REF;
    // 2 a, 3 b, 4 quotient, 5 remainder; 6 la, 7 lb, 8 bit, 9 word,
    // 10 comparison, 11 x, 12 y; 13 carry/borrow, 14 digit.
    let mut code = Vec::new();
    load_fields(&mut code, &[(0, 2, Limbs), (1, 3, Limbs), (0, 6, Used), (1, 7, Used)]);
    code.extend([LocalGet(7), I32Eqz, If(BlockType::Empty)]);
    code.extend(numeric::error("Divide by zero", nominal::ERROR_GLOBAL));
    code.extend([
        End,
        LocalGet(6),
        ArrayNewDefault(LIMBS),
        LocalSet(4),
        LocalGet(7),
        I32Const(1),
        I32Add,
        ArrayNewDefault(LIMBS),
        LocalSet(5),
        LocalGet(6),
        I32Const(32),
        I32Mul,
        I32Const(1),
        I32Sub,
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(8),
        I32Const(0),
        I32LtS,
        BrIf(1),
        // Carry starts with the next dividend bit.
        LocalGet(2),
        LocalGet(8),
        I32Const(5),
        I32ShrU,
        ArrayGet(LIMBS),
        LocalGet(8),
        I32Const(31),
        I32And,
        I32ShrU,
        I32Const(1),
        I32And,
        I64ExtendI32U,
        LocalSet(13),
        I32Const(0),
        LocalSet(9),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(9),
        LocalGet(7),
        I32GtU,
        BrIf(1),
    ]);
    code.extend(limb(5, 9));
    code.extend([
        I64ExtendI32U,
        I64Const(1),
        I64Shl,
        LocalGet(13),
        I64Or,
        LocalSet(14),
        LocalGet(5),
        LocalGet(9),
        LocalGet(14),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(14),
        I64Const(32),
        I64ShrU,
        LocalSet(13),
        LocalGet(9),
        I32Const(1),
        I32Add,
        LocalSet(9),
        Br(0),
        End,
        End,
        // Compare fixed-width remainder scratch with the divisor, high first.
        I32Const(0),
        LocalSet(10),
        LocalGet(7),
        I32Const(1),
        I32Add,
        LocalSet(9),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(9),
        I32Eqz,
        BrIf(1),
        LocalGet(9),
        I32Const(1),
        I32Sub,
        LocalSet(9),
    ]);
    code.extend(limb(5, 9));
    code.extend([
        LocalSet(11),
        LocalGet(9),
        LocalGet(7),
        I32LtU,
        If(BlockType::Result(ValType::I32)),
    ]);
    code.extend(limb(3, 9));
    code.extend([
        Else,
        I32Const(0),
        End,
        LocalSet(12),
        LocalGet(11),
        LocalGet(12),
        I32Ne,
        If(BlockType::Empty),
        LocalGet(11),
        LocalGet(12),
        I32GtU,
        If(BlockType::Result(ValType::I32)),
        I32Const(1),
        Else,
        I32Const(-1),
        End,
        LocalSet(10),
        Br(2),
        End,
        Br(0),
        End,
        End,
        LocalGet(10),
        I32Const(0),
        I32GeS,
        If(BlockType::Empty),
        // R >= B: subtract once, then set this quotient bit.
        I64Const(0),
        LocalSet(13),
        I32Const(0),
        LocalSet(9),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(9),
        LocalGet(7),
        I32GtU,
        BrIf(1),
    ]);
    code.extend(limb(5, 9));
    code.extend([
        I64ExtendI32U,
        LocalGet(13),
        I64Sub,
        LocalGet(9),
        LocalGet(7),
        I32LtU,
        If(BlockType::Result(ValType::I64)),
    ]);
    code.extend(limb(3, 9));
    code.extend([
        I64ExtendI32U,
        Else,
        I64Const(0),
        End,
        I64Sub,
        LocalSet(14),
        LocalGet(5),
        LocalGet(9),
        LocalGet(14),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(14),
        I64Const(0),
        I64LtS,
        I64ExtendI32U,
        LocalSet(13),
        LocalGet(9),
        I32Const(1),
        I32Add,
        LocalSet(9),
        Br(0),
        End,
        End,
        LocalGet(8),
        I32Const(5),
        I32ShrU,
        LocalSet(9),
        LocalGet(4),
        LocalGet(9),
    ]);
    code.extend(limb(4, 9));
    code.extend([
        I32Const(1),
        LocalGet(8),
        I32Const(31),
        I32And,
        I32Shl,
        I32Or,
        ArraySet(LIMBS),
        End,
        LocalGet(8),
        I32Const(1),
        I32Sub,
        LocalSet(8),
        Br(0),
        End,
        End,
    ]);
    code.extend(field(0, Sign));
    code.extend(field(1, Sign));
    code.extend([
        I32Mul,
        LocalGet(4),
        LocalGet(6),
        Call(b.names["bigint-new"]),
    ]);
    code.extend(field(0, Sign));
    code.extend([
        LocalGet(5),
        LocalGet(7),
        I32Const(1),
        I32Add,
        Call(b.names["bigint-new"]),
    ]);
    let divrem = b.function_with_locals(
        "bigint-divrem",
        &[VALUE, VALUE],
        &[VALUE, VALUE],
        &[(4, array), (7, ValType::I32), (2, ValType::I64)],
        &code,
    );
    b.function(
        "bigint-quot",
        &[VALUE, VALUE],
        &[VALUE],
        &[LocalGet(0), LocalGet(1), Call(divrem), Drop],
    );
    b.function_with_locals(
        "bigint-rem",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &[
            LocalGet(0),
            LocalGet(1),
            Call(divrem),
            LocalSet(2),
            Drop,
            LocalGet(2),
        ],
    );
}
