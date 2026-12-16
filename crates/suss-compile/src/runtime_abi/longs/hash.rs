//! Murmur3 Clojure hasheq for strings and numbers.
use super::{arithmetic::throw, representation::*, *};

/// `string-hash(s)` (#409): `hash` of string `s`, Murmur3's `hashInt` of
/// its Java `hashCode`, boxed: ClojureScript's `(m3-hash-int
/// (hash-string* s))`. hash-string* wraps to int32 only at its next imul, but
/// m3-hash-int converts its operand with ToInt32 first, and the unwrapped sum
/// is below 2^32, so its zero test agrees too. Locals: 1 the string, 2 its
/// length, 3 the index, 4 the hash.
pub(in crate::runtime_abi) fn string_hash(b: &mut Builder) {
    use Instruction::*;
    let typed_string = ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(STRING) });
    let mut code = vec![
        LocalGet(0), RefCastNonNull(HeapType::Concrete(STRING)), LocalTee(1), ArrayLen, LocalSet(2),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(3), LocalGet(2), I32GeU, BrIf(1),
        LocalGet(4), I32Const(31), I32Mul, LocalGet(1), LocalGet(3), ArrayGetU(STRING), I32Add, LocalSet(4),
        LocalGet(3), I32Const(1), I32Add, LocalSet(3), Br(0),
        End, End,
        // m3-hash-int: zero hashes as zero.
        LocalGet(4), If(BlockType::Empty),
        LocalGet(4),
    ];
    code.extend(mix_k1());
    // mixH1 with seed 0: the hash local starts at 0.
    code.extend([I32Const(0), LocalSet(4)]);
    code.extend(mix_h1(4));
    code.extend([
        // fmix(h1, 4)
        LocalGet(4), I32Const(4), I32Xor, LocalTee(4),
        LocalGet(4), I32Const(16), I32ShrU, I32Xor,
        I32Const(0x85ebca6b_u32 as i32), I32Mul, LocalTee(4),
        LocalGet(4), I32Const(13), I32ShrU, I32Xor,
        I32Const(0xc2b2ae35_u32 as i32), I32Mul, LocalTee(4),
        LocalGet(4), I32Const(16), I32ShrU, I32Xor,
        LocalSet(4),
        End,
        LocalGet(4),
    ]);
    code.extend(box_hash(4));
    b.function_with_locals("string-hash", &[VALUE], &[VALUE], &[(1, typed_string), (3, ValType::I32)], &code);
}

/// Murmur3 x86_32 over unencoded UTF-16 code units, with seed zero. This is the
/// same pair/odd-tail/fmix algorithm as core's source m3-hash-unencoded-chars;
/// direct i32 operations avoid boxed arithmetic while hashing namespace keys.
pub(in crate::runtime_abi) fn hash_unencoded_chars(b: &mut Builder) {
    use Instruction::*;
    let typed_string = ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(STRING) });
    let mut code = vec![
        LocalGet(0), RefTestNonNull(HeapType::Concrete(STRING)), I32Eqz, If(BlockType::Empty),
    ];
    code.extend(numeric::error("Murmur3 character hashing requires a string", 3));
    code.extend([
        End, LocalGet(0), RefCastNonNull(HeapType::Concrete(STRING)), LocalTee(1), ArrayLen, LocalSet(2),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(3), I32Const(1), I32Add, LocalGet(2), I32GeU, BrIf(1),
        LocalGet(1), LocalGet(3), ArrayGetU(STRING),
        LocalGet(1), LocalGet(3), I32Const(1), I32Add, ArrayGetU(STRING),
        I32Const(16), I32Shl, I32Or,
    ]);
    code.extend(mix_k1());
    code.extend(mix_h1(4));
    code.extend([
        LocalGet(3), I32Const(2), I32Add, LocalSet(3), Br(0), End, End,
        LocalGet(3), LocalGet(2), I32LtU, If(BlockType::Empty),
        LocalGet(4), LocalGet(1), LocalGet(3), ArrayGetU(STRING),
    ]);
    code.extend(mix_k1());
    code.extend([
        I32Xor, LocalSet(4), End,
        // fmix(h1, 2 * UTF-16 length), including the empty string.
        LocalGet(4), LocalGet(2), I32Const(2), I32Mul, I32Xor, LocalTee(4),
        LocalGet(4), I32Const(16), I32ShrU, I32Xor,
        I32Const(0x85ebca6b_u32 as i32), I32Mul, LocalTee(4),
        LocalGet(4), I32Const(13), I32ShrU, I32Xor,
        I32Const(0xc2b2ae35_u32 as i32), I32Mul, LocalTee(4),
        LocalGet(4), I32Const(16), I32ShrU, I32Xor, LocalSet(4),
        LocalGet(4),
    ]);
    code.extend(box_hash(4));
    b.function_with_locals("hash-unencoded-chars", &[VALUE], &[VALUE],
        &[(1, typed_string), (3, ValType::I32)], &code);
}

