//! Specialized arithmetic and comparisons for known long representations.
use super::{representation::*, *};

/// The 32-bit form of a signed 64-bit relation, for two i31 operands.
fn small_relation(exact: &Instruction<'static>) -> Instruction<'static> {
    use Instruction::*;
    match exact {
        I64LtS => I32LtS,
        I64LeS => I32LeS,
        I64GtS => I32GtS,
        I64GeS => I32GeS,
        I64Eq => I32Eq,
        _ => unreachable!("signed long relation"),
    }
}
/// Return the relation's boolean at once when locals 0 and 1 are both i31
/// longs, before any type dispatch.
pub(in crate::runtime_abi) fn small_relation_fast_path(exact: &Instruction<'static>) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = both(i31()).to_vec();
    code.push(If(BlockType::Empty));
    code.extend(small_i32(0));
    code.extend(small_i32(1));
    code.push(small_relation(exact));
    code.extend(boolean());
    code.extend([Return, End]);
    code
}
/// Return `+`, `-` or `*` of locals 0 and 1 inline when both are i31
/// longs, which can't overflow a long: an i31 when the result fits, else a
/// boxed long. `small` is an i32 local and `wide` an i64 local.
pub(in crate::runtime_abi) fn small_arithmetic_fast_path(
    operation: &Instruction<'static>,
    small: u32,
    wide: u32,
) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = both(i31()).to_vec();
    code.push(If(BlockType::Empty));
    match operation {
        // Two 31-bit operands add or subtract within 32 bits.
        I64Add | I64Sub => {
            code.extend(small_i32(0));
            code.extend(small_i32(1));
            code.extend([
                if matches!(operation, I64Add) { I32Add } else { I32Sub },
                LocalTee(small),
            ]);
            code.extend(fits_i31_i32());
            code.extend(box_i32(small));
        }
        I64Mul => {
            code.extend(small_i32(0));
            code.push(I64ExtendI32S);
            code.extend(small_i32(1));
            code.extend([I64ExtendI32S, I64Mul, LocalTee(wide)]);
            code.extend(fits_i31());
            code.extend(box_i64(wide));
        }
        _ => unreachable!("small long arithmetic"),
    }
    code.extend([Return, End]);
    code
}
/// Call `callee` on locals 0 and 1 at once when both are i31 longs, before
/// any type dispatch.
pub(in crate::runtime_abi) fn small_call_fast_path(callee: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = both(i31()).to_vec();
    code.extend([If(BlockType::Empty), LocalGet(0), LocalGet(1), Call(callee), Return, End]);
    code
}

/// `[] -> [i32]`: a numeric relation of locals 0 and 1, which are numbers:
/// exact between two longs, and between doubles otherwise.
pub(in crate::runtime_abi) fn relation(
    b: &Builder,
    exact: Instruction<'static>,
    floating: Instruction<'static>,
) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let unbox = b.names["long-unbox"];
    let number = b.names["number-unbox"];
    let mut code = both(i31()).to_vec();
    code.push(If(BlockType::Result(ValType::I32)));
    code.extend(small_i32(0));
    code.extend(small_i32(1));
    code.extend([small_relation(&exact), Else]);
    code.extend(both_longs(b));
    code.extend([
        If(BlockType::Result(ValType::I32)),
        LocalGet(0),
        Call(unbox),
        LocalGet(1),
        Call(unbox),
        exact.clone(),
        Else,
    ]);
    code.extend(both_integers(b));
    code.extend([
        If(BlockType::Result(ValType::I32)), LocalGet(0), LocalGet(1), Call(b.names["integer-compare"]),
        I32Const(0), small_relation(&exact), Else,
    ]);
    code.extend(decimals::pair(b));
    code.extend([If(BlockType::Result(ValType::I32)), LocalGet(0), LocalGet(1),
        Call(b.names["decimal-compare"]), I32Const(0), small_relation(&exact), Else]);
    code.extend(ratios::pair(b));
    code.extend([If(BlockType::Result(ValType::I32)), LocalGet(0), LocalGet(1), Call(b.names["fraction-compare"]),
        I32Const(0), small_relation(&exact), Else,
        LocalGet(0), Call(number), LocalGet(1), Call(number), floating,
        End, End, End, End, End,
    ]);
    code
}

/// Sets i64 local `raw` to parameter `local`'s long, an i31 or a boxed long,
/// or branches out of the enclosing block for anything else (#385).
fn long_operand(code: &mut Vec<Instruction<'static>>, local: u32, raw: u32) {
    use Instruction::*;
    code.extend([LocalGet(local), RefTestNonNull(i31()), If(BlockType::Result(ValType::I64))]);
    code.extend(small_i64(local));
    code.extend([Else, LocalGet(local), RefTestNonNull(long()), I32Eqz, BrIf(1)]);
    code.extend(boxed_i64(local));
    code.extend([End, LocalSet(raw)]);
}
/// Two longs (i31 or boxed) added or subtracted as i64s, returning the boxed
/// result (#385). Overflow, or any other operand, falls through to the
/// polymorphic path, which converts or throws as before. `x`, `y` and `r` are
/// i64 locals.
pub(in crate::runtime_abi) fn long_arithmetic_fast_path(add: bool, x: u32, y: u32, r: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = vec![Block(BlockType::Empty)];
    long_operand(&mut code, 0, x);
    long_operand(&mut code, 1, y);
    if add {
        code.extend([LocalGet(x), LocalGet(y), I64Add, LocalTee(r), LocalGet(x), I64Xor,
            LocalGet(y), LocalGet(r), I64Xor, I64And, I64Const(0), I64LtS]);
    } else {
        // Boxed Numbers.minus negates the right long before addition. MIN
        // must take that path even when the mathematical difference fits.
        code.extend([LocalGet(y), I64Const(i64::MIN), I64Eq, BrIf(0)]);
        code.extend([LocalGet(x), LocalGet(y), I64Sub, LocalTee(r), LocalGet(x), LocalGet(y), I64Xor,
            LocalGet(x), LocalGet(r), I64Xor, I64And, I64Const(0), I64LtS]);
    }
    code.extend([BrIf(0), LocalGet(r)]);
    code.extend(fits_i31());
    code.extend(box_i64(r));
    code.extend([Return, End]);
    code
}
/// Two longs (i31 or boxed) compared as i64s, returning the boolean (#385);
/// anything else falls through. `x` and `y` are i64 locals.
pub(in crate::runtime_abi) fn long_relation_fast_path(exact: &Instruction<'static>, x: u32, y: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = vec![Block(BlockType::Empty)];
    long_operand(&mut code, 0, x);
    long_operand(&mut code, 1, y);
    code.extend([LocalGet(x), LocalGet(y), exact.clone()]);
    code.extend(boolean());
    code.extend([Return, End]);
    code
}
