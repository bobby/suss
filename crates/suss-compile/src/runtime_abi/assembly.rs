use super::*;

pub(super) fn build_module() -> Runtime {
    use Instruction::*;
    let helper = numeric::helper();
    let numeric_info = helper.info();
    let mut b = Builder {
        signatures: Signatures::new(),
        types: helper.types,
        functions: helper.functions,
        exports: ExportSection::new(),
        code: helper.code,
        count: helper.function_count,
        next_type: helper.type_count,
        names: std::collections::BTreeMap::new(),
    };
    let native_identity_type = native_identity::declare(&mut b);
    let native_values_type = native_values::declare(&mut b);
    let string = HeapType::Concrete(STRING);
    for (name, sentinel) in [("nil", NIL), ("false", FALSE), ("true", TRUE)] {
        b.function(name, &[], &[VALUE], &[sentinel_value(sentinel)]);
    }
    b.function(
        "number-box",
        &[ValType::F64],
        &[VALUE],
        &[LocalGet(0), StructNew(NUMBER)],
    );
    bigints::representation(&mut b);
    let ratio_double_type = ratios::declare(&mut b);
    let (decimal_double_type, decimal_context_type) = decimals::declare(&mut b);
    longs::intrinsics(&mut b);
    numeric::reserve_scratch(&mut b, numeric_info);
    bigints::arithmetic(&mut b, numeric_info);
    bigints::integer_functions(&mut b);
    bigints::division(&mut b);
    bigints::string(&mut b);
    ratios::functions(&mut b);
    let decimal_double = decimals::functions(&mut b, numeric_info);
    longs::arithmetic(&mut b);
    longs::string(&mut b);
    longs::append(&mut b);
    longs::string_hash(&mut b);
    longs::hash_unencoded_chars(&mut b);
    longs::functions(&mut b);
    case_hash::intrinsics(&mut b);
    longs::boxed_subtractions(&mut b);
    longs::parse(&mut b);
    b.function(
        "string-new",
        &[ValType::I32],
        &[VALUE],
        &[LocalGet(0), ArrayNewDefault(STRING)],
    );
    b.function(
        "string-length",
        &[VALUE],
        &[ValType::I32],
        &[LocalGet(0), RefCastNonNull(string), ArrayLen],
    );
    b.function(
        "string-unit",
        &[VALUE, ValType::I32],
        &[ValType::I32],
        &[
            LocalGet(0),
            RefCastNonNull(string),
            LocalGet(1),
            ArrayGetU(STRING),
        ],
    );
    // Checked storage helper: false rejects invalid index/unit without truncation.
    b.function(
        "string-set-unit",
        &[VALUE, ValType::I32, ValType::I32],
        &[ValType::I32],
        &[
            LocalGet(2),
            I32Const(65535),
            I32GtU,
            LocalGet(1),
            LocalGet(0),
            RefCastNonNull(string),
            ArrayLen,
            I32GeU,
            I32Or,
            If(BlockType::Result(ValType::I32)),
            I32Const(0),
            Else,
            LocalGet(0),
            RefCastNonNull(string),
            LocalGet(1),
            LocalGet(2),
            ArraySet(STRING),
            I32Const(1),
            End,
        ],
    );
    b.function(
        "args-new",
        &[ValType::I32],
        &[VALUE],
        &[sentinel_value(NIL), LocalGet(0), ArrayNew(ARGS)],
    );
    let closure_environment = closure_properties::functions(&mut b);
    let arity_throw = arity_throw(&mut b);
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
    b.function(
        "binding-new",
        &[VALUE],
        &[VALUE],
        &[LocalGet(0), I32Const(1), sentinel_value(NIL), StructNew(5)],
    );
    b.function("binding-declare", &[VALUE], &[VALUE], &[
        LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
        LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 1 },
        I32Const(CELL_DECLARED), I32Or,
        StructSet { struct_type_index: BINDING, field_index: 1 }, LocalGet(0),
    ]);
    b.function(
        "binding-unbound",
        &[],
        &[VALUE],
        &[sentinel_value(NIL), I32Const(0), sentinel_value(NIL), StructNew(5)],
    );
    b.function(
        "binding-bound",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(5)),
            StructGet {
                struct_type_index: 5,
                field_index: 1,
            },
            I32Const(CELL_BOUND),
            I32And,
            If(BlockType::Result(VALUE)),
            sentinel_value(TRUE),
            Else,
            sentinel_value(FALSE),
            End,
        ],
    );
    let dynamic_lookup = dynamic::lookup(&mut b);
    let mut binding_get = vec![
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(5)),
        StructGet {
            struct_type_index: 5,
            field_index: 1,
        },
        I32Const(CELL_BOUND),
        I32And,
        I32Eqz,
        If(BlockType::Empty),
        // A real Var interns a nominal Unbound object referencing that Var.
        // Read it without setting CELL_BOUND, including after with-redefs.
        LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 2 }, RefIsNull,
        I32Eqz, If(BlockType::Empty),
        LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 2 }, Return, End,
        GlobalGet(1),
    ];
    let unbound_message: Vec<_> = "Unbound binding".encode_utf16().collect();
    binding_get.extend(unbound_message.iter().map(|unit| I32Const(*unit as i32)));
    binding_get.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: unbound_message.len() as u32,
        },
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Throw(0),
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(5)),
        StructGet {
            struct_type_index: 5,
            field_index: 0,
        },
    ]);
    dynamic::binding_get(&mut b, dynamic_lookup, binding_get);
    let binding_getter_entry = b.typed(INVOKE, &[], &[
        LocalGet(0), ReturnCall(b.names["binding-get"]),
    ]);
    b.function("binding-getter", &[VALUE], &[VALUE], &[
        LocalGet(0), RefFunc(binding_getter_entry), I32Const(0), I32Const(0),
        Call(b.names["closure-new"]),
    ]);
    // Retained upstream Var fixtures can use an ordinary thunk with no native
    // root cell. Its explicit metadata remains authoritative. Native Vars use
    // the compiler-owned universal getter and its actual cell instead.
    let getter_cell = b.function_with_locals("binding-getter-cell", &[VALUE], &[VALUE],
        &[(1, VALUE)], &[
            LocalGet(0), RefTestNonNull(HeapType::Concrete(UNIVERSAL)),
            If(BlockType::Result(VALUE)),
            LocalGet(0), RefCastNonNull(HeapType::Concrete(UNIVERSAL)),
            StructGet { struct_type_index: UNIVERSAL, field_index: UNIVERSAL_ENVIRONMENT },
            LocalTee(1), RefTestNonNull(HeapType::Concrete(BINDING)),
            If(BlockType::Result(VALUE)), LocalGet(1), Else, sentinel_value(NIL), End,
            Else, sentinel_value(NIL), End,
        ]);
    b.function_with_locals("binding-getter-unbound-init!", &[VALUE, VALUE], &[VALUE],
        &[(1, VALUE)], &[
            LocalGet(0), Call(getter_cell), LocalTee(2), RefIsNull,
            If(BlockType::Empty), LocalGet(0), Return, End,
            LocalGet(2), RefCastNonNull(HeapType::Concrete(BINDING)),
            StructGet { struct_type_index: BINDING, field_index: 2 }, RefIsNull,
            If(BlockType::Empty),
            LocalGet(2), RefCastNonNull(HeapType::Concrete(BINDING)), LocalGet(1),
            StructSet { struct_type_index: BINDING, field_index: 2 }, End, LocalGet(0),
        ]);
    b.function_with_locals("binding-getter-macro?", &[VALUE], &[ValType::I32],
        &[(1, VALUE)], &[
            LocalGet(0), Call(getter_cell), LocalTee(1), RefIsNull,
            If(BlockType::Result(ValType::I32)),
            LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::FUNCTION), I32Eq,
            If(BlockType::Result(ValType::I32)),
            LocalGet(0), I32Const(native_values::GETTER_MACRO), I32Const(0), sentinel_value(NIL), sentinel_value(NIL),
            Call(b.names["native-value-operation"]), GlobalGet(TRUE_GLOBAL), RefEq,
            Else, I32Const(1), End, Else,
            LocalGet(1), RefCastNonNull(HeapType::Concrete(BINDING)),
            StructGet { struct_type_index: BINDING, field_index: 1 },
            I32Const(CELL_MACRO), I32And, I32Eqz, I32Eqz, End,
        ]);
    b.function_with_locals("binding-getter-macro-set!", &[VALUE, VALUE], &[VALUE],
        &[(1, VALUE)], &[
            LocalGet(0), Call(getter_cell), LocalTee(2), RefIsNull,
            If(BlockType::Empty),
            LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::FUNCTION), I32Eq,
            If(BlockType::Empty), LocalGet(0), I32Const(native_values::GETTER_MACRO_SET), I32Const(0), LocalGet(1), sentinel_value(NIL),
            Call(b.names["native-value-operation"]), Drop, End,
            LocalGet(0), Return, End,
            LocalGet(2), RefCastNonNull(HeapType::Concrete(BINDING)),
            LocalGet(2), RefCastNonNull(HeapType::Concrete(BINDING)),
            StructGet { struct_type_index: BINDING, field_index: 1 },
            I32Const(!CELL_MACRO), I32And,
            LocalGet(1), GlobalGet(TRUE_GLOBAL), RefEq,
            If(BlockType::Result(ValType::I32)), I32Const(CELL_MACRO), Else, I32Const(0), End,
            I32Or, StructSet { struct_type_index: BINDING, field_index: 1 }, LocalGet(0),
        ]);
    // Anonymous publication tests the same selected dynamic/root cell value
    // as an ordinary read. An unbound root must not be read eagerly, while an
    // active dynamic entry may still provide a value for that root cell.
    b.function_with_locals(
        "binding-defined",
        &[VALUE],
        &[ValType::I32],
        &[(1, VALUE), (1, ValType::I32)],
        &[
            LocalGet(0),
            GlobalGet(dynamic::CURRENT),
            Call(dynamic_lookup),
            LocalSet(2),
            LocalSet(1),
            LocalGet(2),
            I32Const(0),
            I32GeS,
            If(BlockType::Result(ValType::I32)),
            LocalGet(1),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            LocalGet(2),
            ArrayGet(ARGS),
            sentinel_value(UNDEFINED),
            RefEq,
            I32Eqz,
            Else,
            LocalGet(0),
            Call(b.names["binding-bound"]),
            sentinel_value(TRUE),
            RefEq,
            If(BlockType::Result(ValType::I32)),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(5)),
            StructGet {
                struct_type_index: 5,
                field_index: 0,
            },
            sentinel_value(UNDEFINED),
            RefEq,
            I32Eqz,
            Else,
            I32Const(0),
            End,
            End,
        ],
    );
    let binding_restore = dynamic::binding_set(&mut b, dynamic_lookup);
    let mut root_set = vec![
        LocalGet(0), Call(getter_cell), LocalTee(3), RefIsNull,
        If(BlockType::Empty),
        LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::FUNCTION), I32Eq,
        If(BlockType::Empty), LocalGet(0), I32Const(native_values::GETTER_ROOT_SET), I32Const(0), LocalGet(1), LocalGet(2),
        ReturnCall(b.names["native-value-operation"]), End,
    ];
    root_set.extend(numeric::error("Var has no native root binding", 3));
    root_set.push(End);
    root_set.extend(dynamic::import_initialization_guard(3, 1));
    root_set.extend([
        // Var.alterRoot preserves macro metadata, unlike Var.bindRoot.
        LocalGet(3), RefCastNonNull(HeapType::Concrete(BINDING)), LocalGet(1),
        StructSet { struct_type_index: BINDING, field_index: 0 },
        LocalGet(2), GlobalGet(TRUE_GLOBAL), RefEq, If(BlockType::Empty),
        LocalGet(3), RefCastNonNull(HeapType::Concrete(BINDING)), LocalGet(1),
        StructSet { struct_type_index: BINDING, field_index: 2 }, End,
        LocalGet(3), RefCastNonNull(HeapType::Concrete(BINDING)),
        LocalGet(3), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 1 }, I32Const(!(CELL_BOUND | CELL_STAGED_ROOT)), I32And,
        LocalGet(2), GlobalGet(TRUE_GLOBAL), RefEq,
        If(BlockType::Result(ValType::I32)), I32Const(0), Else, I32Const(CELL_BOUND), End,
        I32Or, StructSet { struct_type_index: BINDING, field_index: 1 }, LocalGet(1),
    ]);
    b.function_with_locals("binding-getter-root-set!", &[VALUE; 3], &[VALUE], &[(1, VALUE)], &root_set);
    let mut root_get = vec![
        LocalGet(0), Call(getter_cell), LocalTee(1), RefIsNull,
        If(BlockType::Empty),
        LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::FUNCTION), I32Eq,
        If(BlockType::Empty), LocalGet(0), I32Const(native_values::GETTER_ROOT_GET), I32Const(0), sentinel_value(NIL), sentinel_value(NIL),
        ReturnCall(b.names["native-value-operation"]), End,
    ];
    root_get.extend(numeric::error("Var has no native root binding", 3));
    root_get.extend([
        End, LocalGet(1), Call(b.names["binding-bound"]), GlobalGet(TRUE_GLOBAL), RefEq,
        If(BlockType::Result(VALUE)),
        LocalGet(1), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 0 }, Else,
        LocalGet(1), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 2 }, End,
    ]);
    b.function_with_locals("binding-getter-root-get", &[VALUE], &[VALUE], &[(1, VALUE)], &root_get);
    dynamic::switching(&mut b);
    dynamic::namespace_input_owner(&mut b);
    decimals::late_functions(&mut b);
    let coercion_types = coercions::declare(&mut b);
    let prototype_types = owned_prototypes::declare(&mut b);
    error_constructors::canonical_test_function(&mut b);
    numeric::intrinsics(&mut b, numeric_info, coercion_types);
    let ratio_double = ratios::late_functions(&mut b);
    let primitives = numeric_operands::intrinsics(&mut b);
    extrema::intrinsics(&mut b);
    bitwise::intrinsics(&mut b);
    numeric_hash::intrinsics(&mut b);
    identity_hash::intrinsics(&mut b);
    numeric_classes::functions(&mut b);
    // Casts come before arrays, as packed primitive arrays convert with them.
    let bitwise_functions = bitwise::functions(&mut b);
    decimals::constructor(&mut b);
    decimals::context_constructor(&mut b);
    parse_long::function(&mut b);
    packed_arrays::functions(&mut b);
    let mut arithmetic_functions = arithmetic::functions(&mut b, primitives);
    arithmetic_functions.push(binding_getter_entry);
    arithmetic_functions.extend(arrays::functions(&mut b));
    maps::functions(&mut b);
    chunks::functions(&mut b);
    transient_vectors::functions(&mut b);
    transient_maps::functions(&mut b);
    arithmetic_functions.extend(nominal::functions(&mut b, generic_invoke));
    // Compiler-authored final metadata publication. Metadata normalization and
    // all user expressions have already returned before this primitive runs.
    b.function("var-metadata-define", &[VALUE, VALUE, VALUE, ValType::I32], &[VALUE], &[
        LocalGet(0), LocalGet(3), LocalGet(1), LocalGet(2),
        Call(b.names["native-var-metadata-define"]),
        If(BlockType::Empty), LocalGet(0), Return, End,
        LocalGet(0), I32Const(2), LocalGet(1), Call(b.names["object-field-set"]),
        LocalGet(0), I32Const(0), Call(b.names["object-field-get"]),
        LocalGet(2), Call(b.names["binding-getter-macro-set!"]), Drop, LocalGet(0),
    ]);
    numeric_classes::instance_function(&mut b);
    // The out-of-line call path (ADR-0004). A closure is invoked; any other
    // callee is bound through IFn's `-invoke` key for its signature arity,
    // which core registers as it declares IFn, as the call site's own
    // protocol path did; without a key, `invoke` reports Clojure's
    // unbound-fn or not-callable error.
    let keys = CALLABLE_KEYS_GLOBAL;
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
    keyword_intern(&mut b);
    b.function(
        "keyword-test",
        &[VALUE],
        &[ValType::I32],
        &[
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(7)),
            If(BlockType::Result(ValType::I32)),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(7)),
            StructGet { struct_type_index: 7, field_index: 0 },
            GlobalGet(KEYWORD_DESCRIPTOR_GLOBAL),
            RefEq,
            Else,
            I32Const(0),
            End,
        ],
    );
    let try_invoke = exceptions::functions(&mut b, generic_invoke);
    arithmetic_functions.extend(dynamic::functions(&mut b, binding_restore, try_invoke));
    arithmetic_functions.extend(predicates::functions(&mut b));
    arithmetic_functions.extend(comparisons::functions(&mut b, coercion_types));
    arithmetic_functions.extend(bitwise_functions);
    arithmetic_functions.extend(named_properties::functions(&mut b));
    // `named-field-slot(object, name)`: the index of a nominal object's field
    // with this name in its descriptor's schema, or -1 (#361). Call sites
    // cache it per descriptor, as a schema never changes.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(7)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(-1),
        Return,
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(7)),
        StructGet { struct_type_index: 7, field_index: 0 },
        StructGet { struct_type_index: DESCRIPTOR, field_index: 1 },
        LocalTee(2),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(-1),
        Return,
        End,
        // From the last field: names that munge alike share the last
        // declaration's slot, as property-find answers (#462).
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
        I32Eqz,
        BrIf(1),
        LocalGet(3),
        I32Const(1),
        I32Sub,
        LocalSet(3),
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(3),
        ArrayGet(ARGS),
        LocalGet(1),
        Call(b.names["property-key-equal"]),
        If(BlockType::Empty),
        LocalGet(3),
        Return,
        End,
        Br(0),
        End,
        End,
        I32Const(-1),
    ];
    b.function_with_locals("named-field-slot", &[VALUE, VALUE], &[ValType::I32], &[(1, VALUE), (1, ValType::I32)], &body);
    // Original source error adapter: retain the ABI Error descriptor/message
    // rather than substituting nil, an opaque object or a Wasm trap.
    b.function(
        "language-error-new",
        &[VALUE],
        &[VALUE],
        &[
            GlobalGet(nominal::ERROR_GLOBAL),
            LocalGet(0),
            Call(b.names["coerce-string"]),
            RefCastNonNull(HeapType::Concrete(STRING)),
            sentinel_value(NIL),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(8),
        ],
    );
    // Native Error adapters use rooted descriptor identity. A structurally
    // identical payload with another descriptor is not a language Error.
    let mut error_test = vec![];
    error_constructors::family_test(&b, &mut error_test, 0);
    b.function("language-error-is", &[VALUE], &[ValType::I32], &error_test);
    native_objects::functions(&mut b);
    native_object_properties::primitives(&mut b);
    native_object_properties::functions(&mut b);
    // After named-property-get, which native_object_properties defines.
    named_site_get(&mut b);
    user_named_site_get(&mut b);
    named_site_set(&mut b);
    string_join(&mut b);
    fn_fixed_arity(&mut b);
    arithmetic_functions.extend(native_object_methods::functions(&mut b));
    arithmetic_functions.extend(native_object_factory::functions(&mut b));
    let async_wake_type = r#async::declare_wake(&mut b);
    r#async::intrinsics(&mut b);
    arithmetic_functions.extend(async_library::functions(&mut b));
    arithmetic_functions.extend(primitive_constructors::functions(&mut b));
    let error_callback = error_constructors::callback(&mut b);
    arithmetic_functions.push(error_callback);
    arithmetic_functions.extend(range_errors::functions(&mut b, error_callback));
    error_constructors::functions(&mut b, error_callback);
    arithmetic_functions.extend(error_properties::functions(&mut b));
    let (object_descriptor_functions, object_initialize) = object_descriptors::functions(&mut b);
    arithmetic_functions.extend(object_descriptor_functions);
    arithmetic_functions.extend(exception_info::functions(&mut b));
    type_values::functions(&mut b);
    let prototype_functions = owned_prototypes::functions(&mut b);
    instance_site_test(&mut b);
    arithmetic_functions.extend(call_site_functions(&mut b));
    arithmetic_functions.extend(apply::functions(&mut b));
    *universal_entries.last_mut().expect("universal spread") = b.names["universal-spread"];
    arithmetic_functions.extend(prototype_functions);
    let coercion_functions = coercions::functions(&mut b);
    arithmetic_functions.extend(coercion_functions);
    let mut elements = ElementSection::new();
    elements.declared(Elements::Functions(Cow::Owned(arithmetic_functions)));
    let mut tags = TagSection::new();
    tags.tag(TagType {
        kind: TagKind::Exception,
        func_type_idx: b.next_type,
    });
    b.types.ty().function([VALUE], []);
    // The Macro observer appends a setter after the exception-tag signature.
    b.next_type += 1;
    let mut globals = GlobalSection::new();
    // Separate rooted descriptors: arity, unbound, not callable, invalid arguments.
    for identity in 1..=numeric::ERROR_GLOBALS {
        globals.global(
            GlobalType {
                val_type: reference(DESCRIPTOR),
                mutable: false,
                shared: false,
            },
            &ConstExpr::extended([
                I64Const(identity.into()),
                sentinel_value(NIL),
                sentinel_value(NIL),
                sentinel_value(NIL),
                I32Const(0), // Identity UID, unassigned.
                RefI31,
                sentinel_value(NIL), StructNew(DESCRIPTOR),
            ]),
        );
    }
    // Add an export of the existing root, without adding or relocating globals.
    b.exports.export(NOT_CALLABLE_DESCRIPTOR_EXPORT, ExportKind::Global, 2);
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(numeric_info.stack_top),
    );
    assert_eq!(globals.len(), FALSE_GLOBAL);
    for (name, tag) in SENTINEL_EXPORTS {
        globals.global(
            GlobalType {
                val_type: reference(SENTINEL),
                mutable: false,
                shared: false,
            },
            &ConstExpr::extended([I32Const(tag), StructNew(SENTINEL)]),
        );
        b.exports.export(name, ExportKind::Global, globals.len() - 1);
    }
    // Append after the pinned numeric stack global; never relocate its index.
    globals.global(
        GlobalType {
            val_type: ValType::I64,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i64_const(i64::from(numeric::ERROR_GLOBALS) + 5),
    );
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(i64::from(numeric::ERROR_GLOBALS) + 1),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    // A rooted opaque protocol marker, distinct from booleans and callables.
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            sentinel_value(NIL),
            sentinel_value(NIL),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    let mut info_descriptor = vec![I64Const(i64::from(numeric::ERROR_GLOBALS) + 2)];
    for field in ["message", "data", "cause"] {
        let units: Vec<_> = field.encode_utf16().collect();
        info_descriptor.extend(units.iter().map(|x| I32Const(*x as i32)));
        info_descriptor.push(ArrayNewFixed {
            array_type_index: STRING,
            array_size: units.len() as u32,
        });
    }
    info_descriptor.extend([
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 3,
        },
        I32Const(0),
        ArrayNewDefault(ARGS),
    ]);
    // The type's name, as compiled descriptors carry theirs (#304).
    let name: Vec<_> = "suss.core.ExceptionInfo".encode_utf16().collect();
    info_descriptor.extend(name.iter().map(|x| I32Const(*x as i32)));
    info_descriptor.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: name.len() as u32,
        },
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        sentinel_value(NIL), StructNew(DESCRIPTOR),
    ]);
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended(info_descriptor),
    );
    let mut ordinary_root = vec![I64Const(i64::from(numeric::ERROR_GLOBALS) + 3)];
    for field in ["message", "data", "cause"] {
        let units: Vec<_> = field.encode_utf16().collect();
        ordinary_root.extend(units.iter().map(|x| I32Const(*x as i32)));
        ordinary_root.push(ArrayNewFixed {
            array_type_index: STRING,
            array_size: units.len() as u32,
        });
    }
    ordinary_root.extend([
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 3,
        },
        I32Const(0),
        ArrayNewDefault(ARGS),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        sentinel_value(NIL), StructNew(DESCRIPTOR),
        sentinel_value(UNDEFINED),
        I32Const(3),
        ArrayNew(ARGS),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(7),
    ]);
    globals.global(
        GlobalType {
            val_type: reference(7),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended(ordinary_root),
    );
    // Owner tag for closure environments/properties; identity is reference based.
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    // Private source-array identity; appended without changing old global indices.
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    // Appended private Object method tag and portable implicit-this realm.
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    globals.global(
        GlobalType {
            val_type: reference(7),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(7),
        ]),
    );
    // Private singleton builtin method root; no owners or per-string registry.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        // lazy-root absent marker, compared with nil on first use.
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    // Original owned dynamic data-property storage tag, appended privately.
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    // Lazy shared default Object prototype, owned by the runtime GC root.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        // lazy-root absent marker, compared with nil on first use.
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    // Shared Array.slice function root; no receiver retained.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        // lazy-root absent marker, compared with nil on first use.
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    // Scalar-only UID allocator; no global reference table retains owners.
    globals.global(
        GlobalType {
            val_type: ValType::I64,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i64_const(1),
    );
    r#async::append_descriptor(&mut globals);
    streams::append_globals(&mut globals, r#async::STREAM_GLOBAL_BASE);
    numeric_classes::append_globals(&mut globals);
    type_values::append_globals(&mut globals);
    primitive_constructors::append_globals(&mut globals);
    range_errors::append_globals(&mut globals);
    // The removed JS array methods' slots (#425), kept so later globals and
    // descriptors keep their indices: one own-property root, then below the
    // join stack and three method roots.
    arrays::append_retired_globals(&mut globals, 1);
    coercions::append_globals(&mut globals, coercion_types, coercion_functions);
    arrays::append_retired_globals(&mut globals, 4);
    string_char_at::append_globals(&mut globals);
    owned_prototypes::append_globals(
        &mut globals,
        prototype_types,
        prototype_functions,
        object_initialize,
        b.names["owned-type-error-implementation"],
    );
    assert_eq!(globals.len(), object_methods::CURRENT_THIS);
    // Append without relocating any existing runtime global or descriptor ID.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([GlobalGet(object_methods::DEFAULT_THIS)]),
    );
    assert_eq!(globals.len(), UNIVERSAL_CODE_GLOBAL);
    let mut code = vec![sentinel_value(NIL)];
    code.extend(universal_entries.iter().map(|entry| RefFunc(*entry)));
    // A universal closure holds its own arity range.
    code.extend([I32Const(0), I32Const(-1), StructNew(CODE)]);
    globals.global(
        GlobalType {
            val_type: reference(CODE),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended(code),
    );
    // IFn's registered `-invoke` keys, by signature arity, or null.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    // Protocol dispatchers' code struct (#355): typed entries that dispatch
    // and call the implementation's entry directly.
    assert_eq!(globals.len(), DISPATCH_CODE_GLOBAL);
    let mut code = vec![sentinel_value(NIL), RefFunc(b.names[ARITY_ERROR_EXPORTS[0]])];
    code.extend((1..=MAX_FIXED).map(|k| RefFunc(b.names[&format!("protocol-dispatch-{k}")])));
    code.extend([RefFunc(b.names["universal-spread"]), I32Const(0), I32Const(-1), StructNew(CODE)]);
    globals.global(
        GlobalType {
            val_type: reference(CODE),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended(code),
    );
    // Interned keywords (#361), created on first use, and their descriptor.
    assert_eq!(globals.len(), DISPATCH_CODE_GLOBAL + 1);
    for _ in 0..2 {
        globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::extended([sentinel_value(NIL)]),
        );
    }
    assert_eq!(globals.len(), PROTOCOL_EPOCH_GLOBAL);
    globals.global(
        GlobalType { val_type: ValType::I32, mutable: true, shared: false },
        &ConstExpr::i32_const(0),
    );
    assert_eq!(globals.len(), VECTOR_DESCRIPTOR_GLOBAL);
    globals.global(
        GlobalType { val_type: VALUE, mutable: true, shared: false },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    assert_eq!(globals.len(), ARRAY_MAP_DESCRIPTOR_GLOBAL);
    for _ in ARRAY_MAP_DESCRIPTOR_GLOBAL..=HASH_SET_DESCRIPTOR_GLOBAL {
        globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::extended([sentinel_value(NIL)]),
        );
    }
    assert_eq!(globals.len(), ARITHMETIC_CODE_GLOBAL);
    for name in ["add", "subtract", "multiply", "divide"] {
        let mut code = vec![sentinel_value(NIL)];
        code.extend(universal_entries.iter().enumerate().map(|(k, entry)| {
            RefFunc(match b.names.get(&format!("arithmetic-{name}-{k}")) {
                Some(direct) if k <= 2 => *direct,
                _ if k == MAX_FIXED as usize + 1 => b.names[&format!("apply-{name}-spread")],
                _ => *entry,
            })
        }));
        code.extend([I32Const(0), I32Const(-1), StructNew(CODE)]);
        globals.global(
            GlobalType { val_type: reference(CODE), mutable: false, shared: false },
            &ConstExpr::extended(code),
        );
    }
    assert_eq!(globals.len(), OBJECT_CALL_CACHE_GLOBAL);
    for k in 0..MAX_FIXED {
        for _ in 0..OBJECT_CALL_WAYS {
            globals.global(GlobalType { val_type: VALUE, mutable: true, shared: false }, &ConstExpr::extended([sentinel_value(NIL)]));
            globals.global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }, &ConstExpr::i32_const(-1));
            globals.global(GlobalType { val_type: VALUE, mutable: true, shared: false }, &ConstExpr::extended([sentinel_value(NIL)]));
            let entry = RefType { nullable: true, heap_type: HeapType::Concrete(CALL + k + 1) };
            globals.global(GlobalType { val_type: ValType::Ref(entry), mutable: true, shared: false }, &ConstExpr::ref_null(entry.heap_type));
        }
        globals.global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }, &ConstExpr::i32_const(0));
    }
    apply::append_globals(&mut globals, &b, &universal_entries);
    chunks::append_globals(&mut globals);
    transient_vectors::append_globals(&mut globals);
    transient_maps::append_globals(&mut globals);
    assert_eq!(globals.len(), MAP_ENTRY_DESCRIPTOR_GLOBAL);
    globals.global(
        GlobalType { val_type: VALUE, mutable: true, shared: false },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
    ratios::append_global(&mut globals, ratio_double_type, ratio_double);
    decimals::append_global(&mut globals, decimal_double_type, decimal_double,
        decimal_context_type, b.names["decimal-context-impl"]);
    random::append(&mut b, &mut globals);
    evaluation::append(&mut b, &mut globals);
    native_identity::append(&mut globals, native_identity_type);
    native_values::append(&mut globals, native_values_type);
    r#async::append_wake(&mut globals, async_wake_type);
    b.exports.export("protocol-epoch", ExportKind::Global, PROTOCOL_EPOCH_GLOBAL);
    b.exports
        .export("dynamic-frame", ExportKind::Global, dynamic::CURRENT);
    b.exports
        .export("numeric-scratch-memory", ExportKind::Memory, 0);
    b.exports.export(
        "numeric-stack-pointer",
        ExportKind::Global,
        numeric_info.stack_global,
    );
    b.exports.export("language-exception", ExportKind::Tag, 0);
    let mut runtime = Module::new();
    runtime
        .section(&b.types)
        .section(&b.functions)
        .section(&helper.memory)
        .section(&tags)
        .section(&globals)
        .section(&b.exports)
        .section(&elements)
        .section(&b.code)
        .section(&helper.data)
        .section(&Manifest::default().section());
    // Function names for profilers, as emitted modules give them (#443).
    if function_names_wanted() {
        let mut named: Vec<_> = b.names.iter().map(|(name, index)| (*index, name.clone())).collect();
        named.sort();
        named.dedup_by_key(|(index, _)| *index);
        let mut map = wasm_encoder::NameMap::new();
        for (index, name) in &named {
            map.append(*index, name);
        }
        let mut section = wasm_encoder::NameSection::new();
        section.functions(&map);
        runtime.section(&section);
    }
    Runtime { bytes: runtime.finish(), signatures: b.signatures }
}