/// Murmur3's `mixK1` of the i32 on the stack.
fn mix_k1() -> [Instruction<'static>; 6] {
    use Instruction::*;
    [
        I32Const(0xcc9e2d51_u32 as i32),
        I32Mul,
        I32Const(15),
        I32Rotl,
        I32Const(0x1b873593),
        I32Mul,
    ]
}
/// Murmur3's `mixH1` of the hash in local `h` and the k1 on the stack.
fn mix_h1(h: u32) -> [Instruction<'static>; 9] {
    use Instruction::*;
    [
        LocalGet(h),
        I32Xor,
        I32Const(13),
        I32Rotl,
        I32Const(5),
        I32Mul,
        I32Const(0xe6546b64_u32 as i32),
        I32Add,
        LocalSet(h),
    ]
}

/// Murmur3's `hashLong` of the raw long in local `long`, as an i32 on the
/// stack, with `h` as the hash's scratch i32 local: what `number-hash`
/// computes for a long, for inline use on an unboxed long (#387).
pub(crate) fn hash_long_in(long: u32, h: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = vec![
        LocalGet(long),
        I64Eqz,
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
        Else,
        I32Const(0),
        LocalSet(h),
        LocalGet(long),
        I32WrapI64,
    ];
    code.extend(mix_k1());
    code.extend(mix_h1(h));
    code.extend([LocalGet(long), I64Const(32), I64ShrU, I32WrapI64]);
    code.extend(mix_k1());
    code.extend(mix_h1(h));
    code.extend([
        // fmix(h1, 8)
        LocalGet(h),
        I32Const(8),
        I32Xor,
        LocalTee(h),
        LocalGet(h),
        I32Const(16),
        I32ShrU,
        I32Xor,
        I32Const(0x85ebca6b_u32 as i32),
        I32Mul,
        LocalTee(h),
        LocalGet(h),
        I32Const(13),
        I32ShrU,
        I32Xor,
        I32Const(0xc2b2ae35_u32 as i32),
        I32Mul,
        LocalTee(h),
        LocalGet(h),
        I32Const(16),
        I32ShrU,
        I32Xor,
        End,
    ]);
    code
}

/// `number-hash`: Clojure's `hasheq` of a number. A long hashes as Murmur3's
/// `hashLong`; a double as `Double.hashCode`, with NaN's canonical bits and
/// -0.0 hashing as 0.0 does, as `Numbers.hasheq` makes it.
pub(in crate::runtime_abi) fn hash(b: &mut Builder) {
    use Instruction::*;
    // Local 1 is the long or the double's bits, local 2 the hash. A long, an
    // i31 or a boxed one, is read inline, with no long-test or long-unbox
    // call (#387).
    let mut code = vec![LocalGet(0), Call(b.names["decimal-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["decimal-hash"]), Return, End,
        LocalGet(0), Call(b.names["ratio-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["ratio-hash"]), Return, End,
        LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Empty),
        LocalGet(0), Call(b.names["bigint-hash"]), Return, End,
        LocalGet(0),
        RefTestNonNull(i31()),
        LocalGet(0),
        RefTestNonNull(long()),
        I32Or,
        If(BlockType::Result(ValType::I32)),
    ];
    code.extend(long_to_i64(0));
    code.extend([
        LocalTee(1),
        I64Eqz,
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
        Else,
        I32Const(0),
        LocalSet(2),
        LocalGet(1),
        I32WrapI64,
    ]);
    code.extend(mix_k1());
    code.extend(mix_h1(2));
    code.extend([LocalGet(1), I64Const(32), I64ShrU, I32WrapI64]);
    code.extend(mix_k1());
    code.extend(mix_h1(2));
    code.extend([
        // fmix(h1, 8)
        LocalGet(2),
        I32Const(8),
        I32Xor,
        LocalTee(2),
        LocalGet(2),
        I32Const(16),
        I32ShrU,
        I32Xor,
        I32Const(0x85ebca6b_u32 as i32),
        I32Mul,
        LocalTee(2),
        LocalGet(2),
        I32Const(13),
        I32ShrU,
        I32Xor,
        I32Const(0xc2b2ae35_u32 as i32),
        I32Mul,
        LocalTee(2),
        LocalGet(2),
        I32Const(16),
        I32ShrU,
        I32Xor,
        End,
        Else,
        LocalGet(0),
        RefTestNonNull(double()),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    code.extend(throw("hash-number requires a number operand"));
    code.extend([
        End,
        LocalGet(0),
        RefCastNonNull(double()),
        StructGet { struct_type_index: NUMBER, field_index: 0 },
        LocalTee(3),
        LocalGet(3),
        F64Ne,
        If(BlockType::Result(ValType::I64)),
        I64Const(0x7ff8_0000_0000_0000),
        Else,
        // -0.0 + 0.0 is 0.0, so both zeros hash as 0.0's bits, 0.
        LocalGet(3),
        F64Const(0.0.into()),
        F64Add,
        I64ReinterpretF64,
        End,
        LocalTee(1),
        LocalGet(1),
        I64Const(32),
        I64ShrU,
        I64Xor,
        I32WrapI64,
        End,
        // The hash, boxed inline (#387): an i31 when it fits, else a long.
        LocalTee(2),
    ]);
    code.extend(box_hash(2));
    b.function_with_locals(
        "number-hash",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::I64), (1, ValType::I32), (1, ValType::F64)],
        &code,
    );
}
