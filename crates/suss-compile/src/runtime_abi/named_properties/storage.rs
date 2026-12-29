//! Typed reads and writes for descriptor-backed instances and type-owned members.
use super::*;
use Instruction::*;

pub(super) fn properties(b: &mut Builder, equal: u32, normalize: u32, find: u32) -> Vec<u32> {
    // Function.toString returns "#object[Function]" (#807) without exposing
    // JS host reflection properties.
    let fn_to_string = b.count;
    b.functions.function(INVOKE);
    let mut to_string_body = vec![];
    name(&mut to_string_body, "#object[Function]");
    let mut to_string_fn = Function::new([]);
    for instruction in &to_string_body {
        to_string_fn.instruction(instruction);
    }
    to_string_fn.instruction(&End);
    b.code.function(&to_string_fn);
    b.count += 1;
    for writing in [false, true] {
        // owner/name/(assigned value); payload/schema/index/fresh follow.
        let payload = if writing { 3 } else { 2 };
        let table = payload + 1;
        let slot = table + 1;
        let fresh = slot + 1;
        let normalized = fresh + 1;
        let mut body = vec![];
        guard(&mut body, 1, STRING);
        if !writing {
            body.extend([LocalGet(0), Call(b.names["language-error-canonical?"]), If(BlockType::Empty)]);
            for (key, field) in [("message", 1), ("cause", 3)] {
                body.push(LocalGet(1));
                name(&mut body, key);
                body.extend([Call(equal), If(BlockType::Empty)]);
                if field == 1 {
                    structure(&mut body, 0, 8, 2);
                    body.extend([sentinel_value(TRUE), RefEq, If(BlockType::Empty), sentinel_value(NIL), Return, End]);
                }
                structure(&mut body, 0, 8, field);
                body.extend([Return, End]);
            }
            missing(b, &mut body);
            body.push(End);
        }
        body.extend([LocalGet(1), Call(normalize), LocalSet(normalized)]);
        body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(4)),
            If(BlockType::Empty),
        ]);
        if writing {
            // Call sites cache a function's named properties (constructor
            // statics, #378) under the protocol epoch.
            body.extend([GlobalGet(PROTOCOL_EPOCH_GLOBAL), I32Const(1), I32Add, GlobalSet(PROTOCOL_EPOCH_GLOBAL)]);
        }
        body.extend([
            LocalGet(0),
            Call(b.names["closure-property-fields"]),
            LocalSet(payload),
            // A native kind's name reads or writes the function's keyed
            // properties.
            LocalGet(normalized),
            RefTestNonNull(HeapType::I31),
            If(BlockType::Empty),
            LocalGet(0),
            LocalGet(normalized),
            RefCastNonNull(HeapType::I31),
            I31GetU,
        ]);
        if writing {
            body.extend([LocalGet(2), Call(b.names["closure-property-set"])]);
        } else {
            body.push(Call(b.names["closure-property-get"]));
        }
        body.extend([Return, End]);
        if !writing {
            body.push(LocalGet(1));
            name(&mut body, "toString");
            body.extend([
                Call(equal),
                If(BlockType::Empty),
                sentinel_value(NIL),
                RefFunc(fn_to_string),
                I32Const(0),
                I32Const(0),
                Call(b.names["closure-new"]),
                Return,
                End,
            ]);
        }
        reject_host_names(&mut body, equal, INHERITED_NAMES);
        reject_host_names(
            &mut body,
            equal,
            &[
                "prototype",
                "length",
                "name",
                "caller",
                "arguments",
                "call",
                "apply",
                "bind",
            ],
        );
        guard(&mut body, payload, ARGS);
        array(&mut body, payload);
        body.extend([ArrayLen, I32Const(3), I32Ne, If(BlockType::Empty)]);
        nominal::error(&mut body);
        body.push(End);
        array(&mut body, payload);
        body.extend([
            I32Const(1),
            ArrayGet(ARGS),
            LocalSet(table),
            LocalGet(table),
            LocalGet(normalized),
            I32Const(2),
            Call(find),
            LocalSet(slot),
            LocalGet(slot),
            I32Const(0),
            I32GeS,
            If(BlockType::Empty),
        ]);
        array(&mut body, table);
        body.extend([LocalGet(slot), I32Const(1), I32Add]);
        if writing {
            body.extend([LocalGet(2), ArraySet(ARGS), LocalGet(2), Return]);
        } else {
            body.extend([ArrayGet(ARGS), Return]);
        }
        body.push(End);
        if writing {
            array(&mut body, table);
            body.extend([
                ArrayLen,
                LocalTee(slot),
                I32Const(arrays::MAX_LENGTH - 2),
                I32GtU,
                If(BlockType::Empty),
            ]);
            nominal::error(&mut body);
            body.extend([
                End,
                LocalGet(slot),
                I32Const(2),
                I32Add,
                ArrayNewDefault(ARGS),
                LocalSet(fresh),
            ]);
            array(&mut body, fresh);
            body.push(I32Const(0));
            array(&mut body, table);
            body.extend([
                I32Const(0),
                LocalGet(slot),
                ArrayCopy {
                    array_type_index_dst: ARGS,
                    array_type_index_src: ARGS,
                },
            ]);
            array(&mut body, fresh);
            body.extend([LocalGet(slot), LocalGet(normalized), ArraySet(ARGS)]);
            array(&mut body, fresh);
            body.extend([
                LocalGet(slot),
                I32Const(1),
                I32Add,
                LocalGet(2),
                ArraySet(ARGS),
            ]);
            array(&mut body, payload);
            body.extend([
                I32Const(1),
                LocalGet(fresh),
                ArraySet(ARGS),
                LocalGet(2),
                Return,
            ]);
        } else {
            body.push(sentinel_value(NIL));
            body.push(Return);
        }
        body.push(End);

        // An array has no named properties, as Clojure's have none (#425):
        // alength reads its length.
        body.extend([
            LocalGet(0),
            Call(b.names["packed-array?"]),
            If(BlockType::Empty),
        ]);
        nominal::error(&mut body);
        body.push(End);
        // A string provides its UTF-16 length.
        body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(STRING)),
            If(BlockType::Empty),
        ]);
        if writing {
            nominal::error(&mut body);
        } else {
            body.push(LocalGet(1));
            name(&mut body, "length");
            body.extend([
                Call(equal),
                If(BlockType::Empty),
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(STRING)),
                ArrayLen,
                Call(b.names["long-box-u32"]),
                Return,
                End,
            ]);
            body.push(LocalGet(1));
            name(&mut body, "charCodeAt");
            body.extend([
                Call(equal),
                If(BlockType::Empty),
                Call(b.names["string-char-code-at-method"]),
                Return,
                End,
            ]);
            body.push(LocalGet(1));
            name(&mut body, "charAt");
            body.extend([
                Call(equal),
                If(BlockType::Empty),
                Call(b.names["string-char-at-method"]),
                Return,
                End,
            ]);
            reject_host_names(&mut body, equal, INHERITED_NAMES);
            body.push(sentinel_value(NIL));
            body.push(Return);
        }
        body.push(End);
        body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(7)),
            If(BlockType::Empty),
        ]);
        checked_slot(b, &mut body, find, payload, table);
        body.extend([
            LocalSet(slot),
            LocalGet(slot),
            I32Const(0),
            I32GeS,
            If(BlockType::Empty),
        ]);
        body.extend([LocalGet(0), LocalGet(slot)]);
        if writing {
            body.extend([LocalGet(2), Call(b.names["object-field-set"]), LocalGet(2), Return]);
        } else {
            body.extend([Call(b.names["object-field-get"]), Return]);
        }
        body.push(End);
        if writing {
            nominal::error(&mut body); // Dynamic extra instance fields are not implemented.
        } else {
            structure(&mut body, 0, 7, 0);
            body.extend([
                LocalGet(1),
                Call(b.names["object-method-key"]),
                LocalSet(fresh),
                LocalGet(fresh),
                sentinel_value(NIL),
                RefEq,
                I32Eqz,
                If(BlockType::Empty),
            ]);
            structure(&mut body, 0, 7, 0);
            body.extend([
                LocalGet(fresh),
                Call(b.names["protocol-method-get"]),
                LocalSet(fresh),
                LocalGet(fresh),
                sentinel_value(NIL),
                RefEq,
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(fresh),
                Return,
                End,
                End,
            ]);
            reject_host_names(&mut body, equal, INHERITED_NAMES);
            body.push(sentinel_value(NIL));
            body.push(Return);
        }
        body.push(End);
        // Nil throws; other unsupported owner shapes stay explicit.
        missing(b, &mut body);
        b.function_with_locals(
            if writing {
                "named-property-set"
            } else {
                "named-property-get"
            },
            if writing {
                &[VALUE, VALUE, VALUE]
            } else {
                &[VALUE, VALUE]
            },
            &[VALUE],
            &[(2, VALUE), (1, ValType::I32), (2, VALUE)],
            &body,
        );
    }
    vec![fn_to_string]
}

