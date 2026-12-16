//! Decimal rendering, string append and exact long parsing.
use super::{representation::{long_to_i64, small_i32}, *};

/// `long-string`: a long's decimal digits as a new string.
pub(in crate::runtime_abi) fn string(b: &mut Builder) {
    use Instruction::*;
    // A u64 has at most 20 digits.
    const DIGITS: u32 = 20;
    // Locals: 1 the sign, 2 the unsigned magnitude still to write, 3 the digit
    // count, then 4.. the digits as code units, least significant first. The
    // string is built at its exact length with array.new_fixed (#388): no
    // zeroed scratch buffer and no copy, each a host call in wasmtime.
    let digit = |k: u32| 4 + k;
    let mut code = vec![
        LocalGet(0),
        I64Const(0),
        I64LtS,
        LocalTee(1),
        If(BlockType::Result(ValType::I64)),
        I64Const(0),
        LocalGet(0),
        I64Sub,
        Else,
        LocalGet(0),
        End,
        LocalSet(2),
    ];
    // Unrolled: digit k is written, then the loop stops once nothing remains.
    // One division per digit: the digit is the remainder, n - 10q (#388).
    let quotient = 4 + DIGITS;
    code.push(Block(BlockType::Empty));
    for k in 0..DIGITS {
        code.extend([
            LocalGet(2),
            LocalGet(2),
            I64Const(10),
            I64DivU,
            LocalTee(quotient),
            I64Const(10),
            I64Mul,
            I64Sub,
            I32WrapI64,
            I32Const(i32::from(b'0')),
            I32Add,
            LocalSet(digit(k)),
            I32Const(k as i32 + 1),
            LocalSet(3),
            LocalGet(quotient),
            LocalTee(2),
            I64Eqz,
            BrIf(0),
        ]);
    }
    code.push(End);
    // The digit count selects its builder with one br_table (#388): blocks
    // nest so that depth `count - 1` ends just before that count's builder.
    for _ in 0..DIGITS {
        code.push(Block(BlockType::Empty));
    }
    code.push(Block(BlockType::Empty));
    code.extend([LocalGet(3), I32Const(1), I32Sub]);
    code.push(BrTable(Cow::Owned((0..DIGITS).collect()), DIGITS));
    code.push(End);
    for count in 1..=DIGITS {
        for negative in [true, false] {
            if negative {
                code.extend([LocalGet(1), If(BlockType::Empty), I32Const(i32::from(b'-'))]);
            }
            code.extend((0..count).rev().map(|k| LocalGet(digit(k))));
            code.extend([
                ArrayNewFixed { array_type_index: STRING, array_size: count + u32::from(negative) },
                Return,
            ]);
            if negative {
                code.push(End);
            }
        }
        code.push(End);
    }
    code.push(Unreachable);
    let mut locals = vec![(1, ValType::I32), (1, ValType::I64), (1, ValType::I32)];
    locals.push((DIGITS, ValType::I32));
    locals.push((1, ValType::I64));
    b.function_with_locals("long-string", &[ValType::I64], &[VALUE], &locals, &code);
}

/// `string-append-long(s, n)` (#388): string `s` followed by the decimal
/// digits of long `n`, an i31 or a boxed long, in one new string, with no
/// intermediate digit string and one copy.
pub(in crate::runtime_abi) fn append(b: &mut Builder) {
    use Instruction::*;
    const DIGITS: u32 = 20;
    // Locals: 2 the sign, 3 the magnitude still to write, 4 the digit count,
    // 5 the quotient, 6 the prefix length, 7 the result, 8 the first digit's
    // index, then 9.. the digits as code units, least significant first.
    let digit = |k: u32| 9 + k;
    let string_ref = ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(STRING) });
    let mut code = long_to_i64(1);
    code.extend([
        LocalTee(3), I64Const(0), I64LtS, LocalTee(2),
        If(BlockType::Empty), I64Const(0), LocalGet(3), I64Sub, LocalSet(3), End,
        Block(BlockType::Empty),
    ]);
    for k in 0..DIGITS {
        code.extend([
            LocalGet(3), LocalGet(3), I64Const(10), I64DivU, LocalTee(5), I64Const(10), I64Mul, I64Sub,
            I32WrapI64, I32Const(i32::from(b'0')), I32Add, LocalSet(digit(k)),
            I32Const(k as i32 + 1), LocalSet(4),
            LocalGet(5), LocalTee(3), I64Eqz, BrIf(0),
        ]);
    }
    code.extend([
        End,
        LocalGet(0), RefCastNonNull(HeapType::Concrete(STRING)), ArrayLen, LocalTee(6),
        LocalGet(2), I32Add, LocalTee(8), LocalGet(4), I32Add, ArrayNewDefault(STRING), LocalSet(7),
        LocalGet(6), If(BlockType::Empty),
        LocalGet(7), I32Const(0), LocalGet(0), RefCastNonNull(HeapType::Concrete(STRING)), I32Const(0), LocalGet(6),
        ArrayCopy { array_type_index_dst: STRING, array_type_index_src: STRING },
        End,
        LocalGet(2), If(BlockType::Empty),
        LocalGet(7), LocalGet(6), I32Const(i32::from(b'-')), ArraySet(STRING),
        End,
    ]);
    // Digit k goes at first + count - 1 - k, for each k below the count.
    for k in 0..DIGITS {
        code.extend([
            LocalGet(4), I32Const(k as i32), I32GtU, If(BlockType::Empty),
            LocalGet(7), LocalGet(8), LocalGet(4), I32Add, I32Const(k as i32 + 1), I32Sub, LocalGet(digit(k)), ArraySet(STRING),
            End,
        ]);
    }
    code.push(LocalGet(7));
    let mut locals = vec![(1, ValType::I32), (1, ValType::I64), (1, ValType::I32), (1, ValType::I64), (1, ValType::I32), (1, string_ref), (1, ValType::I32)];
    locals.push((DIGITS, ValType::I32));
    b.function_with_locals("string-append-long", &[VALUE, VALUE], &[VALUE], &locals, &code);
}

