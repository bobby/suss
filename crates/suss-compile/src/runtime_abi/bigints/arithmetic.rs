//! Signed comparison, magnitude addition and subtraction.
use super::*;

pub(in crate::runtime_abi) fn arithmetic(b: &mut Builder) {
    // A long or BigInt as a BigInt. Source type and physical raw-local facts
    // stay separate; this is only used by runtime integer dispatch.
    b.function(
        "integer-bigint-base",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            Call(b.names["bigint-test"]),
            If(BlockType::Result(VALUE)),
            LocalGet(0),
            Else,
            LocalGet(0),
            Call(b.names["long-unbox"]),
            Call(b.names["bigint-from-long"]),
            End,
        ],
    );
    // Unsigned magnitude comparison; both arrays are normalized by used length.
    let mut code = Vec::new();
    load_fields(&mut code, &[(0, 2, Limbs), (1, 3, Limbs), (0, 4, Used), (1, 5, Used)]);
    code.extend([
        LocalGet(4),
        LocalGet(5),
        I32Ne,
        If(BlockType::Empty),
        LocalGet(4),
        LocalGet(5),
        I32GtU,
        If(BlockType::Result(ValType::I32)),
        I32Const(1),
        Else,
        I32Const(-1),
        End,
        Return,
        End,
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
        I32Eqz,
        BrIf(1),
        LocalGet(4),
        I32Const(1),
        I32Sub,
        LocalSet(4),
    ]);
    code.extend(limb(2, 4));
    code.push(LocalSet(6));
    code.extend(limb(3, 4));
    code.push(LocalSet(7));
    code.extend([
        LocalGet(6),
        LocalGet(7),
        I32Ne,
        If(BlockType::Empty),
        LocalGet(6),
        LocalGet(7),
        I32GtU,
        If(BlockType::Result(ValType::I32)),
        I32Const(1),
        Else,
        I32Const(-1),
        End,
        Return,
        End,
        Br(0),
        End,
        End,
        I32Const(0),
    ]);
    let array = LIMBS_REF;
    b.function_with_locals(
        "bigint-magnitude-compare",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(2, array), (4, ValType::I32)],
        &code,
    );
    let mut code = Vec::new();
    code.extend(field(0, Sign));
    code.push(LocalSet(2));
    code.extend(field(1, Sign));
    code.push(LocalSet(3));
    code.extend([
        LocalGet(2),
        LocalGet(3),
        I32Ne,
        If(BlockType::Result(ValType::I32)),
        LocalGet(2),
        LocalGet(3),
        I32GtS,
        If(BlockType::Result(ValType::I32)),
        I32Const(1),
        Else,
        I32Const(-1),
        End,
        Else,
        LocalGet(0),
        LocalGet(1),
        Call(b.names["bigint-magnitude-compare"]),
        LocalGet(2),
        I32Mul,
        End,
    ]);
    b.function_with_locals(
        "bigint-compare",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(2, ValType::I32)],
        &code,
    );
    let mut negate = field(0, Sign).to_vec();
    negate.extend([I32Const(-1), I32Mul]);
    negate.extend(field(0, Limbs));
    negate.extend(field(0, Used));
    negate.push(Call(b.names["bigint-new"]));
    b.function("bigint-negate", &[VALUE], &[VALUE], &negate);
    // bigint-add: locals 2/3 signs, 4/5 arrays, 6/7 lengths, 8 result,
    // 9 index, 10 capacity, 11 carry/borrow, 12 digit, 13 temporary object.
    let mut code = Vec::new();
    load_fields(&mut code, &[
        (0, 2, Sign),
        (1, 3, Sign),
        (0, 4, Limbs),
        (1, 5, Limbs),
        (0, 6, Used),
        (1, 7, Used),
    ]);
    code.extend([
        LocalGet(2),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(1),
        Return,
        End,
        LocalGet(3),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        Return,
        End,
        LocalGet(2),
        LocalGet(3),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(6),
        LocalGet(7),
        LocalGet(6),
        LocalGet(7),
        I32GtU,
        Select,
        I32Const(1),
        I32Add,
        LocalTee(10),
        ArrayNewDefault(LIMBS),
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(9),
        LocalGet(10),
        I32GeU,
        BrIf(1),
        LocalGet(11),
        LocalGet(9),
        LocalGet(6),
        I32LtU,
        If(BlockType::Result(ValType::I64)),
    ]);
    code.extend(limb(4, 9));
    code.extend([
        I64ExtendI32U,
        Else,
        I64Const(0),
        End,
        I64Add,
        LocalGet(9),
        LocalGet(7),
        I32LtU,
        If(BlockType::Result(ValType::I64)),
    ]);
    code.extend(limb(5, 9));
    code.extend([
        I64ExtendI32U,
        Else,
        I64Const(0),
        End,
        I64Add,
        LocalSet(12),
        LocalGet(8),
        LocalGet(9),
        LocalGet(12),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(12),
        I64Const(32),
        I64ShrU,
        LocalSet(11),
        LocalGet(9),
        I32Const(1),
        I32Add,
        LocalSet(9),
        Br(0),
        End,
        End,
        LocalGet(2),
        LocalGet(8),
        LocalGet(10),
        Call(b.names["bigint-new"]),
        Return,
        End,
        // Opposite signs: put the larger magnitude on the left.
        LocalGet(0),
        LocalGet(1),
        Call(b.names["bigint-magnitude-compare"]),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
        LocalGet(0),
        LocalSet(13),
        LocalGet(1),
        LocalSet(0),
        LocalGet(13),
        LocalSet(1),
    ]);
    load_fields(&mut code, &[(0, 2, Sign), (0, 4, Limbs), (1, 5, Limbs), (0, 6, Used), (1, 7, Used)]);
    code.extend([
        End,
        LocalGet(6),
        ArrayNewDefault(LIMBS),
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(9),
        LocalGet(6),
        I32GeU,
        BrIf(1),
    ]);
    code.extend(limb(4, 9));
    code.extend([
        I64ExtendI32U,
        LocalGet(11),
        I64Sub,
        LocalGet(9),
        LocalGet(7),
        I32LtU,
        If(BlockType::Result(ValType::I64)),
    ]);
    code.extend(limb(5, 9));
    code.extend([
        I64ExtendI32U,
        Else,
        I64Const(0),
        End,
        I64Sub,
        LocalSet(12),
        LocalGet(8),
        LocalGet(9),
        LocalGet(12),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(12),
        I64Const(0),
        I64LtS,
        I64ExtendI32U,
        LocalSet(11),
        LocalGet(9),
        I32Const(1),
        I32Add,
        LocalSet(9),
        Br(0),
        End,
        End,
        LocalGet(2),
        LocalGet(8),
        LocalGet(6),
        Call(b.names["bigint-new"]),
    ]);
    b.function_with_locals(
        "bigint-add",
        &[VALUE, VALUE],
        &[VALUE],
        &[
            (2, ValType::I32),
            (2, array),
            (2, ValType::I32),
            (1, array),
            (2, ValType::I32),
            (2, ValType::I64),
            (1, VALUE),
        ],
        &code,
    );
    b.function(
        "bigint-subtract",
        &[VALUE, VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            LocalGet(1),
            Call(b.names["bigint-negate"]),
            Call(b.names["bigint-add"]),
        ],
    );
}
