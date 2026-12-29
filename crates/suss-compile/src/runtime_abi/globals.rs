//! Initialization of shared runtime roots in ABI index order.
use super::*;


/// Function and type indices used in constant initializers and host slots.
pub(super) struct Inputs {
    pub universal_entries: Vec<u32>,
    pub ratio_double_type: u32,
    pub ratio_double: u32,
    pub decimal_double_type: u32,
    pub decimal_double: u32,
    pub decimal_context_type: u32,
    pub native_identity_type: u32,
    pub native_values_type: u32,
    pub async_wake_type: u32,
    pub throw_observer_type: u32,
    pub coercion_types: coercions::Types,
    pub coercion_functions: [u32; 3],
}

pub(super) fn initialize(b: &mut Builder, numeric_stack_top: i32, inputs: Inputs) -> GlobalSection {
    use Instruction::*;
    let Inputs {
        universal_entries, ratio_double_type, ratio_double,
        decimal_double_type, decimal_double, decimal_context_type,
        native_identity_type, native_values_type, async_wake_type, throw_observer_type,
        coercion_types, coercion_functions,
    } = inputs;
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
    i32_root(&mut globals, numeric_stack_top);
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
    nil_root(&mut globals);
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
    // Private Object method tag.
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
    // Reserve the former default receiver slot for ABI stability.
    arrays::append_retired_globals(&mut globals, 1);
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
    // Preserve the indices of subsequent ABI globals.
    arrays::append_retired_globals(&mut globals, 2);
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
    numeric_classes::append_globals(&mut globals);
    type_values::append_globals(&mut globals);
    array_classes::append_globals(&mut globals);
    range_errors::append_globals(&mut globals);
    // The removed JS array methods' slots (#425), kept so later globals and
    // descriptors keep their indices: one own-property root, then below the
    // join stack.
    arrays::append_retired_globals(&mut globals, 1);
    coercions::append_globals(&mut globals, coercion_types, coercion_functions);
    arrays::append_retired_globals(&mut globals, 1);
    string_char_at::append_globals(&mut globals);
    assert_eq!(globals.len(), object_methods::CURRENT_THIS);
    // Append without relocating any existing runtime global or descriptor ID.
    nil_root(&mut globals);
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
    nil_root(&mut globals);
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
        nil_root(&mut globals);
    }
    assert_eq!(globals.len(), PROTOCOL_EPOCH_GLOBAL);
    i32_root(&mut globals, 0);
    assert_eq!(globals.len(), VECTOR_DESCRIPTOR_GLOBAL);
    nil_root(&mut globals);
    assert_eq!(globals.len(), ARRAY_MAP_DESCRIPTOR_GLOBAL);
    for _ in ARRAY_MAP_DESCRIPTOR_GLOBAL..=HASH_SET_DESCRIPTOR_GLOBAL {
        nil_root(&mut globals);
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
            nil_root(&mut globals);
            i32_root(&mut globals, -1);
            nil_root(&mut globals);
            let entry = RefType { nullable: true, heap_type: HeapType::Concrete(CALL + k + 1) };
            globals.global(GlobalType { val_type: ValType::Ref(entry), mutable: true, shared: false }, &ConstExpr::ref_null(entry.heap_type));
        }
        i32_root(&mut globals, 0);
    }
    apply::append_globals(&mut globals, b, &universal_entries);
    chunks::append_globals(&mut globals);
    transient_vectors::append_globals(&mut globals);
    transient_maps::append_globals(&mut globals);
    assert_eq!(globals.len(), MAP_ENTRY_DESCRIPTOR_GLOBAL);
    nil_root(&mut globals);
    ratios::append_global(&mut globals, ratio_double_type, ratio_double);
    decimals::append_global(&mut globals, decimal_double_type, decimal_double,
        decimal_context_type, b.names["decimal-context-impl"]);
    random::append(b, &mut globals);
    evaluation::append(b, &mut globals);
    native_identity::append(&mut globals, native_identity_type);
    native_values::append(&mut globals, native_values_type);
    continuation::append_wake(&mut globals, async_wake_type);
    assert_eq!(globals.len(), MAP_ENTRY_DESCRIPTOR_GLOBAL + 10);
    nil_root(&mut globals);
    b.function("exception-info-install", &[VALUE], &[VALUE], &[LocalGet(0), Call(b.names["constructor-descriptor"]), GlobalSet(MAP_ENTRY_DESCRIPTOR_GLOBAL + 10), sentinel_value(NIL)]);
    throw_observer::append(b, &mut globals, throw_observer_type);
    nil_root(&mut globals);
    missing_methods::append(b, &globals);

    globals
}

fn nil_root(globals: &mut GlobalSection) {
    globals.global(
        GlobalType { val_type: VALUE, mutable: true, shared: false },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
}

fn i32_root(globals: &mut GlobalSection, value: i32) {
    globals.global(
        GlobalType { val_type: ValType::I32, mutable: true, shared: false },
        &ConstExpr::i32_const(value),
    );
}
