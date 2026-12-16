//! GC schoolbook multiplication and the bounded linear-memory multiplier bridge.
use super::*;

pub(in crate::runtime_abi) fn multiplication(b: &mut Builder, helper: numeric::Info) {
    let array = LIMBS_REF;
    // Original schoolbook multiplication; every digit product plus existing
    // digit and carry fits exactly in u64. Inputs stay immutable.
    // Locals: 2/3 arrays, 4/5 lengths, 6 result, 7 i, 8 j, 9 carry,
    // 10 product, 11 row limb, 12 result index. Cache invariant GC reads.
    let mut code = Vec::new();
    load_fields(&mut code, &[(0, 2, Limbs), (1, 3, Limbs), (0, 4, Used), (1, 5, Used)]);
    // Match the measured short-outer-loop policy on either operand order.
    code.extend([
        LocalGet(4), LocalGet(5), I32GtU, If(BlockType::Empty),
        LocalGet(2), LocalGet(3), LocalSet(2), LocalSet(3),
        LocalGet(4), LocalGet(5), LocalSet(4), LocalSet(5), End,
    ]);
    code.extend([
        LocalGet(4),
        LocalGet(5),
        I32Add,
        ArrayNewDefault(LIMBS),
        LocalSet(6),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(7),
        LocalGet(4),
        I32GeU,
        BrIf(1),
        LocalGet(2), LocalGet(7), ArrayGet(LIMBS), I64ExtendI32U, LocalSet(11),
        I32Const(0),
        LocalSet(8),
        I64Const(0),
        LocalSet(9),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(8),
        LocalGet(5),
        I32GeU,
        BrIf(1),
    ]);
    code.extend([LocalGet(7), LocalGet(8), I32Add, LocalSet(12), LocalGet(11)]);
    code.extend(limb(3, 8));
    code.extend([
        I64ExtendI32U,
        I64Mul,
        LocalGet(9),
        I64Add,
        LocalGet(6),
        LocalGet(12),
        ArrayGet(LIMBS),
        I64ExtendI32U,
        I64Add,
        LocalSet(10),
        LocalGet(6),
        LocalGet(12),
        LocalGet(10),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(10),
        I64Const(32),
        I64ShrU,
        LocalSet(9),
        LocalGet(8),
        I32Const(1),
        I32Add,
        LocalSet(8),
        Br(0),
        End,
        End,
        LocalGet(6),
        LocalGet(7),
        LocalGet(5),
        I32Add,
        LocalGet(9),
        I32WrapI64,
        ArraySet(LIMBS),
        LocalGet(7),
        I32Const(1),
        I32Add,
        LocalSet(7),
        Br(0),
        End,
        End,
    ]);
    code.extend(field(0, Sign));
    code.extend(field(1, Sign));
    code.extend([
        I32Mul,
        LocalGet(6),
        LocalGet(4),
        LocalGet(5),
        I32Add,
        Call(b.names["bigint-new"]),
    ]);
    b.function_with_locals(
        "bigint-multiply-gc",
        &[VALUE, VALUE],
        &[VALUE],
        &[
            (2, array),
            (2, ValType::I32),
            (1, array),
            (2, ValType::I32),
            (3, ValType::I64),
            (1, ValType::I32),
        ],
        &code,
    );
    multiplication_bridge(b, helper);
}