/// Clojure's `quot`, `rem`, `abs`, `unchecked-*` and the `long?` and
/// `double?` tests. Numeric operations also check their own operands so direct
/// source inlining preserves language errors rather than trapping on a cast.
/// `number-parse-long`: the digits `s[from, to)` in `|base|` as a long,
/// negated when `base` is negative; nil when they overflow the long range,
/// which Clojure reads as a BigInt, and false for a digit not in the base.
/// Exact, unlike parsing through a double.
pub(in crate::runtime_abi) fn parse(b: &mut Builder) {
    use Instruction::*;
    // Locals: 4 index, 5 end, 6 base, 7 negative, 8 limit, 9 magnitude,
    // 10 digit, 11 overflowed, 12 unit, 13 letter.
    let mut code = small_i32(1).to_vec();
    code.push(LocalSet(4));
    code.extend(small_i32(2));
    code.push(LocalSet(5));
    code.extend(small_i32(3));
    code.extend([
        I64ExtendI32S,
        LocalTee(6),
        I64Const(0),
        I64LtS,
        LocalTee(7),
        If(BlockType::Empty),
        I64Const(0),
        LocalGet(6),
        I64Sub,
        LocalSet(6),
        End,
        // 2^63 - 1, or 2^63 for a negative literal, compared unsigned.
        I64Const(i64::MAX),
        LocalGet(7),
        I64ExtendI32U,
        I64Add,
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
        LocalGet(5),
        I32GeS,
        BrIf(1),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        LocalGet(4),
        ArrayGetU(STRING),
        LocalTee(12),
        I32Const(48),
        I32Sub,
        I32Const(10),
        I32LtU,
        If(BlockType::Result(ValType::I32)),
        LocalGet(12),
        I32Const(48),
        I32Sub,
        Else,
        // A letter's value, either case; anything else is never a digit.
        LocalGet(12),
        I32Const(32),
        I32Or,
        I32Const(97),
        I32Sub,
        LocalTee(13),
        I32Const(26),
        I32LtU,
        If(BlockType::Result(ValType::I32)),
        LocalGet(13),
        I32Const(10),
        I32Add,
        Else,
        I32Const(99),
        End,
        End,
        I64ExtendI32U,
        LocalTee(10),
        LocalGet(6),
        I64GeU,
        If(BlockType::Empty),
        sentinel_value(FALSE),
        Return,
        End,
        // Once overflowed, keep checking the remaining digits only.
        LocalGet(11),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(9),
        LocalGet(8),
        LocalGet(10),
        I64Sub,
        LocalGet(6),
        I64DivU,
        I64GtU,
        If(BlockType::Empty),
        I32Const(1),
        LocalSet(11),
        Else,
        LocalGet(9),
        LocalGet(6),
        I64Mul,
        LocalGet(10),
        I64Add,
        LocalSet(9),
        End,
        End,
        LocalGet(4),
        I32Const(1),
        I32Add,
        LocalSet(4),
        Br(0),
        End,
        End,
        LocalGet(11),
        If(BlockType::Empty),
        sentinel_value(NIL),
        Return,
        End,
        LocalGet(7),
        If(BlockType::Result(ValType::I64)),
        I64Const(0),
        LocalGet(9),
        I64Sub,
        Else,
        LocalGet(9),
        End,
        Call(b.names["long-box"]),
    ]);
    b.function_with_locals(
        "number-parse-long",
        &[VALUE, VALUE, VALUE, VALUE],
        &[VALUE],
        &[
            (2, ValType::I32),
            (1, ValType::I64),
            (1, ValType::I32),
            (3, ValType::I64),
            (3, ValType::I32),
        ],
        &code,
    );
}
