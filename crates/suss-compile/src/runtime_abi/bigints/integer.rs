//! Integer carrier, low-bit conversions, and Clojure hasheq.
use super::*;

/// Integer category dispatch, low-bit conversions and Clojure hasheq.
/// The fourth field retains BigInteger's plain printing; arithmetic returns
/// BigInt. Both use the same exact integer category and magnitude storage.
pub(in crate::runtime_abi) fn integer_functions(b: &mut Builder) {
    let array = LIMBS_REF;
    b.function(
        "integer-test",
        &[VALUE],
        &[ValType::I32],
        &[
            LocalGet(0),
            Call(b.names["long-test"]),
            LocalGet(0),
            Call(b.names["bigint-test"]),
            I32Or,
        ],
    );
    let mut code = vec![
        LocalGet(0),
        Call(b.names["integer-test"]),
        I32Eqz,
        If(BlockType::Empty),
    ];
    code.extend(numeric::error(
        "bigint requires an integer operand",
        nominal::ERROR_GLOBAL,
    ));
    code.extend([
        End,
        LocalGet(0),
        Call(b.names["integer-bigint-base"]),
        LocalSet(0),
    ]);
    code.extend(field(0, Carrier));
    code.extend([If(BlockType::Empty)]);
    code.extend(field(0, Sign));
    code.extend(field(0, Limbs));
    code.extend(field(0, Used));
    code.extend([Call(b.names["bigint-new"]), Return, End, LocalGet(0)]);
    b.function("integer-bigint", &[VALUE], &[VALUE], &code);
    let mut code = vec![LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Empty)];
    code.extend(field(0, Carrier));
    code.extend([If(BlockType::Empty), LocalGet(0), Return, End, End,
        LocalGet(0), Call(b.names["integer-bigint"]), LocalSet(0)]);
    code.extend(field(0, Sign));
    code.extend(field(0, Limbs));
    code.extend(field(0, Used));
    code.extend([I32Const(1), StructNew(BIGINT)]);
    b.function("integer-biginteger", &[VALUE], &[VALUE], &code);
    b.function(
        "integer-compare",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[
            LocalGet(0),
            Call(b.names["integer-bigint"]),
            LocalGet(1),
            Call(b.names["integer-bigint"]),
            Call(b.names["bigint-compare"]),
        ],
    );
    let mut code = field(0, Limbs).to_vec();
    code.push(LocalSet(1));
    code.extend(field(0, Used));
    code.push(LocalSet(2));
    code.extend([
        LocalGet(2),
        If(BlockType::Empty),
        LocalGet(1),
        I32Const(0),
        ArrayGet(LIMBS),
        I64ExtendI32U,
        LocalSet(3),
        End,
        LocalGet(2),
        I32Const(1),
        I32GtU,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(1),
        I32Const(1),
        ArrayGet(LIMBS),
        I64ExtendI32U,
        I64Const(32),
        I64Shl,
        I64Or,
        LocalSet(3),
        End,
    ]);
    code.extend(field(0, Sign));
    code.extend([
        I32Const(0),
        I32LtS,
        If(BlockType::Result(ValType::I64)),
        I64Const(0),
        LocalGet(3),
        I64Sub,
        Else,
        LocalGet(3),
        End,
    ]);
    b.function_with_locals(
        "bigint-low-long",
        &[VALUE],
        &[ValType::I64],
        &[(1, array), (1, ValType::I32), (1, ValType::I64)],
        &code,
    );
    let mut code = field(0, Used).to_vec();
    code.extend([
        I32Const(2),
        I32GtU,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(0),
        Call(b.names["bigint-low-long"]),
        LocalSet(1),
    ]);
    code.extend(field(0, Sign));
    code.extend([
        I32Const(0),
        I32LtS,
        If(BlockType::Result(ValType::I32)),
        LocalGet(1),
        I64Const(0),
        I64LeS,
        Else,
        LocalGet(1),
        I64Const(0),
        I64GeS,
        End,
    ]);
    b.function_with_locals(
        "bigint-fits-long",
        &[VALUE],
        &[ValType::I32],
        &[(1, ValType::I64)],
        &code,
    );
    let mut unsigned = field(0, Sign).to_vec();
    unsigned.extend([I32Const(0), I32GeS]);
    unsigned.extend(field(0, Used));
    unsigned.extend([I32Const(2), I32LeU, I32And]);
    b.function("bigint-fits-u64", &[VALUE], &[ValType::I32], &unsigned);
    let mut code = vec![
        LocalGet(0),
        Call(b.names["bigint-fits-long"]),
        If(BlockType::Empty),
        LocalGet(0),
        Call(b.names["bigint-low-long"]),
        LocalSet(3),
    ];
    code.extend(longs::hash_long_in(3, 4));
    code.extend([Call(b.names["long-box-i32"]), Return, End]);
    let word_start = code.len();
    code.extend(field(0, Limbs));
    code.push(LocalSet(1));
    code.extend(field(0, Used));
    code.push(LocalSet(2));
    code.extend([
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
        I32Eqz,
        BrIf(1),
        LocalGet(2),
        I32Const(1),
        I32Sub,
        LocalSet(2),
        LocalGet(4),
        I32Const(31),
        I32Mul,
    ]);
    code.extend(limb(1, 2));
    code.extend([I32Add, LocalSet(4), Br(0), End, End, LocalGet(4)]);
    code.extend(field(0, Sign));
    code.extend([I32Mul, Call(b.names["long-box-i32"])]);
    b.function_with_locals("bigint-word-hash", &[VALUE], &[VALUE],
        &[(1, array), (1, ValType::I32), (1, ValType::I64), (1, ValType::I32)], &code[word_start..]);
    b.function_with_locals(
        "bigint-hash",
        &[VALUE],
        &[VALUE],
        &[
            (1, array),
            (1, ValType::I32),
            (1, ValType::I64),
            (1, ValType::I32),
        ],
        &code,
    );
}