/// Throw for an owner without the member named by parameter 1.
fn missing(b: &Builder, body: &mut Vec<Instruction<'static>>) {
    name(body, ".");
    body.extend([LocalGet(1), Call(b.names["string-concat"]), LocalGet(0), Call(b.names["missing-method"]), Unreachable]);
}

/// Check the descriptor and payload together before permitting a storage operation.
/// The caller has already guarded the receiver and name types.
fn checked_slot(
    b: &Builder,
    body: &mut Vec<Instruction<'static>>,
    find: u32,
    payload: u32,
    table: u32,
) {
    structure(body, 0, 7, 1);
    body.push(LocalSet(payload));
    structure(body, 0, 7, 0);
    body.extend([
        StructGet {
            struct_type_index: DESCRIPTOR,
            field_index: 1,
        },
        LocalSet(table),
    ]);
    guard(body, payload, ARGS);
    guard(body, table, ARGS);
    array(body, payload);
    body.push(ArrayLen);
    array(body, table);
    body.extend([ArrayLen, I32Ne, If(BlockType::Empty),
        LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::VAR), I32Sub,
        I32Const(1), I32LeU,
        LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::VAR_UNBOUND), I32Sub,
        I32Const(2), I32LeU, I32Or, I32Eqz, If(BlockType::Empty)]);
    nominal::error(body);
    body.extend([End, End, LocalGet(table)]);
    find_field(body, find);
}