/// Copy private magnitudes into bounded numeric scratch and copy the complete
/// product back into GC-owned storage. No linear-memory owner can escape, and
/// no guest call or callback occurs while scratch is live.
fn multiplication_bridge(b: &mut Builder, helper: numeric::Info) {
    let parameters = [VALUE, VALUE];
    let mut locals = builder::Locals::new(&parameters);
    let lhs = locals.alloc(LIMBS_REF);
    let rhs = locals.alloc(LIMBS_REF);
    let lhs_used = locals.alloc(ValType::I32);
    let rhs_used = locals.alloc(ValType::I32);
    let scratch = locals.alloc(ValType::I32);
    let rhs_ptr = locals.alloc(ValType::I32);
    let product_ptr = locals.alloc(ValType::I32);
    let capacity = locals.alloc(ValType::I32);
    let index = locals.alloc(ValType::I32);
    let product_used = locals.alloc(ValType::I32);
    let product = locals.alloc(LIMBS_REF);
    let word = MemArg { offset: 0, align: 2, memory_index: 0 };

    let mut code = Vec::new();
    load_fields(&mut code, &[
        (0, lhs, Limbs), (1, rhs, Limbs), (0, lhs_used, Used), (1, rhs_used, Used),
    ]);
    code.extend([
        // The two inputs and output need 8*(lhs_used+rhs_used) bytes.
        // Reserve the widened size before computing memory32 pointers.
        LocalGet(lhs_used), I64ExtendI32U, LocalGet(rhs_used), I64ExtendI32U, I64Add,
        I64Const(8), I64Mul, Call(b.names["numeric-reserve"]), LocalSet(scratch),
        LocalGet(lhs_used), LocalGet(rhs_used), I32Add, LocalSet(capacity),
        LocalGet(scratch), LocalGet(lhs_used), I32Const(4), I32Mul, I32Add, LocalSet(rhs_ptr),
        LocalGet(rhs_ptr), LocalGet(rhs_used), I32Const(4), I32Mul, I32Add, LocalSet(product_ptr),
    ]);
    for (input, length, pointer) in [(lhs, lhs_used, scratch), (rhs, rhs_used, rhs_ptr)] {
        copy_words(&mut code, index, length, |code| {
            code.extend([LocalGet(pointer), LocalGet(index), I32Const(4), I32Mul, I32Add]);
            code.extend(limb(input, index));
            code.push(I32Store(word));
        });
    }

    code.extend([
        I32Const(helper.stack_top), GlobalSet(helper.stack_global),
        LocalGet(scratch), LocalGet(lhs_used), LocalGet(rhs_ptr), LocalGet(rhs_used), LocalGet(product_ptr),
        Call(helper.multiply), LocalSet(product_used),
        LocalGet(capacity), ArrayNewDefault(LIMBS), LocalSet(product),
    ]);
    copy_words(&mut code, index, capacity, |code| {
        code.extend([
            LocalGet(product), LocalGet(index),
            LocalGet(product_ptr), LocalGet(index), I32Const(4), I32Mul, I32Add, I32Load(word),
            ArraySet(LIMBS),
        ]);
    });
    // All pointers stay local to this function. Only the GC product reaches
    // bigint-new, where the used count and sign are normalized before publication.
    code.extend(field(0, Sign));
    code.extend(field(1, Sign));
    code.extend([I32Mul, LocalGet(product), LocalGet(product_used), Call(b.names["bigint-new"])]);
    b.function_with_locals(
        "bigint-multiply-helper", &parameters, &[VALUE], &locals.groups, &code,
    );

    // Measured full-wrapper crossover: keep one-limb products in GC. Debit
    // one limb from each dimension for bridge copying, leaving small products
    // in GC until the remaining product area reaches eight.
    let mut code = field(0, Used).to_vec();
    code.push(LocalSet(2));
    code.extend(field(1, Used));
    code.extend([
        LocalSet(3),
        LocalGet(2), I32Const(2), I32GeU,
        LocalGet(3), I32Const(2), I32GeU, I32And,
        LocalGet(2), I64ExtendI32U, I64Const(1), I64Sub,
        LocalGet(3), I64ExtendI32U, I64Const(1), I64Sub, I64Mul,
        I64Const(8), I64GeU, I32And,
        If(BlockType::Result(VALUE)),
        LocalGet(0), LocalGet(1), Call(b.names["bigint-multiply-helper"]),
        Else,
        LocalGet(0), LocalGet(1), Call(b.names["bigint-multiply-gc"]),
        End,
    ]);
    b.function_with_locals(
        "bigint-multiply", &[VALUE, VALUE], &[VALUE],
        &[(2, ValType::I32)], &code,
    );
}

fn copy_words(
    code: &mut Vec<Instruction<'static>>,
    index: u32,
    length: u32,
    emit_word: impl FnOnce(&mut Vec<Instruction<'static>>),
) {
    use builder::Code;
    code.extend([I32Const(0), LocalSet(index)]);
    code.block(|code| code.loop_(|code| {
        code.extend([LocalGet(index), LocalGet(length), I32GeU, BrIf(1)]);
        emit_word(code);
        code.extend([LocalGet(index), I32Const(1), I32Add, LocalSet(index), Br(0)]);
    }));
}
