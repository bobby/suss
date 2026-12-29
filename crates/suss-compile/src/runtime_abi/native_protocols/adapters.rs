//! Operand shaping and closure invocation at the protocol ABI boundary.
use super::*;

pub(super) fn native(b: &mut Builder, invoke: u32) -> u32 {
    use Instruction::*;
    // A native implementation is a closure like any other (ADR-0004): it is
    // called with exactly the protocol call's operands, so a wrong count
    // reaches its arity error, as in Clojure. No operand is filled with
    // undefined or dropped.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.extend([
        End,
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.extend([End, LocalGet(0), LocalGet(1), ReturnCall(invoke)]);
    let native_invoke = b.function_with_locals(
        "protocol-native-invoke",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, ValType::I32), (1, VALUE)],
        &body,
    );
    native_invoke
}

pub(super) fn js_method(b: &mut Builder, invoke: u32) {
    use Instruction::*;
    // A JavaScript-convention method call (`.method` interop, as the pinned
    // ClojureScript runs it): a function with one fixed arity receives exactly
    // that many operands, missing ones undefined and surplus ones dropped
    // (already evaluated). Other functions are called with their operands.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.extend([
        End,
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    // The arity range: a universal closure's own, else its code struct's.
    body.extend([LocalGet(0), RefTestNonNull(HeapType::Concrete(UNIVERSAL)), If(BlockType::Empty)]);
    for (field, local) in [(UNIVERSAL_MIN, 2), (UNIVERSAL_MAX, 3)] {
        body.extend([
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(UNIVERSAL)),
            StructGet { struct_type_index: UNIVERSAL, field_index: field },
            LocalSet(local),
        ]);
    }
    body.push(Else);
    for (field, local) in [(CODE_MIN, 2), (CODE_MAX, 3)] {
        body.extend([
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(CLOSURE)),
            StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
            StructGet { struct_type_index: CODE, field_index: field },
            LocalSet(local),
        ]);
    }
    body.extend([
        End,
        LocalGet(2),
        LocalGet(3),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(2),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(3),
        LocalGet(2),
        LocalGet(3),
        I32Ne,
        If(BlockType::Empty),
        sentinel_value(NIL),
        LocalGet(2),
        ArrayNew(ARGS),
        LocalSet(4),
        LocalGet(4),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        LocalGet(2),
        LocalGet(3),
        I32LtU,
        If(BlockType::Result(ValType::I32)),
        LocalGet(2),
        Else,
        LocalGet(3),
        End,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        LocalGet(0),
        LocalGet(4),
        Call(invoke),
        Return,
        End,
        End,
        LocalGet(0),
        LocalGet(1),
        Call(invoke),
    ]);
    b.function_with_locals(
        "js-method-invoke",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, ValType::I32), (1, VALUE)],
        &body,
    );
}

pub(super) fn bound_callable(b: &mut Builder, invoke: u32, method_get: u32) -> u32 {
    use Instruction::*;
    // Original ordinary IFn call adapter. Capture the actual source method
    // before arguments execute, matching emitted .call evaluation. The receiver
    // and method remain rooted in a canonical closure environment; source MetaFn
    // still owns behavior. Explicit -invoke uses its separate native fallback.
    let mut code = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut code);
    code.extend([
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Const(2),
        I32Ne,
        If(BlockType::Empty),
    ]);
    error(&mut code);
    code.extend([
        End,
        LocalGet(1),
        ArrayLen,
        I32Const(i32::MAX),
        I32GeU,
        If(BlockType::Empty),
    ]);
    error(&mut code);
    code.extend([
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalGet(1),
        ArrayLen,
        I32Const(1),
        I32Add,
        ArrayNew(ARGS),
        LocalSet(2),
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(1),
        LocalGet(1),
        I32Const(0),
        LocalGet(1),
        ArrayLen,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(1),
        ArrayGet(ARGS),
        LocalTee(3),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Empty),
        // No method for this number of arguments.
        LocalGet(1),
        ArrayLen,
        RefI31,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        Call(b.names["missing-method"]),
        Unreachable,
        End,
        LocalGet(3),
        LocalGet(2),
        Call(invoke),
    ]);
    let bound = callback(b, &code);
    let mut code = vec![LocalGet(1), RefTestNonNull(HeapType::Concrete(DESCRIPTOR)), I32Eqz, If(BlockType::Empty)];
    error(&mut code);
    code.extend([End, LocalGet(0), Call(b.names["protocol-value-descriptor"]), LocalTee(2), RefIsNull, I32Eqz, If(BlockType::Result(VALUE)),
        LocalGet(2), LocalGet(1), Call(method_get), Else,
        // An unbound name stays undefined, so invoke reports Clojure's unbound-fn
        // error (#288); any other non-object has no method.
        LocalGet(0), sentinel_value(UNDEFINED), RefEq, If(BlockType::Result(VALUE)), LocalGet(0), Else,
        sentinel_value(NIL), End, End, LocalSet(2),
        LocalGet(0), LocalGet(2), ArrayNewFixed { array_type_index: ARGS, array_size: 2 },
        RefFunc(bound), I32Const(0), I32Const(-1), Call(b.names["closure-new"])]);
    b.function_with_locals("callable-bind", &[VALUE, VALUE], &[VALUE], &[(1, VALUE)], &code);
    bound
}