pub(super) fn cached_members(b: &mut Builder, normalize: u32, find: u32) {
    // A function's own named property, such as a constructor's static
    // `EMPTY` or `fromArray`, or null when it has none (#378). A named read
    // of a function returns it: the names it checks first (native kinds,
    // prototype, call, apply and host names) never reach the table, whose
    // writes bump the protocol epoch.
    let null = || Instruction::RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq });
    let mut body = vec![];
    let absent = |body: &mut Vec<Instruction<'static>>| body.extend([Instruction::If(BlockType::Empty), null(), Instruction::Return, Instruction::End]);
    body.extend([Instruction::LocalGet(0), Instruction::RefTestNonNull(HeapType::Concrete(4)), Instruction::I32Eqz]);
    absent(&mut body);
    body.extend([Instruction::LocalGet(1), Instruction::RefTestNonNull(HeapType::Concrete(STRING)), Instruction::I32Eqz]);
    absent(&mut body);
    body.extend([Instruction::LocalGet(1), Instruction::Call(normalize), Instruction::LocalTee(3), Instruction::RefTestNonNull(HeapType::I31)]);
    absent(&mut body);
    body.extend([Instruction::LocalGet(0), Instruction::Call(b.names["closure-property-fields"]), Instruction::LocalTee(2),
        Instruction::RefTestNonNull(HeapType::Concrete(ARGS)), Instruction::I32Eqz]);
    absent(&mut body);
    body.extend([Instruction::LocalGet(2), Instruction::RefCastNonNull(HeapType::Concrete(ARGS)), Instruction::ArrayLen,
        Instruction::I32Const(3), Instruction::I32Ne]);
    absent(&mut body);
    body.extend([
        Instruction::LocalGet(2), Instruction::RefCastNonNull(HeapType::Concrete(ARGS)), Instruction::I32Const(1),
        Instruction::ArrayGet(ARGS), Instruction::LocalTee(2), Instruction::LocalGet(3), Instruction::I32Const(2),
        Instruction::Call(find), Instruction::LocalTee(4), Instruction::I32Const(0), Instruction::I32LtS,
    ]);
    absent(&mut body);
    body.extend([
        Instruction::LocalGet(2), Instruction::RefCastNonNull(HeapType::Concrete(ARGS)), Instruction::LocalGet(4),
        Instruction::I32Const(1), Instruction::I32Add, Instruction::ArrayGet(ARGS),
    ]);
    b.function_with_locals("closure-named-get", &[VALUE, VALUE], &[VALUE], &[(2, VALUE), (1, ValType::I32)], &body);
    // A descriptor's own Object method named `name`, or nil (#378): what
    // named-property-get returns for an instance's non-field name
    // before instance-owned properties. It depends only on the descriptor and
    // its method table, whose writes bump the protocol epoch, so call sites
    // may cache it.
    b.function_with_locals(
        "descriptor-method-get",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &[
            Instruction::LocalGet(0),
            Instruction::LocalGet(1),
            Instruction::Call(b.names["object-method-key"]),
            Instruction::LocalTee(2),
            sentinel_value(NIL),
            Instruction::RefEq,
            Instruction::If(BlockType::Result(VALUE)),
            sentinel_value(NIL),
            Instruction::Else,
            Instruction::LocalGet(0),
            Instruction::LocalGet(2),
            Instruction::Call(b.names["protocol-method-get"]),
            Instruction::End,
        ],
    );
}
