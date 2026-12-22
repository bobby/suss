//! Schema validation, field copies and object construction.
use super::*;

pub(super) fn allocate(b: &mut Builder) -> u32 {
    use Instruction::*;
    let mut body = vec![];
    guard(&mut body, 0, DESCRIPTOR);
    guard(&mut body, 1, ARGS);
    get(&mut body, 0, DESCRIPTOR, DESCRIPTOR_SCHEMA);
    body.push(LocalSet(2));
    guard(&mut body, 2, ARGS);
    array(&mut body, 2);
    body.extend([ArrayLen, LocalTee(10)]);
    array(&mut body, 1);
    body.extend([ArrayLen, I32Ne, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    // Keep constructor argument evaluation outside this storage normalization.
    // Equal source-munged field names receive the last argument, as in the
    // pinned JS constructor's duplicate parameter/assignment spelling.
    copy_array(&mut body, 1, 3);
    // The schema and STRING lengths cannot change within this callback-free
    // normalization. Read them once, but keep every field/unit load live on
    // each object construction; descriptor schemas are externally mutable.
    body.extend([I32Const(0), LocalSet(4), Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(10), LocalGet(4), I32LeU, BrIf(1)]);
    array(&mut body, 2);
    body.extend([LocalGet(4), ArrayGet(ARGS), LocalSet(6),
        LocalGet(6), RefTestNonNull(HeapType::Concrete(STRING)), If(BlockType::Empty),
        LocalGet(6), RefCastNonNull(HeapType::Concrete(STRING)), ArrayLen, LocalSet(11),
        LocalGet(4), I32Const(1), I32Add, LocalSet(5),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(10), LocalGet(5), I32LeU, BrIf(1)]);
    array(&mut body, 2);
    body.extend([LocalGet(5), ArrayGet(ARGS), LocalSet(7),
        LocalGet(7), RefTestNonNull(HeapType::Concrete(STRING)), If(BlockType::Empty),
        LocalGet(11),
        LocalGet(7), RefCastNonNull(HeapType::Concrete(STRING)), ArrayLen, I32Eq,
        LocalSet(9), I32Const(0), LocalSet(8),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(9), I32Eqz, BrIf(1),
        LocalGet(8), LocalGet(11), I32GeU, BrIf(1),
        LocalGet(6), RefCastNonNull(HeapType::Concrete(STRING)), LocalGet(8), ArrayGetU(STRING),
        LocalGet(7), RefCastNonNull(HeapType::Concrete(STRING)), LocalGet(8), ArrayGetU(STRING),
        I32Eq, LocalSet(9), LocalGet(8), I32Const(1), I32Add, LocalSet(8), Br(0), End, End,
        LocalGet(9), If(BlockType::Empty)]);
    array(&mut body, 3);
    body.push(LocalGet(4));
    array(&mut body, 1);
    body.extend([LocalGet(5), ArrayGet(ARGS), ArraySet(ARGS), End, End,
        LocalGet(5), I32Const(1), I32Add, LocalSet(5), Br(0), End, End, End,
        LocalGet(4), I32Const(1), I32Add, LocalSet(4), Br(0), End, End]);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        LocalGet(3),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(OBJECT),
    ]);
    let object_new = b.function_with_locals(
        "object-new",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, VALUE), (2, ValType::I32), (2, VALUE), (4, ValType::I32)],
        &body,
    );
    object_new
}

