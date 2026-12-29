//! Dispatch through the current method table or a captured direct entry.
use super::*;

/// Both routes arrive with the kind-specific value on the stack and saved
/// in the implementation local. Only nil and undefined select the default.
fn default_if_missing(body: &mut Vec<Instruction<'static>>, bound: u32, implementation: u32, property_get: u32) {
    use Instruction::*;
    body.extend([
        sentinel_value(NIL),
        RefEq,
        LocalGet(implementation),
        sentinel_value(UNDEFINED),
        RefEq,
        I32Or,
        If(BlockType::Empty),
        LocalGet(bound),
        I32Const(7),
        Call(property_get),
        LocalSet(implementation),
        End,
    ]);
}

/// Throw for a value that does not implement the method. Its key has its name.
fn missing(b: &Builder, body: &mut Vec<Instruction<'static>>, environment: u32, receiver: u32) {
    use Instruction::*;
    cast_array(body, environment);
    body.extend([
        I32Const(0),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 3 },
        LocalGet(receiver),
        Call(b.names["missing-method"]),
        Unreachable,
    ]);
}

/// The environment holds the method key and the binding to consult on a
/// native miss. The caller has already evaluated and packed the operands.
pub(super) fn ordinary(b: &mut Builder, invoke: u32, method_get: u32, native_invoke: u32, kind: u32, base_kind: u32, property_get: u32) -> u32 {
    use Instruction::*;
    const ENVIRONMENT: u32 = 0;
    const ARGUMENTS: u32 = 1;
    const RECEIVER: u32 = 2;
    const METHOD: u32 = 3;
    const CURRENT_METHOD: u32 = 4;
    const PACKED_ARGUMENTS: u32 = 5;
    const RECEIVER_DESCRIPTOR: u32 = 6;
    // First direct object method, then CURRENT method's specific/default table.
    let mut body = vec![
        LocalGet(ARGUMENTS),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(RECEIVER),
        LocalGet(RECEIVER), Call(b.names["protocol-value-descriptor"]), LocalTee(RECEIVER_DESCRIPTOR), RefIsNull, I32Eqz,
        If(BlockType::Empty), LocalGet(RECEIVER_DESCRIPTOR),
    ];
    // Canonical IFn dispatchers carry an extra next-arity key. Other
    // protocols retain the ordinary receiver-inclusive source signature.
    cast_array(&mut body, ENVIRONMENT);
    body.extend([ArrayLen, I32Const(3), I32Eq, If(BlockType::Result(VALUE))]);
    key(&mut body, 2);
    body.push(Else);
    key(&mut body, 0);
    body.push(End);
    body.extend([
        Call(method_get),
        LocalSet(METHOD),
        LocalGet(METHOD),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        If(BlockType::Empty),
        LocalGet(METHOD),
    ]);
    cast_array(&mut body, ENVIRONMENT);
    body.extend([
        ArrayLen,
        I32Const(3),
        I32Eq,
        If(BlockType::Result(reference(ARGS))),
        LocalGet(RECEIVER),
        LocalGet(ARGUMENTS),
        ArrayLen,
        I32Const(1),
        I32Add,
        ArrayNew(ARGS),
        LocalSet(PACKED_ARGUMENTS),
        LocalGet(PACKED_ARGUMENTS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(1),
        LocalGet(ARGUMENTS),
        I32Const(0),
        LocalGet(ARGUMENTS),
        ArrayLen,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        LocalGet(PACKED_ARGUMENTS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        Else,
        LocalGet(ARGUMENTS),
        End,
    ]);
    body.push(Call(invoke));
    body.extend([Return, End, End]);
    key(&mut body, 1);
    body.extend([
        Call(b.names["binding-get"]),
        LocalSet(CURRENT_METHOD),
        LocalGet(CURRENT_METHOD),
        LocalGet(RECEIVER),
        Call(kind), Call(base_kind),
        Call(property_get),
        LocalSet(METHOD),
        LocalGet(METHOD),
    ]);
    default_if_missing(&mut body, CURRENT_METHOD, METHOD, property_get);
    body.extend([
        LocalGet(METHOD),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    missing(b, &mut body, ENVIRONMENT, RECEIVER);
    body.extend([End, LocalGet(METHOD), LocalGet(ARGUMENTS)]);
    body.push(Call(native_invoke));
    let dispatch = b.count;
    b.functions.function(INVOKE);
    let mut function = Function::new([(5, VALUE)]);
    for instruction in &body {
        function.instruction(instruction);
    }
    function.instruction(&End);
    b.code.function(&function);
    b.count += 1;
    dispatch
}

pub(super) fn fixed(b: &mut Builder, method_get: u32, kind: u32, base_kind: u32, property_get: u32) {
    use Instruction::*;
    // Typed dispatch entries (#355): entry k takes the dispatcher and the k
    // operands, finds the implementation as `dispatch` does, and calls its
    // entry for k operands directly, with no argument array or `invoke`.
    // Params: 0 dispatcher, 1..=k operands; locals: environment, then impl.
    for k in 1..=MAX_FIXED {
        let (environment, implementation, typed, bound, native_kind, receiver_descriptor) = (k + 1, k + 2, k + 3, k + 4, k + 5, k + 6);
        let mut body = vec![
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(UNIVERSAL)),
            StructGet { struct_type_index: UNIVERSAL, field_index: UNIVERSAL_MIN },
            I32Const(k as i32),
            I32Ne,
            If(BlockType::Empty),
            LocalGet(0),
            I32Const(k as i32),
            ReturnCall(b.names["arity-throw"]),
            End,
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(UNIVERSAL)),
            StructGet { struct_type_index: UNIVERSAL, field_index: UNIVERSAL_ENVIRONMENT },
            LocalSet(environment),
            LocalGet(1), Call(b.names["protocol-value-descriptor"]), LocalTee(receiver_descriptor), RefIsNull, I32Eqz,
            If(BlockType::Empty),
        ];
        // The dispatcher caches its last descriptor and method, valid while
        // the protocol epoch is unchanged (#355): environment slots 2 to 4.
        // The receiver is a user object, so its descriptor is its field 0.
        body.extend([LocalGet(receiver_descriptor)]);
        cast_array(&mut body, environment);
        body.extend([I32Const(2), ArrayGet(ARGS), RefEq]);
        cast_array(&mut body, environment);
        body.extend([
            I32Const(4),
            ArrayGet(ARGS),
            RefCastNonNull(HeapType::I31),
            I31GetS,
            GlobalGet(PROTOCOL_EPOCH_GLOBAL),
            I32Eq,
            I32And,
            If(BlockType::Result(VALUE)),
        ]);
        cast_array(&mut body, environment);
        body.extend([I32Const(3), ArrayGet(ARGS), Else, LocalGet(receiver_descriptor)]);
        cast_array(&mut body, environment);
        body.extend([I32Const(0), ArrayGet(ARGS), Call(method_get), LocalSet(implementation)]);
        cast_array(&mut body, environment);
        body.extend([I32Const(2), LocalGet(receiver_descriptor), ArraySet(ARGS)]);
        cast_array(&mut body, environment);
        body.extend([I32Const(3), LocalGet(implementation), ArraySet(ARGS)]);
        cast_array(&mut body, environment);
        body.extend([
            I32Const(4),
            GlobalGet(PROTOCOL_EPOCH_GLOBAL),
            I32Const(0x3fff_ffff),
            I32And,
            RefI31,
            ArraySet(ARGS),
            LocalGet(implementation),
            End,
            LocalSet(implementation),
        ]);
        tail_entry_checked(&mut body, implementation, typed, k);
        body.push(End);
        // A native receiver (#445): the dispatcher also caches the protocol
        // value it read, the receiver's kind and the method found, valid
        // while the protocol epoch is unchanged (environment slots 5 to 8).
        // Extending a native kind writes a closure property, which advances
        // the epoch; redefining the protocol changes the value read.
        cast_array(&mut body, environment);
        body.extend([
            I32Const(1),
            ArrayGet(ARGS),
            Call(b.names["binding-get"]),
            LocalSet(bound),
            LocalGet(1),
            Call(kind),
            LocalSet(native_kind),
        ]);
        cast_array(&mut body, environment);
        body.extend([I32Const(5), ArrayGet(ARGS), LocalGet(bound), RefEq]);
        cast_array(&mut body, environment);
        body.extend([I32Const(6), ArrayGet(ARGS), RefCastNonNull(HeapType::I31), I31GetS, LocalGet(native_kind), I32Eq, I32And]);
        cast_array(&mut body, environment);
        body.extend([
            I32Const(8),
            ArrayGet(ARGS),
            RefCastNonNull(HeapType::I31),
            I31GetS,
            GlobalGet(PROTOCOL_EPOCH_GLOBAL),
            I32Eq,
            I32And,
            If(BlockType::Result(VALUE)),
        ]);
        cast_array(&mut body, environment);
        body.extend([
            I32Const(7),
            ArrayGet(ARGS),
            Else,
            LocalGet(bound),
            LocalGet(native_kind), Call(base_kind),
            Call(property_get),
            LocalTee(implementation),
        ]);
        default_if_missing(&mut body, bound, implementation, property_get);
        body.extend([
            // Only an implementation is cached; a miss reaches the error
            // below on every call.
            LocalGet(implementation),
            RefTestNonNull(HeapType::Concrete(CLOSURE)),
            If(BlockType::Empty),
        ]);
        for (slot, value) in [(5, LocalGet(bound)), (6, LocalGet(native_kind)), (7, LocalGet(implementation))] {
            cast_array(&mut body, environment);
            body.push(I32Const(slot));
            body.push(value);
            if slot == 6 {
                body.push(RefI31);
            }
            body.push(ArraySet(ARGS));
        }
        cast_array(&mut body, environment);
        body.extend([
            I32Const(8),
            GlobalGet(PROTOCOL_EPOCH_GLOBAL),
            I32Const(0x3fff_ffff),
            I32And,
            RefI31,
            ArraySet(ARGS),
            End,
            LocalGet(implementation),
            End,
            LocalSet(implementation),
        ]);
        tail_entry_checked(&mut body, implementation, typed, k);
        missing(b, &mut body, environment, 1);
        let index = b.typed(
            CALL + k,
            &[(2, VALUE), (1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(CLOSURE) })), (1, VALUE), (1, ValType::I32), (1, VALUE)],
            &body,
        );
        b.names.insert(format!("protocol-dispatch-{k}"), index);
    }
}

