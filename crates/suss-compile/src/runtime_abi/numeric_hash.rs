//! Original scalar binary64 byte adapters for retained hash-double.
//! No linear-memory buffers or JavaScript typed-array objects escape this slice.
use super::*;
pub(super) fn intrinsics(b: &mut Builder) {
    use Instruction::*;
    // Private hash adapters retain scalar coercion, but never invoke object
    // conversion hooks. Keep the existing nil/boolean/string corpus intact.
    let mut number = vec![
        LocalGet(0),
        Call(b.names["number-test"]),
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(STRING)),
        I32Or,
    ];
    for sentinel in [NIL, FALSE, TRUE, UNDEFINED] {
        number.extend([LocalGet(0), sentinel_value(sentinel), RefEq, I32Or]);
    }
    number.extend([I32Eqz, If(BlockType::Empty)]);
    nominal::error(&mut number);
    number.extend([End, LocalGet(0), Call(b.names["coerce-number"])]);
    let hash_number = b.function(
        "hash-scalar-number-value",
        &[VALUE],
        &[ValType::F64],
        &number,
    );
    // Original numeric milliseconds adapter for portable Date storage.
    // ECMAScript TimeClip: reject nonfinite/out-of-range, truncate, normalize zero.
    let mut time_clip = vec![
        LocalGet(0),
        Call(b.names["number-test"]),
        I32Eqz,
        If(BlockType::Empty),
    ];
    nominal::error(&mut time_clip);
    // A clipped time is a long count of milliseconds, or NaN.
    time_clip.extend([
        End,
        LocalGet(0),
        Call(b.names["number-unbox"]),
        LocalSet(1),
        LocalGet(1),
        F64Abs,
        F64Const(8640000000000000.0.into()),
        F64Le,
        If(BlockType::Result(VALUE)),
        LocalGet(1),
        Call(b.names["long-box-f64"]),
        Else,
        F64Const(f64::NAN.into()),
        Call(b.names["number-box"]),
        End,
    ]);
    b.function_with_locals(
        "primitive-f64-time-clip",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::F64)],
        &time_clip,
    );
    b.function(
        "primitive-f64-coerce",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            Call(b.names["coerce-number"]),
            Call(b.names["number-box"]),
        ],
    );
    for (name, offset) in [("primitive-f64-word0", 0), ("primitive-f64-word4", 32)] {
        let mut body = vec![
            LocalGet(0),
            Call(b.names["number-test"]),
            I32Eqz,
            If(BlockType::Empty),
        ];
        nominal::error(&mut body);
        body.extend([
            End,
            LocalGet(0),
            Call(b.names["number-unbox"]),
            I64ReinterpretF64,
            I64Const(offset),
            I64ShrU,
            I32WrapI64,
            LocalSet(1),
            // Float64Array stores little-endian bytes; DataView reads each
            // four-byte word as big-endian by default. Swap each word exactly.
            LocalGet(1),
            I32Const(0xff),
            I32And,
            I32Const(24),
            I32Shl,
            LocalGet(1),
            I32Const(0xff00),
            I32And,
            I32Const(8),
            I32Shl,
            I32Or,
            LocalGet(1),
            I32Const(8),
            I32ShrU,
            I32Const(0xff00),
            I32And,
            I32Or,
            LocalGet(1),
            I32Const(24),
            I32ShrU,
            I32Or,
            Call(b.names["long-box-i32"]),
        ]);
        b.function_with_locals(name, &[VALUE], &[VALUE], &[(1, ValType::I32)], &body);
    }
    b.function(
        "primitive-f64-ceil",
        &[VALUE],
        &[VALUE],
        &[
            // A long is already integral.
            LocalGet(0),
            Call(b.names["long-test"]),
            If(BlockType::Result(VALUE)),
            LocalGet(0),
            Else,
            LocalGet(0),
            Call(hash_number),
            F64Ceil,
            Call(b.names["number-box"]),
            End,
        ],
    );
    b.function(
        "primitive-f64-floor",
        &[VALUE],
        &[VALUE],
        &[
            // A long is already integral.
            LocalGet(0),
            Call(b.names["long-test"]),
            If(BlockType::Result(VALUE)),
            LocalGet(0),
            Else,
            LocalGet(0),
            Call(b.names["coerce-number"]),
            F64Floor,
            Call(b.names["number-box"]),
            End,
        ],
    );
    // Expose the two reinterpret operations without normalizing zero,
    // rounding a significand or losing a NaN payload to arithmetic.
    for (name, test, unbox, instruction, pack) in [
        ("primitive-f64-bits", "number-test", "number-unbox", I64ReinterpretF64, "long-box"),
        ("primitive-f64-from-bits", "long-test", "long-unbox", F64ReinterpretI64, "number-box"),
    ] {
        let mut body = vec![LocalGet(0), Call(b.names[test]), I32Eqz, If(BlockType::Empty)];
        nominal::error(&mut body);
        body.extend([End, LocalGet(0), Call(b.names[unbox]), instruction, Call(b.names[pack])]);
        b.function(name, &[VALUE], &[VALUE], &body);
    }
    // Each operation is one Wasm instruction over unboxed doubles.
    // clojure.math owns the public coercions and error behaviour.
    for (name, instruction) in [
        ("primitive-f64-sqrt", F64Sqrt),
        ("primitive-f64-nearest", F64Nearest),
    ] {
        b.function(
            name, &[VALUE], &[VALUE],
            &[LocalGet(0), Call(hash_number), instruction, Call(b.names["number-box"])],
        );
    }
    b.function(
        "primitive-f64-copy-sign",
        &[VALUE, VALUE],
        &[VALUE],
        &[
            LocalGet(0), Call(hash_number),
            LocalGet(1), Call(hash_number),
            F64Copysign, Call(b.names["number-box"]),
        ],
    );
    b.function(
        "primitive-f64-finite",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            Call(hash_number),
            F64Abs,
            F64Const(f64::INFINITY.into()),
            F64Lt,
            If(BlockType::Result(VALUE)), GlobalGet(TRUE_GLOBAL), Else, GlobalGet(FALSE_GLOBAL), End,
        ],
    );
    // Number.isSafeInteger performs no coercion. Other owned Value kinds
    // return false; finite integral Number values must fit +/- (2^53 - 1).
    b.function_with_locals(
        "primitive-f64-safe-integer",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::F64)],
        &[
            LocalGet(0),
            Call(b.names["number-test"]),
            If(BlockType::Result(VALUE)),
            LocalGet(0),
            Call(b.names["number-unbox"]),
            LocalSet(1),
            LocalGet(1),
            LocalGet(1),
            F64Trunc,
            F64Eq,
            LocalGet(1),
            F64Abs,
            F64Const(9007199254740991.0.into()),
            F64Le,
            I32And,
            If(BlockType::Result(VALUE)), GlobalGet(TRUE_GLOBAL), Else, GlobalGet(FALSE_GLOBAL), End,
            Else,
            sentinel_value(FALSE),
            End,
        ],
    );
    // Original binary64 remainder using exact binary long division. Scaling by
    // powers of two is exact; each subtraction satisfies Sterbenz's lemma.
    // At most 2098 exponent steps avoid rounded quotient/product cancellation.
    b.function_with_locals(
        "primitive-f64-remainder",
        &[VALUE, VALUE],
        &[VALUE],
        &[(7, ValType::F64)],
        &[
            // Two longs with a nonzero divisor have an exact long remainder,
            // with the dividend's sign as in JavaScript.
            LocalGet(0),
            Call(b.names["long-test"]),
            LocalGet(1),
            Call(b.names["long-test"]),
            I32And,
            If(BlockType::Empty),
            LocalGet(1),
            Call(b.names["long-unbox"]),
            I64Eqz,
            I32Eqz,
            If(BlockType::Empty),
            LocalGet(0),
            Call(b.names["long-unbox"]),
            LocalGet(1),
            Call(b.names["long-unbox"]),
            I64RemS,
            Call(b.names["long-box"]),
            Return,
            End,
            End,
            LocalGet(0),
            Call(b.names["coerce-number"]),
            LocalSet(2),
            LocalGet(1),
            Call(b.names["coerce-number"]),
            LocalSet(3),
            LocalGet(2),
            F64Abs,
            LocalSet(4),
            LocalGet(3),
            F64Abs,
            LocalSet(5),
            LocalGet(4),
            F64Const(f64::INFINITY.into()),
            F64Lt,
            I32Eqz,
            LocalGet(3),
            LocalGet(3),
            F64Ne,
            I32Or,
            LocalGet(5),
            F64Const(0.0.into()),
            F64Eq,
            I32Or,
            If(BlockType::Empty),
            F64Const(f64::NAN.into()),
            Call(b.names["number-box"]),
            Return,
            End,
            LocalGet(4),
            LocalGet(5),
            F64Lt,
            If(BlockType::Empty),
            LocalGet(2),
            Call(b.names["number-box"]),
            Return,
            End,
            LocalGet(5),
            LocalSet(6),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(6),
            F64Const(2.0.into()),
            F64Mul,
            LocalTee(7),
            LocalGet(4),
            F64Le,
            I32Eqz,
            BrIf(1),
            LocalGet(7),
            LocalSet(6),
            Br(0),
            End,
            End,
            LocalGet(4),
            LocalSet(8),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(8),
            LocalGet(6),
            F64Ge,
            If(BlockType::Empty),
            LocalGet(8),
            LocalGet(6),
            F64Sub,
            LocalSet(8),
            End,
            LocalGet(6),
            LocalGet(5),
            F64Eq,
            BrIf(1),
            LocalGet(6),
            F64Const(0.5.into()),
            F64Mul,
            LocalSet(6),
            Br(0),
            End,
            End,
            LocalGet(8),
            LocalGet(2),
            F64Copysign,
            Call(b.names["number-box"]),
        ],
    );
    // This private adapter is only for the integral safe-number branch of
    // retained hash. Exact i64 remainder avoids rounded division/subtraction.
    let mut body = Vec::new();
    for (input, slot) in [(0, 2), (1, 3)] {
        body.extend([
            LocalGet(input),
            Call(hash_number),
            LocalSet(slot),
            LocalGet(slot),
            LocalGet(slot),
            F64Trunc,
            F64Ne,
            LocalGet(slot),
            F64Abs,
            F64Const(9007199254740991.0.into()),
            F64Le,
            I32Eqz,
            I32Or,
            If(BlockType::Empty),
        ]);
        nominal::error(&mut body);
        body.push(End);
    }
    body.extend([
        LocalGet(3),
        F64Const(0.0.into()),
        F64Eq,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(2),
        I64TruncF64S,
        LocalGet(3),
        I64TruncF64S,
        I64RemS,
        Call(b.names["long-box"]),
    ]);
    b.function_with_locals(
        "primitive-safe-integer-remainder",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, ValType::F64)],
        &body,
    );
}
