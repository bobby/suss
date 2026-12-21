//! Universal closure invocation and the out-of-line IFn call paths.
use super::*;


pub(super) struct Universal {
    pub invoke: u32,
    pub entries: Vec<u32>,
}

pub(super) fn universal(b: &mut Builder) -> Universal {
    use Instruction::*;
    let closure_environment = closure_properties::functions(b);
    let arity_throw = arity_throw(b);
    // A universal closure: the shared universal code struct, no properties
    // until one is set, an unassigned UID, then its environment, function and
    // arity range.
    b.function(
        "closure-new",
        &[VALUE, reference(INVOKE), ValType::I32, ValType::I32],
        &[VALUE],
        &[
            GlobalGet(UNIVERSAL_CODE_GLOBAL),
            sentinel_value(NIL),
            I32Const(0), // Identity UID: private unassigned marker.
            RefI31,
            LocalGet(0),
            LocalGet(1),
            LocalGet(2),
            LocalGet(3),
            StructNew(UNIVERSAL),
        ],
    );
    let closure = HeapType::Concrete(UNIVERSAL);
    let args = HeapType::Concrete(ARGS);
    // Calling a name a failed `def` or `declare` left unbound is Clojure's
    // unbound-fn error, not a non-function's (#288).
    let mut invoke = vec![
        LocalGet(0),
        sentinel_value(UNDEFINED),
        RefEq,
        If(BlockType::Empty),
        GlobalGet(2),
    ];
    let units: Vec<_> = "Attempting to call unbound fn".encode_utf16().collect();
    invoke.extend(units.iter().map(|unit| I32Const(*unit as i32)));
    invoke.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: units.len() as u32,
        },
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Throw(0),
        End,
    ]);
    for (local, kind, descriptor, message) in [
        (0, HeapType::Concrete(CLOSURE), 2, "Not callable"),
        (1, args, 3, "Invalid argument array"),
    ] {
        invoke.extend([
            LocalGet(local),
            RefTestNonNull(kind),
            I32Eqz,
            If(BlockType::Empty),
            GlobalGet(descriptor),
        ]);
        let units: Vec<_> = message.encode_utf16().collect();
        invoke.extend(units.iter().map(|unit| I32Const(*unit as i32)));
        invoke.extend([
            ArrayNewFixed {
                array_type_index: STRING,
                array_size: units.len() as u32,
            },
            sentinel_value(NIL),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(8),
            Throw(0),
            End,
        ]);
    }
    // Any other closure takes its spread entry, with no unrealized rest.
    invoke.extend([
        LocalGet(0),
        RefTestNonNull(closure),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        LocalGet(1),
        RefCastNonNull(args),
        sentinel_value(NIL),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
        StructGet { struct_type_index: CODE, field_index: CODE_SPREAD },
        ReturnCallRef(SPREAD),
        End,
    ]);
    invoke.extend([
        LocalGet(1),
        RefCastNonNull(args),
        ArrayLen,
        LocalGet(0),
        RefCastNonNull(closure),
        StructGet {
            struct_type_index: UNIVERSAL,
            field_index: UNIVERSAL_MIN,
        },
        I32LtU,
        LocalGet(0),
        RefCastNonNull(closure),
        StructGet {
            struct_type_index: UNIVERSAL,
            field_index: UNIVERSAL_MAX,
        },
        I32Const(-1),
        I32Ne,
        LocalGet(1),
        RefCastNonNull(args),
        ArrayLen,
        LocalGet(0),
        RefCastNonNull(closure),
        StructGet {
            struct_type_index: UNIVERSAL,
            field_index: UNIVERSAL_MAX,
        },
        I32GtU,
        I32And,
        I32Or,
        If(BlockType::Empty),
        LocalGet(0),
        LocalGet(1),
        RefCastNonNull(args),
        ArrayLen,
        Call(arity_throw),
        Drop,
        End,
        LocalGet(0),
        Call(closure_environment),
        LocalGet(1),
        RefCastNonNull(args),
        LocalGet(0),
        RefCastNonNull(closure),
        StructGet {
            struct_type_index: UNIVERSAL,
            field_index: UNIVERSAL_INVOKE,
        },
        ReturnCallRef(INVOKE),
    ]);
    let message: Vec<_> = "Wrong arity".encode_utf16().collect();
    let mut arity_error = vec![GlobalGet(0)];
    arity_error.extend(message.iter().map(|unit| I32Const(*unit as i32)));
    arity_error.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: message.len() as u32,
        },
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Throw(0),
    ]);
    b.function("arity-error", &[], &[VALUE], &arity_error);
    let generic_invoke = b.function("invoke", &[VALUE, VALUE], &[VALUE], &invoke);
    // The universal code struct's entries pack their arguments for `invoke`,
    // which checks the universal closure's arity range. Its spread entry takes
    // realized arguments only until `apply` passes an unrealized rest.
    let mut universal_entries = vec![];
    for k in 0..=MAX_FIXED {
        let mut body = vec![LocalGet(0)];
        body.extend((1..=k).map(LocalGet));
        body.extend([ArrayNewFixed { array_type_index: ARGS, array_size: k }, ReturnCall(generic_invoke)]);
        universal_entries.push(b.typed(CALL + k, &[], &body));
    }
    let mut body = vec![LocalGet(2), RefIsNull, I32Eqz, If(BlockType::Empty)];
    nominal::error(&mut body);
    body.extend([End, LocalGet(0), LocalGet(1), ReturnCall(generic_invoke)]);
    universal_entries.push(b.typed(SPREAD, &[], &body));
    b.names.insert("universal-spread".to_owned(), *universal_entries.last().unwrap());
    for k in 0..=MAX_FIXED {
        let index = b.typed(CALL + k, &[], &[LocalGet(0), I32Const(k as i32), ReturnCall(arity_throw)]);
        b.names.insert(ARITY_ERROR_EXPORTS[k as usize].to_owned(), index);
        b.exports.export(ARITY_ERROR_EXPORTS[k as usize], ExportKind::Func, index);
    }

    Universal { invoke: generic_invoke, entries: universal_entries }
}

