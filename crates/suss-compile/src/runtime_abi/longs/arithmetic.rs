//! Checked and promoting arithmetic, numeric dispatch and range counts.
use super::{representation::*, *};

pub(super) fn throw(message: &str) -> Vec<Instruction<'static>> {
    numeric::error(message, nominal::ERROR_GLOBAL)
}
/// Polymorphic `number-add`, `-subtract`, `-multiply`, `-divide` and
/// `-negate` on operands already known to be numbers. Two longs give a long
/// or throw "long overflow"; any double makes the result a double.
pub(in crate::runtime_abi) fn arithmetic(b: &mut Builder) {
    use Instruction::*;
    let boxed = b.names["long-box"];
    let unbox = b.names["long-unbox"];
    let number = b.names["number-unbox"];
    let locals = [(3, ValType::I64)];
    // x, y and r are locals 2, 3 and 4.
    let exact = |b: &Builder| {
        let mut code = both_longs(b).to_vec();
        code.extend([
            If(BlockType::Empty),
            LocalGet(0),
            Call(unbox),
            LocalSet(2),
            LocalGet(1),
            Call(unbox),
            LocalSet(3),
        ]);
        code
    };
    let floating = |operation: Instruction<'static>| {
        vec![
            LocalGet(0),
            Call(number),
            LocalGet(1),
            Call(number),
            operation,
            StructNew(NUMBER),
        ]
    };
    for (name, small_operation, operation, overflow) in [
        (
            "add",
            I64Add,
            F64Add,
            // Signs of both operands differ from the result's.
            vec![
                LocalGet(2),
                LocalGet(4),
                I64Xor,
                LocalGet(3),
                LocalGet(4),
                I64Xor,
                I64And,
                I64Const(0),
                I64LtS,
            ],
        ),
        (
            "subtract",
            I64Sub,
            F64Sub,
            vec![
                LocalGet(2),
                LocalGet(3),
                I64Xor,
                LocalGet(2),
                LocalGet(4),
                I64Xor,
                I64And,
                I64Const(0),
                I64LtS,
            ],
        ),
        (
            "multiply",
            I64Mul,
            F64Mul,
            // Division undoes an exact product; MIN * -1 is the one case where
            // that division itself would trap.
            vec![
                LocalGet(3),
                I64Const(-1),
                I64Eq,
                If(BlockType::Result(ValType::I32)),
                LocalGet(2),
                I64Const(i64::MIN),
                I64Eq,
                Else,
                LocalGet(3),
                I64Eqz,
                If(BlockType::Result(ValType::I32)),
                I32Const(0),
                Else,
                LocalGet(4),
                LocalGet(3),
                I64DivS,
                LocalGet(2),
                I64Ne,
                End,
                End,
            ],
        ),
    ] {
        // Two i31 operands can't overflow 64 bits, even multiplied.
        let mut code = both(i31()).to_vec();
        code.push(If(BlockType::Empty));
        code.extend(small_i64(0));
        code.extend(small_i64(1));
        code.extend([small_operation.clone(), Call(boxed), Return, End]);
        code.extend(exact(b));
        code.extend([LocalGet(2), LocalGet(3), small_operation, LocalSet(4)]);
        code.extend(overflow);
        code.push(If(BlockType::Empty));
        let mut promoting = code.clone();
        promoting.extend([LocalGet(2), Call(b.names["bigint-from-long"]), LocalGet(3), Call(b.names["bigint-from-long"]),
            Call(b.names[&format!("bigint-{name}")]), Return,
            End, LocalGet(4), Call(boxed), Return, End]);
        code.extend(throw("long overflow"));
        code.extend([End, LocalGet(4), Call(boxed), Return, End]);
        let tail = code.len();
        code.extend(decimals::pair(b));
        code.extend([If(BlockType::Empty),LocalGet(0),LocalGet(1),Call(b.names[&format!("decimal-{name}")]),Return,End]);
        code.extend(ratios::pair(b));
        code.extend([If(BlockType::Empty), LocalGet(0), LocalGet(1), Call(b.names[&format!("fraction-{name}")]), Return, End]);
        code.extend([
            LocalGet(0), Call(b.names["bigint-test"]), LocalGet(1), Call(b.names["bigint-test"]), I32Or,
            LocalGet(0), Call(b.names["double-test"]), LocalGet(1), Call(b.names["double-test"]), I32Or, I32Eqz, I32And,
            If(BlockType::Empty),
            LocalGet(0), Call(b.names["integer-bigint"]), LocalGet(1), Call(b.names["integer-bigint"]),
            Call(b.names[&format!("bigint-{name}")]), Return, End,
        ]);
        code.extend(floating(operation));
        promoting.extend_from_slice(&code[tail..]);
        let mut checked_promoting = Vec::new();
        numeric_operands::require_numbers(b, &mut checked_promoting,
            match name { "add" => "+'", "subtract" => "-'", "multiply" => "*'", _ => unreachable!() }, 2);
        checked_promoting.extend(promoting);
        let promoting = checked_promoting;
        let suffix = if name == "subtract" { "-primitive" } else { "" };
        b.function_with_locals(&format!("number-{name}{suffix}"), &[VALUE, VALUE], &[VALUE], &locals, &code);
        b.function_with_locals(&format!("number-promote-{name}{suffix}"), &[VALUE, VALUE], &[VALUE], &locals, &promoting);
    }
    // Two ordinary longs retain Long when exact. MIN operands use the
    // arbitrary-precision route, matching Clojure's LongOps division.
    let mut code = exact(b);
    code.extend([LocalGet(3), I64Eqz, If(BlockType::Empty)]);
    code.extend(throw("Divide by zero"));
    code.extend([End, LocalGet(2), I64Const(i64::MIN), I64Ne,
        LocalGet(3), I64Const(i64::MIN), I64Ne, I32And, If(BlockType::Empty),
        LocalGet(2), LocalGet(3), I64RemS, I64Eqz, If(BlockType::Empty),
        LocalGet(2), LocalGet(3), I64DivS, Call(boxed), Return, End, End, End]);
    code.extend(decimals::pair(b));
    code.extend([If(BlockType::Empty),LocalGet(0),LocalGet(1),Call(b.names["decimal-divide"]),Return,End,
        LocalGet(0), Call(b.names["double-test"]), LocalGet(1), Call(b.names["double-test"]), I32Or, I32Eqz,
        If(BlockType::Empty), LocalGet(0), LocalGet(1), Call(b.names["fraction-divide"]), Return, End]);
    code.extend(floating(F64Div));
    b.function_with_locals("number-divide", &[VALUE, VALUE], &[VALUE], &locals, &code);
    let mut code = vec![
        LocalGet(0),
        Call(b.names["long-test"]),
        If(BlockType::Empty),
        LocalGet(0),
        Call(unbox),
        LocalTee(1),
        I64Const(i64::MIN),
        I64Eq,
        If(BlockType::Empty),
    ];
    code.extend(throw("long overflow"));
    code.extend([
        End,
        I64Const(0),
        LocalGet(1),
        I64Sub,
        Call(boxed),
        Return,
        End,
        LocalGet(0), Call(b.names["decimal-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["decimal-negate"]), Return, End,
        LocalGet(0), Call(b.names["ratio-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["ratio-negate"]), Return, End,
        LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Empty),
        LocalGet(0), Call(b.names["bigint-negate"]), Return, End,
        LocalGet(0),
        Call(number),
        F64Neg,
        StructNew(NUMBER),
    ]);
    let mut promoting = vec![LocalGet(0), Call(b.names["long-test"]), If(BlockType::Empty),
        LocalGet(0), Call(unbox), I64Const(i64::MIN), I64Eq, If(BlockType::Empty),
        LocalGet(0), Call(unbox), Call(b.names["bigint-from-long"]), Call(b.names["bigint-negate"]), Return, End, End];
    b.function_with_locals("number-negate", &[VALUE], &[VALUE], &[(1, ValType::I64)], &code);
    promoting.extend([LocalGet(0), Call(b.names["number-negate"])]);
    let mut checked_promoting = Vec::new();
    numeric_operands::require_numbers(b, &mut checked_promoting, "-'", 1);
    checked_promoting.extend(promoting);
    b.function("number-promote-negate", &[VALUE], &[VALUE], &checked_promoting);
}

pub(in crate::runtime_abi) fn functions(b: &mut Builder) {
    use Instruction::*;
    let boxed = b.names["long-box"];
    let unbox = b.names["long-unbox"];
    let number = b.names["number-unbox"];
    let locals = [(3, ValType::I64), (3, ValType::F64)];
    // Longs are locals 2 and 3; doubles 5 and 6.
    let operands = |b: &Builder, symbol: &str| {
        let mut code = Vec::new();
        numeric_operands::require_numbers(b, &mut code, symbol, 2);
        code.extend(decimals::pair(b));
        code.extend([If(BlockType::Empty),LocalGet(0),LocalGet(1),
            Call(b.names[match symbol {"quot"=>"decimal-quot","rem"=>"decimal-rem",
                "unchecked-add"=>"decimal-add","unchecked-subtract"=>"decimal-subtract","unchecked-multiply"=>"decimal-multiply",_=>unreachable!()}]),Return,End]);
        code.extend(ratios::pair(b));
        code.extend([If(BlockType::Empty), LocalGet(0), LocalGet(1),
            Call(b.names[match symbol { "quot"=>"fraction-quot", "rem"=>"fraction-rem",
                "unchecked-add"=>"fraction-add", "unchecked-subtract"=>"fraction-subtract", "unchecked-multiply"=>"fraction-multiply", _=>unreachable!() }]), Return, End]);
        code.extend(both_integers(b));
        code.extend([LocalGet(0), Call(b.names["bigint-test"]), LocalGet(1), Call(b.names["bigint-test"]), I32Or, I32And,
            If(BlockType::Empty), LocalGet(0), Call(b.names["integer-bigint"]), LocalGet(1), Call(b.names["integer-bigint"]),
            Call(b.names[match symbol { "quot"=>"bigint-quot", "rem"=>"bigint-rem",
                "unchecked-add"=>"bigint-add", "unchecked-subtract"=>"bigint-subtract", "unchecked-multiply"=>"bigint-multiply",
                _=>unreachable!("integer binary operation") }]), Return, End]);
        code.extend(both_longs(b));
        code.extend([
            If(BlockType::Empty),
            LocalGet(0),
            Call(unbox),
            LocalSet(2),
            LocalGet(1),
            Call(unbox),
            LocalSet(3),
        ]);
        code
    };
    let doubles = vec![
        LocalGet(0),
        Call(number),
        LocalSet(5),
        LocalGet(1),
        Call(number),
        LocalSet(6),
    ];
    let zero = |code: &mut Vec<Instruction<'static>>, test: Vec<Instruction<'static>>| {
        code.extend(test);
        code.push(If(BlockType::Empty));
        code.extend(throw("Divide by zero"));
        code.push(End);
    };
    // quot truncates. Long MIN / -1 wraps to MIN, as in Clojure, rather
    // than trapping; a double quotient is truncated toward zero.
    let mut code = operands(b, "quot");
    zero(&mut code, vec![LocalGet(3), I64Eqz]);
    code.extend([
        LocalGet(3),
        I64Const(-1),
        I64Eq,
        If(BlockType::Result(ValType::I64)),
        I64Const(0),
        LocalGet(2),
        I64Sub,
        Else,
        LocalGet(2),
        LocalGet(3),
        I64DivS,
        End,
        Call(boxed),
        Return,
        End,
    ]);
    // Clojure's double quotient: n / d must be finite ("Infinite or NaN"),
    // and is truncated through a long when it fits, so -0.5 gives 0.0; a
    // larger quotient is already integral. Leaves it in local 7.
    let truncated = |code: &mut Vec<Instruction<'static>>| {
        code.extend([LocalGet(5), LocalGet(6), F64Div, LocalTee(7), F64Abs]);
        code.extend([F64Const(f64::INFINITY.into()), F64Lt, I32Eqz, If(BlockType::Empty)]);
        code.extend(throw("Infinite or NaN"));
        code.extend([
            End,
            LocalGet(7),
            F64Abs,
            F64Const(9_223_372_036_854_775_808.0f64.into()),
            F64Lt,
            If(BlockType::Empty),
            LocalGet(7),
            I64TruncF64S,
            F64ConvertI64S,
            LocalSet(7),
            End,
        ]);
    };
    code.extend(doubles.clone());
    zero(&mut code, vec![LocalGet(6), F64Const(0.0.into()), F64Eq]);
    truncated(&mut code);
    code.extend([LocalGet(7), StructNew(NUMBER)]);
    b.function_with_locals("number-quot", &[VALUE, VALUE], &[VALUE], &locals, &code);
    // rem has the dividend's sign; wasm's rem_s doesn't trap on MIN % -1.
    let mut code = operands(b, "rem");
    zero(&mut code, vec![LocalGet(3), I64Eqz]);
    code.extend([LocalGet(2), LocalGet(3), I64RemS, Call(boxed), Return, End]);
    code.extend(doubles);
    zero(&mut code, vec![LocalGet(6), F64Const(0.0.into()), F64Eq]);
    // Clojure: n - quotient * d, so (rem -0.0 2) is -0.0.
    truncated(&mut code);
    code.extend([LocalGet(5), LocalGet(7), LocalGet(6), F64Mul, F64Sub, StructNew(NUMBER)]);
    b.function_with_locals("number-rem", &[VALUE, VALUE], &[VALUE], &locals, &code);
    // abs of Long/MIN_VALUE is itself, as in Clojure.
    let code = vec![
        LocalGet(0),
        Call(b.names["long-test"]),
        If(BlockType::Result(VALUE)),
        LocalGet(0),
        Call(unbox),
        LocalTee(1),
        I64Const(0),
        I64LtS,
        If(BlockType::Result(ValType::I64)),
        I64Const(0),
        LocalGet(1),
        I64Sub,
        Else,
        LocalGet(1),
        End,
        Call(boxed),
        Else,
        LocalGet(0),
        Call(number),
        F64Abs,
        StructNew(NUMBER),
        End,
    ];
    let mut checked = Vec::new();
    numeric_operands::require_numbers(b, &mut checked, "abs", 1);
    checked.extend([LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["bigint-abs"]), Return, End,
        LocalGet(0), Call(b.names["decimal-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["decimal-abs"]), Return, End,
        LocalGet(0), Call(b.names["ratio-test"]), If(BlockType::Empty), LocalGet(0), Call(b.names["ratio-abs"]), Return, End]);
    checked.extend(code);
    b.function_with_locals("number-abs", &[VALUE], &[VALUE], &[(1, ValType::I64)], &checked);
    // unchecked-* wrap longs and are ordinary double arithmetic otherwise.
    for (name, exact, floating) in [
        ("add", I64Add, F64Add),
        ("subtract", I64Sub, F64Sub),
        ("multiply", I64Mul, F64Mul),
    ] {
        let mut code = operands(b, &format!("unchecked-{name}"));
        code.extend([LocalGet(2), LocalGet(3), exact, Call(boxed), Return, End]);
        code.extend([
            LocalGet(0),
            Call(number),
            LocalGet(1),
            Call(number),
            floating,
            StructNew(NUMBER),
        ]);
        b.function_with_locals(
            &format!("number-unchecked-{name}{}", if name == "subtract" { "-primitive" } else { "" }),
            &[VALUE, VALUE],
            &[VALUE],
            &locals,
            &code,
        );
    }
    let code = vec![
        LocalGet(0),
        Call(b.names["long-test"]),
        If(BlockType::Result(VALUE)),
        I64Const(0),
        LocalGet(0),
        Call(unbox),
        I64Sub,
        Call(boxed),
        Else,
        LocalGet(0), Call(b.names["bigint-test"]), If(BlockType::Empty),
        LocalGet(0), Call(b.names["bigint-negate"]), Return, End,
        LocalGet(0), Call(b.names["decimal-test"]), If(BlockType::Empty),
        LocalGet(0), Call(b.names["decimal-negate"]), Return, End,
        LocalGet(0), Call(b.names["ratio-test"]), If(BlockType::Empty),
        LocalGet(0), Call(b.names["ratio-negate"]), Return, End,
        LocalGet(0),
        Call(number),
        F64Neg,
        StructNew(NUMBER),
        End,
    ];
    let mut checked = Vec::new();
    numeric_operands::require_numbers(b, &mut checked, "unchecked-negate", 1);
    checked.extend(code);
    b.function("number-unchecked-negate", &[VALUE], &[VALUE], &checked);
    for (name, test) in [("long?", "long-test"), ("double?", "double-test")] {
        let mut code = vec![LocalGet(0), Call(b.names[test])];
        code.extend(boolean());
        b.function(&format!("number-{name}"), &[VALUE], &[VALUE], &code);
    }
    // A long as is; a double truncated toward zero, as Clojure's longCast:
    // outside the long range, infinities included, it throws, and NaN is 0.
    let mut code = vec![LocalGet(0), Call(b.names["long-test"]), If(BlockType::Empty), LocalGet(0), Return, End];
    code.extend([LocalGet(0), Call(b.names["double-test"]), I32Eqz, If(BlockType::Empty)]);
    code.extend(throw("to-long requires a number operand"));
    code.extend([
        End,
        LocalGet(0),
        Call(b.names["number-unbox"]),
        LocalTee(1),
        F64Const(9_223_372_036_854_775_808.0f64.into()),
        F64Ge,
        LocalGet(1),
        F64Const((-9_223_372_036_854_775_808.0f64).into()),
        F64Lt,
        I32Or,
        If(BlockType::Empty),
    ]);
    code.extend(throw("Value out of range for long"));
    code.extend([End, LocalGet(1), I64TruncSatF64S, Call(b.names["long-box"])]);
    b.function_with_locals("number-to-long", &[VALUE], &[VALUE], &[(1, ValType::F64)], &code);
    // The count of an integer range: start, end and a nonzero step are longs.
    // The distance is unsigned, so no subtraction overflows, and a count
    // beyond the long range saturates (Clojure's own count of such a range
    // runs for ever). Locals 3-5 are start, end and step; 6 the distance and
    // 7 the step's magnitude.
    let mut code = vec![];
    for (argument, local) in [(0, 3), (1, 4), (2, 5)] {
        code.extend([LocalGet(argument), Call(unbox), LocalSet(local)]);
    }
    code.extend([
        LocalGet(5),
        I64Const(0),
        I64GtS,
        If(BlockType::Empty),
        LocalGet(4),
        LocalGet(3),
        I64LeS,
        If(BlockType::Empty),
        I32Const(0),
        RefI31,
        Return,
        End,
        LocalGet(4),
        LocalGet(3),
        I64Sub,
        LocalSet(6),
        LocalGet(5),
        LocalSet(7),
        Else,
        LocalGet(4),
        LocalGet(3),
        I64GeS,
        If(BlockType::Empty),
        I32Const(0),
        RefI31,
        Return,
        End,
        LocalGet(3),
        LocalGet(4),
        I64Sub,
        LocalSet(6),
        I64Const(0),
        LocalGet(5),
        I64Sub,
        LocalSet(7),
        End,
        // The unsigned ceiling of distance / magnitude.
        LocalGet(6),
        LocalGet(7),
        I64DivU,
        LocalGet(6),
        LocalGet(7),
        I64RemU,
        I64Const(0),
        I64Ne,
        I64ExtendI32U,
        I64Add,
        LocalTee(6),
        I64Const(0),
        I64LtS,
        If(BlockType::Result(ValType::I64)),
        I64Const(i64::MAX),
        Else,
        LocalGet(6),
        End,
        Call(boxed),
    ]);
    b.function_with_locals(
        "number-range-count",
        &[VALUE, VALUE, VALUE],
        &[VALUE],
        &[(5, ValType::I64)],
        &code,
    );
}

/// Object subtraction dispatches negation on the right operand first. Keep
/// this separate from source primitive overloads: context rounding, promotion,
/// unchecked long wrapping and signed zero are observable at that stage.
/// Original Suss implementation of Clojure 1.12.6 Numbers.minus semantics.
pub(in crate::runtime_abi) fn boxed_subtractions(b: &mut Builder) {
    use Instruction::*;
    for (name, negate, add, symbol) in [
        ("number-subtract", "number-negate", "number-add", "-"),
        ("number-promote-subtract", "number-promote-negate", "number-promote-add", "-'"),
        ("number-unchecked-subtract", "number-unchecked-negate", "number-unchecked-add", "unchecked-subtract"),
    ] {
        let mut code = Vec::new();
        numeric_operands::require_numbers(b, &mut code, symbol, 2);
        code.extend([LocalGet(0), LocalGet(1), Call(b.names[negate]), Call(b.names[add])]);
        b.function(name, &[VALUE, VALUE], &[VALUE], &code);
    }
}
