//! Descriptor allocation, identity and class values.
use super::*;

pub(super) fn register(b: &mut Builder) {
    use Instruction::*;
    // Compiler.eval uses a compiled constant context for user IType instances.
    // Core's ordinary reference objects (Atom, Delay, Namespace, errors, ...)
    // remain direct literals when they are neither symbols nor collections.
    // The host combines this ABI test with the original compiled core predicates;
    // it never infers a nominal family from a type spelling or field count.
    let mut body = vec![LocalGet(0), RefTestNonNull(HeapType::Concrete(OBJECT)),
        If(BlockType::Result(ValType::I32))];
    get(&mut body, 0, OBJECT, OBJECT_DESCRIPTOR);
    body.extend([RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 0 },
        I64Const(CORE_PRIVATE_BIT | CORE_CLOSED_BIT), I64And, I64Eqz, I32Eqz]);
    // Runtime-owned descriptors, including errors, predate the first
    // counter-assigned identity and do not carry the source-core privacy flag.
    get(&mut body, 0, OBJECT, OBJECT_DESCRIPTOR);
    body.extend([RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 0 },
        I64Const(FIRST_COUNTED_IDENTITY), I64LtU, I32Or,
        Else, I32Const(1), End]);
    b.function("evaluation-direct-literal-test", &[VALUE], &[ValType::I32], &body);
    let mut body = vec![];
    guard(&mut body, 0, ARGS);
    body.extend([
        GlobalGet(ID_GLOBAL),
        I64Const(i64::MAX),
        I64Eq,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    copy_array(&mut body, 0, 3);
    // The mutable-name table (ARGS or i31 0) and the type name (a string, #304)
    // come only from compiled descriptor operations, never from guest data;
    // they are stored as given. Nothing writes the name afterwards.
    body.extend([
        GlobalGet(ID_GLOBAL),
        LocalGet(3),
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalGet(2),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        LocalGet(1),
        StructNew(DESCRIPTOR),
        GlobalGet(ID_GLOBAL),
        I64Const(1),
        I64Add,
        GlobalSet(ID_GLOBAL),
    ]);
    // The same constructor for core types. Only the stored identity carries the
    // bit (the second counter read; the first is the overflow check), so
    // identities stay unique and the counter advances as usual.
    let mut core = body.clone();
    let identity = core
        .iter()
        .enumerate()
        .filter(|(_, instruction)| matches!(instruction, GlobalGet(ID_GLOBAL)))
        .nth(1)
        .map(|(index, _)| index)
        .expect("descriptor identity read");
    let mut statics = core.clone();
    let mut closed = core.clone();
    let mut constructible = core.clone();
    constructible.splice(identity + 1..identity + 1, [I64Const(CORE_PRIVATE_BIT | CORE_CONSTRUCTIBLE_BIT | CORE_CLOSED_BIT), I64Or]);
    core.splice(identity + 1..identity + 1, [I64Const(CORE_PRIVATE_BIT | CORE_CLOSED_BIT), I64Or]);
    statics.splice(identity + 1..identity + 1, [I64Const(CORE_PRIVATE_BIT | CORE_PUBLIC_STATICS_BIT | CORE_CLOSED_BIT), I64Or]);
    closed.splice(identity + 1..identity + 1, [I64Const(CORE_CLOSED_BIT), I64Or]);
    b.function_with_locals("descriptor-new-core-statics", &[VALUE, VALUE, VALUE], &[VALUE], &[(1, VALUE)], &statics);
    b.function_with_locals("descriptor-new-core-closed", &[VALUE, VALUE, VALUE], &[VALUE], &[(1, VALUE)], &closed);
    b.function_with_locals("descriptor-new-core-constructible", &[VALUE, VALUE, VALUE], &[VALUE], &[(1, VALUE)], &constructible);
    b.function_with_locals("descriptor-new", &[VALUE, VALUE, VALUE], &[VALUE], &[(1, VALUE)], &body);
    b.function_with_locals("descriptor-new-core", &[VALUE, VALUE, VALUE], &[VALUE], &[(1, VALUE)], &core);
}

pub(super) fn identity(b: &mut Builder) -> u32 {
    use Instruction::*;
    let mut body = vec![];
    guard(&mut body, 0, DESCRIPTOR);
    body.extend([
        LocalGet(0),
        GlobalGet(ERROR_GLOBAL),
        RefEq,
        If(BlockType::Empty),
    ]);
    error_constructors::family_test(b, &mut body, 1);
    body.extend([Return, End]);
    body.extend([
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(OBJECT)),
        If(BlockType::Result(ValType::I32)),
    ]);
    get(&mut body, 1, OBJECT, OBJECT_DESCRIPTOR);
    body.extend([
        LocalGet(0),
        RefEq,
        Else,
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(LANGUAGE_ERROR)),
        If(BlockType::Result(ValType::I32)),
    ]);
    get(&mut body, 1, 8, 0);
    body.extend([LocalGet(0), RefEq, Else, I32Const(0), End, End]);
    b.function_with_locals(
        "object-instance",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(1, VALUE)],
        &body,
    );

    let mut body = vec![];
    guard(&mut body, 0, OBJECT);
    get(&mut body, 0, OBJECT, OBJECT_DESCRIPTOR);
    let object_descriptor = b.function("object-descriptor", &[VALUE], &[VALUE], &body);

    // Genuine nominal identity: compare the immutable, rooted descriptors,
    // never a type spelling, numeric identity, structural layout or mutable
    // constructor property. Other value families cannot share this descriptor.
    let mut body = vec![
        LocalGet(0), RefTestNonNull(HeapType::Concrete(OBJECT)),
        LocalGet(1), RefTestNonNull(HeapType::Concrete(OBJECT)),
        I32And, If(BlockType::Result(ValType::I32)),
    ];
    get(&mut body, 0, OBJECT, OBJECT_DESCRIPTOR);
    get(&mut body, 1, OBJECT, OBJECT_DESCRIPTOR);
    body.extend([RefEq, Else, I32Const(0), End]);
    b.function("object-same-descriptor", &[VALUE, VALUE], &[ValType::I32], &body);
    object_descriptor
}