pub(super) fn callable(b: &mut Builder, generic_invoke: u32) {
    use Instruction::*;
    // The out-of-line call path (ADR-0004). A closure is invoked; any other
    // callee is bound through IFn's `-invoke` key for its signature arity,
    // which core registers as it declares IFn, as the call site's own
    // protocol path did; without a key, `invoke` reports Clojure's
    // unbound-fn or not-callable error.
    let keys = CALLABLE_KEYS_GLOBAL;
    // The marker lives in slot zero, separate from the signature keys.
    // This works before the apply callbacks are installed, including in
    // bare fragments that never bootstrap core.
    b.function("callable-marker-test", &[VALUE], &[ValType::I32], &[
        GlobalGet(keys), RefIsNull,
        If(BlockType::Result(ValType::I32)), I32Const(0),
        Else,
        GlobalGet(keys), RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0), ArrayGet(ARGS), LocalGet(0),
        Call(b.names["protocol-marker-satisfies"]),
        End,
    ]);
    // Wasmtime compiles a `throw` as a call that preserves no register, so a
    // function holding one saves every callee-saved register on each entry
    // (#801). Compiled code calls this instead, which costs only the throw.
    b.function("throw-value", &[VALUE], &[], &[LocalGet(0), Throw(0)]);
    let mut body = vec![
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Const(1),
        I32Add,
        LocalSet(2),
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        GlobalGet(keys),
        RefIsNull,
        I32Or,
        LocalGet(2),
        I32Const(CALLABLE_KEY_COUNT),
        I32GeU,
        I32Or,
        If(BlockType::Empty),
        LocalGet(0),
        LocalGet(1),
        ReturnCall(generic_invoke),
        End,
        GlobalGet(keys),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(2),
        ArrayGet(ARGS),
        LocalTee(3),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(0),
        LocalGet(1),
        ReturnCall(generic_invoke),
        End,
        LocalGet(0),
        LocalGet(3),
        Call(b.names["callable-bind"]),
        LocalGet(1),
        ReturnCall(generic_invoke),
    ];
    let call_spread = b.function_with_locals("call-spread", &[VALUE, VALUE], &[VALUE], &[(1, ValType::I32), (1, VALUE)], &body);
    let method_get = b.names["protocol-method-get"];
    for k in 0..=MAX_FIXED {
        let mut body = vec![];
        let mut locals = vec![];
        if k < MAX_FIXED {
            // An object callee (#445): its type's `-invoke` method for k + 1
            // operands, from the cache while the protocol epoch holds, is
            // called with the object and the arguments, as `callable-bind`
            // and `invoke` would call it, with no argument array or bound
            // closure. Anything else, or an object with no such method,
            // takes the spread path and its errors.
            let (descriptor, method, entry) = (k + 1, k + 2, k + 3);
            let entry_type = RefType { nullable: true, heap_type: HeapType::Concrete(CALL + k + 1) };
            locals = vec![(2, VALUE), (1, ValType::Ref(entry_type))];
            // A map called with a key, or a key and a not-found value, reads
            // as `get` does, through `map-lookup` (#467); anything it doesn't
            // answer, undefined, takes the object call below.
            if k == 1 || k == 2 {
                body.extend([LocalGet(0), LocalGet(1), I32Const(0)]);
                body.push(if k == 1 { sentinel_value(NIL) } else { LocalGet(2) });
                body.extend([
                    Call(b.names["map-lookup"]),
                    LocalTee(descriptor),
                    sentinel_value(UNDEFINED),
                    RefEq,
                    I32Eqz,
                    If(BlockType::Empty),
                    LocalGet(descriptor),
                    Return,
                    End,
                ]);
            }
            body.extend([
                Block(BlockType::Empty),
                LocalGet(0),
                RefTestNonNull(HeapType::Concrete(OBJECT)),
                I32Eqz,
                BrIf(0),
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(OBJECT)),
                StructGet { struct_type_index: OBJECT, field_index: 0 },
                LocalSet(descriptor),
            ]);
            for way in 0..OBJECT_CALL_WAYS {
                let base = object_call_way(k, way);
                body.extend([
                    GlobalGet(base),
                    LocalGet(descriptor),
                    RefEq,
                    GlobalGet(base + 1),
                    GlobalGet(PROTOCOL_EPOCH_GLOBAL),
                    I32Eq,
                    I32And,
                    If(BlockType::Empty),
                    GlobalGet(base + 2),
                ]);
                body.extend((0..=k).map(LocalGet));
                body.extend([GlobalGet(base + 3), RefAsNonNull, ReturnCallRef(CALL + k + 1), End]);
            }
            body.extend([
                GlobalGet(keys),
                RefIsNull,
                BrIf(0),
                GlobalGet(keys),
                RefCastNonNull(HeapType::Concrete(ARGS)),
                I32Const(k as i32 + 1),
                ArrayGet(ARGS),
                LocalTee(method),
                RefIsNull,
                BrIf(0),
                LocalGet(descriptor),
                LocalGet(method),
                Call(method_get),
                LocalTee(method),
                RefTestNonNull(HeapType::Concrete(CLOSURE)),
                I32Eqz,
                BrIf(0),
                LocalGet(method),
                RefCastNonNull(HeapType::Concrete(CLOSURE)),
                StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
                StructGet { struct_type_index: CODE, field_index: CODE_ENTRY + k + 1 },
                LocalSet(entry),
            ]);
            let next = object_call_way(k, OBJECT_CALL_WAYS);
            for way in 0..OBJECT_CALL_WAYS {
                let base = object_call_way(k, way);
                body.extend([
                    GlobalGet(next),
                    I32Const(way as i32),
                    I32Eq,
                    If(BlockType::Empty),
                    LocalGet(descriptor),
                    GlobalSet(base),
                    GlobalGet(PROTOCOL_EPOCH_GLOBAL),
                    GlobalSet(base + 1),
                    LocalGet(method),
                    GlobalSet(base + 2),
                    LocalGet(entry),
                    GlobalSet(base + 3),
                    End,
                ]);
            }
            body.extend([
                GlobalGet(next),
                I32Const(1),
                I32Add,
                I32Const(OBJECT_CALL_WAYS as i32 - 1),
                I32And,
                GlobalSet(next),
                LocalGet(method),
            ]);
            body.extend((0..=k).map(LocalGet));
            body.extend([LocalGet(entry), RefAsNonNull, ReturnCallRef(CALL + k + 1), End]);
        }
        body.extend((0..=k).map(LocalGet));
        body.extend([ArrayNewFixed { array_type_index: ARGS, array_size: k }, ReturnCall(call_spread)]);
        b.function_with_locals(CALL_EXPORTS[k as usize], &vec![VALUE; k as usize + 1], &[VALUE], &locals, &body);
    }
    // `(defprotocol IFn …)` registers `-invoke`'s key for each signature arity.
    body = vec![
        GlobalGet(keys),
        RefIsNull,
        If(BlockType::Empty),
        sentinel_value(NIL),
        I32Const(CALLABLE_KEY_COUNT),
        ArrayNew(ARGS),
        GlobalSet(keys),
        End,
        LocalGet(0),
        RefTestNonNull(HeapType::I31),
        I32Eqz,
        If(BlockType::Empty),
    ];
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalTee(2),
        I32Const(CALLABLE_KEY_COUNT),
        I32GeU,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        GlobalGet(keys),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(2),
        LocalGet(1),
        ArraySet(ARGS),
        sentinel_value(NIL),
    ]);
    b.function_with_locals("callable-key-register", &[VALUE, VALUE], &[VALUE], &[(1, ValType::I32)], &body);
}

