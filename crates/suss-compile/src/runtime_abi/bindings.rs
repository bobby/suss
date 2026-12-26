//! Binding cells, native Var access, and metadata publication.
use super::*;


pub(super) struct Entries {
    pub getter: u32,
    pub restore: u32,
}

pub(super) fn functions(b: &mut Builder) -> Entries {
    use Instruction::*;
    b.function(
        "binding-new",
        &[VALUE],
        &[VALUE],
        &[LocalGet(0), I32Const(1), sentinel_value(NIL), StructNew(5)],
    );
    b.function("binding-eligible", &[VALUE], &[VALUE], &[
        LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
        StructGet { struct_type_index: BINDING, field_index: 1 },
        I32Const(CELL_BINDABLE), I32And, If(BlockType::Result(VALUE)),
        sentinel_value(TRUE), Else, sentinel_value(FALSE), End,
    ]);
    for (name, mask, operation) in [
        ("binding-enable", CELL_BINDABLE, I32Or),
        ("binding-disable", !CELL_BINDABLE, I32And),
    ] {
        b.function(name, &[VALUE], &[VALUE], &[
            LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
            LocalGet(0), RefCastNonNull(HeapType::Concrete(BINDING)),
            StructGet { struct_type_index: BINDING, field_index: 1 },
            I32Const(mask), operation,
            StructSet { struct_type_index: BINDING, field_index: 1 }, LocalGet(0),
        ]);
    }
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
    let dynamic_lookup = dynamic::lookup(b);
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
        Call(THROW_FUNCTION), Unreachable,
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(5)),
        StructGet {
            struct_type_index: 5,
            field_index: 0,
        },
    ]);
    dynamic::binding_get(b, dynamic_lookup, binding_get);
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
    // Eligibility is a cell flag. Mutating Var metadata cannot enable it.
    b.function_with_locals("binding-getter-eligible?", &[VALUE], &[VALUE],
        &[(1, VALUE)], &[
            LocalGet(0), Call(getter_cell), LocalTee(1), RefIsNull,
            If(BlockType::Result(VALUE)), sentinel_value(FALSE),
            Else, LocalGet(1), Call(b.names["binding-eligible"]), End,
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
    let binding_restore = dynamic::binding_set(b, dynamic_lookup);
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
    dynamic::switching(b);
    dynamic::namespace_input_owner(b);

    Entries { getter: binding_getter_entry, restore: binding_restore }
}

pub(super) fn metadata_define(b: &mut Builder) {
    use Instruction::*;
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
}
