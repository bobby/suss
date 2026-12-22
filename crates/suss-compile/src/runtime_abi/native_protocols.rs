//! Original native protocol fallback: tables belong to current callable values.
mod adapters;
mod dispatch;

use super::*;
fn error(body: &mut Vec<Instruction<'static>>) {
    nominal::error(body);
}
fn cast_array(body: &mut Vec<Instruction<'static>>, local: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn key(body: &mut Vec<Instruction<'static>>, index: i32) {
    use Instruction::*;
    cast_array(body, 0);
    body.extend([I32Const(index), ArrayGet(ARGS)]);
}
/// `return_call_ref` of the implementation in `local`'s entry for k operands,
/// with operands 1..=k, when it is a closure: one `br_on_cast_fail` to the
/// non-final `$closure` into `typed`, a `(ref null $closure)` local, then no
/// further cast. On wasmtime
/// 49 each cast to `$closure` is a host call (ADR-0004). A non-closure falls
/// through, with the stack empty.
fn tail_entry_checked(body: &mut Vec<Instruction<'static>>, local: u32, typed: u32, k: u32) {
    use Instruction::*;
    let closure = HeapType::Concrete(CLOSURE);
    body.extend([
        Block(BlockType::Result(VALUE)),
        LocalGet(local),
        BrOnCastFail {
            relative_depth: 0,
            from_ref_type: RefType { nullable: true, heap_type: HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq } },
            to_ref_type: RefType { nullable: false, heap_type: closure },
        },
        LocalTee(typed),
        RefAsNonNull,
    ]);
    body.extend((1..=k).map(LocalGet));
    body.extend([
        LocalGet(typed),
        StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
        StructGet { struct_type_index: CODE, field_index: CODE_ENTRY + k },
        ReturnCallRef(CALL + k),
        End,
        Drop,
    ]);
}
fn callback(b: &mut Builder, body: &[Instruction<'static>]) -> u32 {
    let index = b.count;
    b.functions.function(INVOKE);
    let mut function = Function::new([(3, VALUE)]);
    for instruction in body {
        function.instruction(instruction);
    }
    function.instruction(&Instruction::End);
    b.code.function(&function);
    b.count += 1;
    index
}

pub(super) fn functions(
    b: &mut Builder,
    invoke: u32,
    method_get: u32,
) -> Vec<u32> {
    // Keep emitted function indices and the callback table in ABI order.
    let (kind, base_kind) = receiver_kinds(b);
    let property_truthy = property_test(b);
    let property_get = implementation_table(b);
    let native_invoke = adapters::native(b, invoke);
    adapters::js_method(b, invoke);
    let dispatch = dispatch::ordinary(b, invoke, method_get, native_invoke, kind, base_kind, property_get);
    dispatch::fixed(b, method_get, kind, base_kind, property_get);
    dispatch::live_dispatchers(b, dispatch);
    let function = satisfaction(b, kind, base_kind, property_get, property_truthy);
    let bound = adapters::bound_callable(b, invoke, method_get);
    vec![dispatch, function, bound]
}

fn receiver_kinds(b: &mut Builder) -> (u32, u32) {
    use Instruction::*;
    // Typed numeric/class/String/Boolean receivers cannot reuse a general native site.
    let mut body = vec![LocalGet(0), Call(b.names["numeric-value-class"]), LocalTee(1),
        I32Const(numeric_classes::NAMES.len() as i32), I32LtU, If(BlockType::Empty), LocalGet(1), I32Const(8), I32Add, Return, End];
    body.extend([LocalGet(0), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty),
        LocalGet(0), Call(b.names["class-value-is"]), LocalGet(0), Call(b.names["class-value-name"]), RefIsNull, I32Eqz, I32Or,
        If(BlockType::Empty), I32Const(15), Return, End, End]);
    for sentinel in [NIL, UNDEFINED] {
        body.extend([
            LocalGet(0),
            sentinel_value(sentinel),
            RefEq,
            If(BlockType::Empty),
            I32Const(0),
            Return,
            End,
        ]);
    }
    for sentinel in [FALSE, TRUE] {
        body.extend([
            LocalGet(0),
            sentinel_value(sentinel),
            RefEq,
            If(BlockType::Empty),
            I32Const(1),
            Return,
            End,
        ]);
    }
    // An object array is the array kind (#425): `extend-type array` extends
    // Clojure's Object[].
    body.extend([
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(PACKED)),
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet { struct_type_index: PACKED, field_index: 0 },
        RefTestNonNull(HeapType::Concrete(ARGS)),
        If(BlockType::Empty),
        I32Const(6),
        Return,
        End,
        End,
    ]);
    for (ty, kind) in [(NUMBER, 2), (STRING, 3), (4, 4), (ARGS, 6)] {
        body.extend([
            LocalGet(0),
            // A long is a number too.
            if ty == NUMBER {
                Call(b.names["number-test"])
            } else {
                RefTestNonNull(HeapType::Concrete(ty))
            },
            If(BlockType::Empty),
            I32Const(kind),
            Return,
            End,
        ]);
    }
    body.push(I32Const(5));
    let kind = b.function_with_locals("protocol-native-kind", &[VALUE], &[ValType::I32], &[(1, ValType::I32)], &body);
    let base_kind = b.function("protocol-native-base-kind", &[ValType::I32], &[ValType::I32], &[
        LocalGet(0), I32Const(8), I32GeS, If(BlockType::Result(ValType::I32)),
        LocalGet(0), I32Const(15), I32Eq, If(BlockType::Result(ValType::I32)),
        I32Const(5), Else,
        LocalGet(0), I32Const(16), I32Eq, If(BlockType::Result(ValType::I32)),
        I32Const(3), Else,
        LocalGet(0), I32Const(17), I32Eq, If(BlockType::Result(ValType::I32)),
        I32Const(1), Else,
        I32Const(2), End, End, End, Else, LocalGet(0), End,
    ]);
    (kind, base_kind)
}