/// `fn-fixed-arity?(value)` (#466): whether the value is a fn whose arities
/// are all fixed, as its code struct's maximum arity, -1 for a variadic one,
/// says. A universal closure keeps its range elsewhere and answers false, as
/// does anything that isn't a closure.
pub(super) fn fn_fixed_arity(b: &mut Builder) {
    use Instruction::*;
    let code = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        If(BlockType::Result(ValType::I32)),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
        LocalTee(1),
        GlobalGet(UNIVERSAL_CODE_GLOBAL),
        RefEq,
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
        Else,
        LocalGet(1),
        StructGet { struct_type_index: CODE, field_index: CODE_MAX },
        I32Const(0),
        I32GeS,
        End,
        Else,
        I32Const(0),
        End,
    ];
    let code_type = ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(CODE) });
    b.function_with_locals("fn-fixed-arity?", &[VALUE], &[ValType::I32], &[(1, code_type)], &code);
}

/// Closure call sites (#378) hold their last callee and its entry for k
/// arguments in two globals. `call-fallback-k`, an entry, calls `call-k`: a
/// site starts with it, and caches it for any callee that is not a closure.
/// `call-entry-k(f)` is the entry a site caches for `f`: a closure's entry is
/// a function reference read from its code struct, an out-of-line host call
/// in wasmtime that a global read is not. Returns the fallbacks, which
/// `ref.func` names.
pub(super) fn call_site_functions(b: &mut Builder) -> Vec<u32> {
    use Instruction::*;
    let mut fallbacks = vec![];
    for k in 0..=MAX_FIXED {
        let mut code: Vec<_> = (0..=k).map(LocalGet).collect();
        code.push(ReturnCall(b.names[CALL_EXPORTS[k as usize]]));
        let fallback = b.typed(CALL + k, &[], &code);
        b.names.insert(CALL_FALLBACK_EXPORTS[k as usize].to_owned(), fallback);
        b.exports.export(CALL_FALLBACK_EXPORTS[k as usize], ExportKind::Func, fallback);
        fallbacks.push(fallback);
        let code = vec![
            Block(BlockType::Result(VALUE)),
            LocalGet(0),
            BrOnCastFail {
                relative_depth: 0,
                from_ref_type: RefType::EQREF,
                to_ref_type: RefType { nullable: false, heap_type: HeapType::Concrete(CLOSURE) },
            },
            StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
            StructGet { struct_type_index: CODE, field_index: CODE_ENTRY + k },
            Return,
            End,
            Drop,
            RefFunc(fallback),
        ];
        b.function(CALL_ENTRY_EXPORTS[k as usize], &[VALUE], &[reference(CALL + k)], &code);
    }
    fallbacks
}