pub(super) fn classes(b: &mut Builder, method_get: u32, method_set: u32) -> u32 {
    use Instruction::*;
    let ordinary_type = invoke_body(b, &[sentinel_value(NIL)]);
    let mut body = vec![];
    guard(&mut body, 0, DESCRIPTOR);
    body.extend([
        LocalGet(0),
        GlobalGet(type_values::KEY_GLOBAL),
        Call(method_get),
        LocalSet(1),
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        If(BlockType::Empty),
        LocalGet(1),
        Return,
        End,
        LocalGet(0),
        RefFunc(ordinary_type),
        I32Const(0),
        I32Const(-1),
        Call(b.names["closure-new"]),
        LocalSet(1),
        LocalGet(0),
        GlobalGet(type_values::KEY_GLOBAL),
        LocalGet(1),
        Call(method_set),
        LocalGet(1),
    ]);
    b.function_with_locals("class-value-new", &[VALUE], &[VALUE], &[(1, VALUE)], &body);
    // A source type value is a closure owning its descriptor. Ordinary functions
    // and protocol values also use closures, but own arrays instead. Unwrap the
    // property storage before inspecting that environment; never infer a type
    // value from the outer closure layout or a name registered by the host.
    b.function(
        "class-value-is",
        &[VALUE],
        &[ValType::I32],
        &[
            LocalGet(0), Call(b.names["numeric-class-index"]), I32Const(0), I32GeS,
            If(BlockType::Empty), I32Const(1), Return, End,
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(CLOSURE)),
            If(BlockType::Result(ValType::I32)),
            LocalGet(0),
            Call(b.names["closure-environment"]),
            RefTestNonNull(HeapType::Concrete(DESCRIPTOR)),
            Else,
            I32Const(0),
            End,
        ],
    );
    // A type value's name (#304), or nil for any other value and for types
    // without one. Only descriptor construction stores a name, so the printer
    // cannot be handed a forged one.
    let mut body = vec![
        LocalGet(0),
        Call(b.names["class-value-is"]),
        If(BlockType::Empty),
        LocalGet(0),
        Call(b.names["constructor-descriptor"]),
        RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet {
            struct_type_index: DESCRIPTOR,
            field_index: 3,
        },
        LocalTee(1),
        RefTestNonNull(HeapType::Concrete(STRING)),
        If(BlockType::Empty),
        LocalGet(1),
        Return,
        End,
        End,
    ];
    // A packed array type is named as the JVM names its array class (#336).
    // Its root holds nil until first use, so nil itself is never named.
    for (kind, (_, _, _, class)) in packed_arrays::KINDS.iter().enumerate() {
        body.extend([
            LocalGet(0),
            GlobalGet(array_classes::PACKED_ROOT + kind as u32),
            RefEq,
            LocalGet(0),
            RefIsNull,
            I32Eqz,
            I32And,
            If(BlockType::Empty),
        ]);
        body.extend(packed_arrays::string(class));
        body.extend([Return, End]);
    }
    body.push(sentinel_value(NIL));
    b.function_with_locals("class-value-name", &[VALUE], &[VALUE], &[(1, VALUE)], &body);
    numeric_classes::protocol_descriptor_function(b);
    ordinary_type
}