fn property_test(b: &mut Builder) -> u32 {
    use Instruction::*;
    // native-satisfies? is defined under *unchecked-if*: its property tests use
    // JS truthiness, while ordinary portable if keeps ClojureScript truthiness.
    let mut body = vec![];
    for sentinel in [NIL, FALSE, UNDEFINED] {
        body.extend([
            LocalGet(0),
            sentinel_value(sentinel),
            RefEq,
            If(BlockType::Empty),
            I32Const(0),
            Return,
            End,
        ]);
    }
    body.extend([
        LocalGet(0),
        Call(b.names["number-test"]),
        If(BlockType::Empty),
        LocalGet(0),
        Call(b.names["number-unbox"]),
        LocalSet(1),
        LocalGet(1),
        F64Const(0.0.into()),
        F64Ne,
        LocalGet(1),
        LocalGet(1),
        F64Eq,
        I32And,
        Return,
        End,
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(STRING)),
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        ArrayLen,
        I32Const(0),
        I32Ne,
        Return,
        End,
        I32Const(1),
    ]);
    let property_truthy = b.function_with_locals(
        "protocol-native-property-truthy",
        &[VALUE],
        &[ValType::I32],
        &[(1, ValType::F64)],
        &body,
    );
    property_truthy
}

fn implementation_table(b: &mut Builder) -> u32 {
    use Instruction::*;
    let property_get = b.names["closure-property-get"];
    let property_set = b.names["closure-property-set"];
    // `protocol-native-method(protocol fn, kind)` (#445): the fn's
    // implementation for a native kind, else its default, as the dispatcher
    // finds them; nil when there is none, it is not a closure, or the value
    // called is not a closure (a redefined var), so the site calls the value.
    // The direct dispatcher checks class-specific descriptor methods before
    // the old shared native fallback. A general native cache must not bypass it.
    let mut body = vec![LocalGet(1), I32Const(8), I32GeS, If(BlockType::Empty),
        sentinel_value(NIL), Return, End,
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
        sentinel_value(NIL),
        Return,
        End,
        LocalGet(0),
        LocalGet(1),
        Call(property_get),
        LocalTee(2),
        sentinel_value(NIL),
        RefEq,
        LocalGet(2),
        sentinel_value(UNDEFINED),
        RefEq,
        I32Or,
        If(BlockType::Empty),
        LocalGet(0),
        I32Const(7),
        Call(property_get),
        LocalSet(2),
        End,
        LocalGet(2),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        If(BlockType::Result(VALUE)),
        LocalGet(2),
        Else,
        sentinel_value(NIL),
        End,
    ];
    b.function_with_locals("protocol-native-method", &[VALUE, ValType::I32], &[VALUE], &[(1, VALUE)], &body);
    let mut body = vec![
        LocalGet(0),
        LocalGet(1),
        sentinel_value(TRUE),
        Call(property_set),
        Drop,
        I32Const(1),
    ];
    b.function(
        "protocol-native-marker-set",
        &[VALUE, ValType::I32],
        &[ValType::I32],
        &body,
    );
    body = vec![
        LocalGet(2),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.extend([
        End,
        LocalGet(0),
        LocalGet(1),
        LocalGet(2),
        Call(property_set),
    ]);
    b.function(
        "protocol-native-method-set",
        &[VALUE, ValType::I32, VALUE],
        &[VALUE],
        &body,
    );
    property_get
}

fn satisfaction(b: &mut Builder, kind: u32, base_kind: u32, property_get: u32, property_truthy: u32) -> u32 {
    use Instruction::*;
    // The macro's object marker fast path remains separate. Native fallback
    // examines the current protocol value, not the stable syntactic marker.
    let mut body = vec![LocalGet(0), RefIsNull, If(BlockType::Empty)];
    error(&mut body);
    body.push(End);
    for sentinel in [NIL, UNDEFINED] {
        body.extend([
            LocalGet(0),
            sentinel_value(sentinel),
            RefEq,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.push(End);
    }
    body.extend([
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(OBJECT)),
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(0),
        LocalGet(1),
        Call(kind), Call(base_kind),
        Call(property_get),
        LocalSet(2),
        LocalGet(2),
        Call(property_truthy),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        I32Const(7),
        Call(property_get),
        LocalSet(2),
        End,
        LocalGet(2),
        Call(property_truthy),
    ]);
    let satisfies = b.function_with_locals(
        "protocol-native-satisfies",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(1, VALUE)],
        &body,
    );
    let function_body = vec![
        LocalGet(1),
        I32Const(0),
        ArrayGet(ARGS),
        LocalGet(1),
        I32Const(1),
        ArrayGet(ARGS),
        Call(satisfies),
        If(BlockType::Result(VALUE)), GlobalGet(TRUE_GLOBAL), Else, GlobalGet(FALSE_GLOBAL), End,
    ];
    let function = callback(b, &function_body);
    b.function(
        "native-satisfies-function",
        &[],
        &[VALUE],
        &[
            sentinel_value(NIL),
            RefFunc(function),
            I32Const(2),
            I32Const(2),
            Call(b.names["closure-new"]),
        ],
    );
    function
}