/// `arity-throw(closure, count)`: throws Clojure's arity error, "Wrong number
/// of args (count) passed to: name", with the arity descriptor. The name is the
/// code struct's, else the closure's display name, else "fn". Self-contained,
/// as it precedes the runtime's string functions.
fn arity_throw(b: &mut Builder) -> u32 {
    use Instruction::*;
    let string = HeapType::Concrete(STRING);
    let constant = |text: &str| {
        let units: Vec<_> = text.encode_utf16().collect();
        let mut code: Vec<Instruction<'static>> = units.iter().map(|unit| I32Const(*unit as i32)).collect();
        code.push(ArrayNewFixed { array_type_index: STRING, array_size: units.len() as u32 });
        code
    };
    // Params: 0 closure, 1 count. Locals: 2 name, 3 digits, 4 first digit,
    // 5 remaining count, 6 message, 7 write position, 8 prefix, 9 middle.
    let mut body = vec![sentinel_value(NIL), LocalSet(2)];
    body.extend([
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
        StructGet { struct_type_index: CODE, field_index: CODE_NAME },
        LocalSet(2),
        LocalGet(2),
        RefTestNonNull(string),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_PROPERTIES },
        LocalSet(2),
        LocalGet(2),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        If(BlockType::Empty),
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(2),
        ArrayGet(ARGS),
        LocalSet(2),
        End,
        End,
        End,
        // No name, or an anonymous function's empty display name: "fn".
        LocalGet(2),
        RefTestNonNull(string),
        If(BlockType::Result(ValType::I32)),
        LocalGet(2),
        RefCastNonNull(string),
        ArrayLen,
        I32Eqz,
        Else,
        I32Const(1),
        End,
        If(BlockType::Empty),
    ]);
    body.extend(constant("fn"));
    body.extend([LocalSet(2), End]);
    // The count's decimal digits, from the end of a ten-unit buffer.
    body.extend([
        I32Const(10),
        ArrayNewDefault(STRING),
        LocalSet(3),
        I32Const(10),
        LocalSet(4),
        LocalGet(1),
        LocalSet(5),
        Loop(BlockType::Empty),
        LocalGet(4),
        I32Const(1),
        I32Sub,
        LocalSet(4),
        LocalGet(3),
        LocalGet(4),
        LocalGet(5),
        I32Const(10),
        I32RemU,
        I32Const('0' as i32),
        I32Add,
        ArraySet(STRING),
        LocalGet(5),
        I32Const(10),
        I32DivU,
        LocalTee(5),
        BrIf(0),
        End,
    ]);
    body.extend(constant("Wrong number of args ("));
    body.push(LocalSet(8));
    body.extend(constant(") passed to: "));
    body.push(LocalSet(9));
    // Length: prefix, digits, middle, name.
    body.extend([
        LocalGet(8), ArrayLen,
        I32Const(10), LocalGet(4), I32Sub, I32Add,
        LocalGet(9), ArrayLen, I32Add,
        LocalGet(2), RefCastNonNull(string), ArrayLen, I32Add,
        ArrayNewDefault(STRING),
        LocalSet(6),
        I32Const(0),
        LocalSet(7),
    ]);
    // Copy each piece at the write position: (source, start, length).
    let pieces: [(Vec<Instruction<'static>>, Vec<Instruction<'static>>, Vec<Instruction<'static>>); 4] = [
        (vec![LocalGet(8)], vec![I32Const(0)], vec![LocalGet(8), ArrayLen]),
        (vec![LocalGet(3)], vec![LocalGet(4)], vec![I32Const(10), LocalGet(4), I32Sub]),
        (vec![LocalGet(9)], vec![I32Const(0)], vec![LocalGet(9), ArrayLen]),
        (vec![LocalGet(2), RefCastNonNull(string)], vec![I32Const(0)], vec![LocalGet(2), RefCastNonNull(string), ArrayLen]),
    ];
    for (source, start, length) in pieces {
        body.extend([LocalGet(6), LocalGet(7)]);
        body.extend(source);
        body.extend(start);
        body.extend(length.clone());
        body.push(ArrayCopy { array_type_index_dst: STRING, array_type_index_src: STRING });
        body.push(LocalGet(7));
        body.extend(length);
        body.extend([I32Add, LocalSet(7)]);
    }
    body.extend([
        GlobalGet(0),
        LocalGet(6),
        RefAsNonNull,
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Throw(0),
    ]);
    b.function_with_locals(
        "arity-throw",
        &[VALUE, ValType::I32],
        &[VALUE],
        &[
            (1, VALUE),
            (1, ValType::Ref(RefType { nullable: true, heap_type: string })),
            (2, ValType::I32),
            (1, ValType::Ref(RefType { nullable: true, heap_type: string })),
            (1, ValType::I32),
            (2, ValType::Ref(RefType { nullable: true, heap_type: string })),
        ],
        &body,
    )
}