pub(super) fn protocols(b: &mut Builder, ordinary_type: u32, class_method_get: u32) {
    use Instruction::*;
    let mut body = vec![];
    guard(&mut body, 0, ARGS);
    body.extend([
        LocalGet(0),
        RefFunc(ordinary_type),
        I32Const(0),
        I32Const(-1),
        Call(b.names["closure-new"]),
    ]);
    b.function("protocol-value-new", &[VALUE], &[VALUE], &body);
    let mut body = vec![];
    guard(&mut body, 0, 4);
    body.extend([LocalGet(0), Call(b.names["closure-environment"])]);
    body.push(LocalSet(2));
    guard(&mut body, 2, ARGS);
    body.extend([LocalGet(1)]);
    array(&mut body, 2);
    body.extend([ArrayLen, I32GeU, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    array(&mut body, 2);
    body.extend([LocalGet(1), ArrayGet(ARGS), LocalSet(2)]);
    guard(&mut body, 2, DESCRIPTOR);
    body.push(LocalGet(2));
    let protocol_key = b.function_with_locals(
        "protocol-key",
        &[VALUE, ValType::I32],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    let mut body = vec![];
    body.extend([
        LocalGet(0),
        I32Const(0),
        Call(protocol_key),
        LocalSet(2),
        LocalGet(1), Call(b.names["protocol-value-descriptor"]), LocalTee(3), RefIsNull, I32Eqz,
        If(BlockType::Result(ValType::I32)), LocalGet(3),
    ]);
    body.extend([
        LocalGet(2),
        Call(class_method_get),
        LocalTee(3),
        GlobalGet(SENTINEL_GLOBAL),
        RefEq,
        LocalGet(3),
        sentinel_value(TRUE),
        RefEq,
        I32Or,
        Else,
        I32Const(0),
        End,
    ]);
    b.function_with_locals(
        "protocol-satisfies",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(2, VALUE)],
        &body,
    );
    let mut body = vec![];
    guard(&mut body, 0, DESCRIPTOR);
    body.extend([
        LocalGet(1), Call(b.names["protocol-value-descriptor"]), LocalTee(2), RefIsNull, I32Eqz,
        If(BlockType::Result(ValType::I32)), LocalGet(2),
    ]);
    body.extend([
        LocalGet(0),
        Call(class_method_get),
        LocalTee(2),
        GlobalGet(SENTINEL_GLOBAL),
        RefEq,
        LocalGet(2),
        sentinel_value(TRUE),
        RefEq,
        I32Or,
        Else,
        I32Const(0),
        End,
    ]);
    b.function_with_locals(
        "protocol-marker-satisfies",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(1, VALUE)],
        &body,
    );
}
