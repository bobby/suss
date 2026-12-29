//! Original bounded constructor identity storage for retained source types.
//! A private descriptor key roots each constructor in its own type descriptor;
//! no global owner registry, source name lookup, or recursive ABI layout change.
use super::*;

pub(super) const KEY_GLOBAL: u32 = numeric_classes::ROOT_END;

pub(super) fn append_globals(globals: &mut GlobalSection) {
    use Instruction::*;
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
}

pub(super) fn functions(b: &mut Builder) {
    use Instruction::*;
    let mut body = vec![LocalGet(0), Call(b.names["numeric-value-class"]), LocalTee(2),
        I32Const(0), I32GeS, If(BlockType::Empty), LocalGet(2), Call(b.names["numeric-class-value"]), Return, End];
    // A packed primitive array's type value, by its storage (#336).
    for (kind, (name, _, _, _)) in packed_arrays::KINDS.iter().enumerate() {
        body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(PACKED)),
            If(BlockType::Empty),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(PACKED)),
            StructGet {
                struct_type_index: PACKED,
                field_index: 0,
            },
            RefTestNonNull(HeapType::Concrete(packed_arrays::storage(kind))),
            If(BlockType::Empty),
            Call(b.names[&format!("packed-array-type-{name}")]),
            Return,
            End,
            End,
        ]);
    }
    // A function, for one, has no type value.
    let mut unsupported = vec![];
    let name: Vec<_> = "suss.core/type type".encode_utf16().collect();
    unsupported.extend(name.iter().map(|unit| I32Const(i32::from(*unit))));
    unsupported.extend([
        ArrayNewFixed { array_type_index: STRING, array_size: name.len() as u32 },
        LocalGet(0), Call(b.names["missing-method"]), Unreachable,
    ]);
    body.extend([
        LocalGet(0), Call(b.names["language-error-canonical?"]),
        If(BlockType::Empty),
        LocalGet(0), RefCastNonNull(HeapType::Concrete(8)),
        StructGet { struct_type_index: 8, field_index: 0 },
        Call(b.names["source-constructor-new"]), Return, End,
        LocalGet(0), RefTestNonNull(HeapType::Concrete(OBJECT)),
        I32Eqz, If(BlockType::Empty),
    ]);
    body.extend(unsupported.iter().cloned());
    body.extend([
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(7)),
        StructGet {
            struct_type_index: 7,
            field_index: 0,
        },
        GlobalGet(KEY_GLOBAL),
        Call(b.names["protocol-method-get"]),
        LocalSet(1),
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(4)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    body.extend(unsupported.iter().cloned());
    body.extend([End, LocalGet(1)]);
    b.function_with_locals(
        "value-constructor",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE), (1, ValType::I32)],
        &body,
    );
}