pub(super) fn fields(b: &mut Builder) {
    use Instruction::*;
    for writing in [false, true] {
        let mut body = vec![];
        guard(&mut body, 0, OBJECT);
        get(&mut body, 0, OBJECT, OBJECT_FIELDS);
        body.extend([ArrayLen, I32Eqz, If(BlockType::Empty), LocalGet(0),
            Call(b.names["native-value-kind"]), I32Const(native_values::VAR), I32Sub,
            I32Const(1), I32LeU,
            LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::VAR_UNBOUND), I32Sub, I32Const(2), I32LeU,
            I32Or, If(BlockType::Empty)]);
        body.extend(native_values::operation(b, 0,
            if writing { native_values::FIELD_SET } else { native_values::FIELD_GET },
            vec![LocalGet(1)],
            if writing { vec![LocalGet(2)] } else { vec![sentinel_value(NIL)] },
            vec![sentinel_value(NIL)]));
        if writing { body.push(Drop); }
        body.extend([Return, End, End]);
        get(&mut body, 0, OBJECT, OBJECT_FIELDS);
        body.extend([LocalSet(if writing { 3 } else { 2 }), LocalGet(1)]);
        array(&mut body, if writing { 3 } else { 2 });
        body.extend([ArrayLen, I32GeU, If(BlockType::Empty)]);
        error(&mut body);
        body.push(End);
        if writing {
            body.extend([LocalGet(1), I32Const(2), I32Eq, If(BlockType::Empty),
                LocalGet(0), LocalGet(1), LocalGet(2), Call(b.names["native-local-field-set"]),
                If(BlockType::Empty), Return, End, End]);
        }
        array(&mut body, if writing { 3 } else { 2 });
        body.push(LocalGet(1));
        if writing {
            body.extend([LocalGet(2), ArraySet(ARGS)]);
        } else {
            body.push(ArrayGet(ARGS));
        }
        b.function_with_locals(
            if writing {
                "object-field-set"
            } else {
                "object-field-get"
            },
            if writing {
                &[VALUE, ValType::I32, VALUE]
            } else {
                &[VALUE, ValType::I32]
            },
            if writing { &[] } else { &[VALUE] },
            &[(1, VALUE)],
            &body,
        );
    }
}

/// Source constructors evaluate all arguments, ignore excess values and fill missing fields with nil.
pub(super) fn source_factories(b: &mut Builder, method_get: u32, method_set: u32, object_new: u32) -> u32 {
    use Instruction::*;
    let mut body = vec![];
    get(&mut body, 0, DESCRIPTOR, DESCRIPTOR_SCHEMA);
    body.extend([
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(2),
        LocalGet(1),
        ArrayLen,
        LocalSet(3),
        sentinel_value(NIL),
        LocalGet(2),
        ArrayNew(ARGS),
        LocalSet(4),
    ]);
    array(&mut body, 4);
    body.extend([
        I32Const(0),
        LocalGet(1),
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
        Call(object_new),
    ]);
    let mut marker_set = vec![
        LocalGet(0),
        LocalGet(1),
        Call(method_get),
        sentinel_value(TRUE),
        RefEq,
        If(BlockType::Empty),
    ];
    throw_error(&mut marker_set, "Type already directly implements protocol");
    marker_set.extend([
        End,
        LocalGet(0),
        LocalGet(1),
        GlobalGet(SENTINEL_GLOBAL),
        Call(method_set),
        GlobalGet(SENTINEL_GLOBAL),
    ]);
    b.function("protocol-marker-set", &[VALUE, VALUE], &[VALUE], &marker_set);
    // The compiler bridge may use a validated descriptor plan instead of
    // allocating a closure. Share the exact padding/copying/normalization body.
    b.function_with_locals(
        "nominal-source-object-new", &[VALUE, reference(ARGS)], &[VALUE],
        &[(2, ValType::I32), (1, VALUE)], &body,
    );
    let source_constructor = invoke_body_with_locals(b, &[(2, ValType::I32), (1, VALUE)], &body);
    let mut body = vec![];
    guard(&mut body, 0, DESCRIPTOR);
    get(&mut body, 0, DESCRIPTOR, DESCRIPTOR_SCHEMA);
    body.push(LocalSet(1));
    guard(&mut body, 1, ARGS);
    let mut plan = body.clone();
    plan.push(LocalGet(0));
    b.function_with_locals(
        "nominal-source-constructor-plan", &[VALUE], &[VALUE], &[(1, VALUE)], &plan,
    );
    body.extend([
        LocalGet(0),
        RefFunc(source_constructor),
        I32Const(0),
        I32Const(-1),
        Call(b.names["closure-new"]),
    ]);
    b.function_with_locals(
        "nominal-source-constructor-new",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    source_constructor
}