pub(super) fn live_dispatchers(b: &mut Builder, dispatch: u32) {
    use Instruction::*;
    for (name, count) in [
        ("protocol-live-dispatcher-new", 2u32),
        ("ifn-live-dispatcher-new", 3u32),
    ] {
        let arity_local = count;
        let schema_local = count + 1;
        let mut body = vec![];
        if count == 3 {
            body.extend([
                LocalGet(2),
                RefTestNonNull(HeapType::Concrete(DESCRIPTOR)),
                I32Eqz,
                If(BlockType::Empty),
            ]);
            error(&mut body);
            body.push(End);
        }
        body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(DESCRIPTOR)),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.push(End);
        body.extend([
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
            StructGet {
                struct_type_index: DESCRIPTOR,
                field_index: 1,
            },
            LocalSet(schema_local),
            LocalGet(schema_local),
            RefTestNonNull(HeapType::Concrete(ARGS)),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.extend([
            End,
            LocalGet(1),
            RefTestNonNull(HeapType::Concrete(5)),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.extend([
            End,
            LocalGet(schema_local),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            LocalSet(arity_local),
            LocalGet(arity_local),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.push(End);
        body.extend([LocalGet(0), LocalGet(1)]);
        if count == 3 {
            body.push(LocalGet(2));
        }
        if count == 3 {
            // IFn's dispatchers prepend the receiver; they keep `invoke`.
            body.extend([
                ArrayNewFixed {
                    array_type_index: ARGS,
                    array_size: count,
                },
                RefFunc(dispatch),
                LocalGet(arity_local),
                LocalGet(arity_local),
                Call(b.names["closure-new"]),
            ]);
        } else {
            // A universal closure whose code struct holds the typed dispatch
            // entries; `invoke` still reaches `dispatch` (#355).
            let operands = body.split_off(body.len() - 2);
            body.extend([GlobalGet(DISPATCH_CODE_GLOBAL), sentinel_value(NIL), I32Const(0), RefI31]);
            body.extend(operands);
            // Cache slots: descriptor, method, epoch (none yet); then for a
            // native receiver, protocol value, kind, method, epoch (#445).
            body.extend([sentinel_value(NIL), sentinel_value(NIL), I32Const(-1), RefI31]);
            body.extend([sentinel_value(NIL), I32Const(-1), RefI31, sentinel_value(NIL), I32Const(-1), RefI31]);
            body.extend([
                ArrayNewFixed {
                    array_type_index: ARGS,
                    array_size: count + 7,
                },
                RefFunc(dispatch),
                LocalGet(arity_local),
                LocalGet(arity_local),
                StructNew(UNIVERSAL),
            ]);
        }
        b.function_with_locals(
            name,
            &vec![VALUE; count as usize],
            &[VALUE],
            &[(1, ValType::I32), (1, VALUE)],
            &body,
        );
    }
}
