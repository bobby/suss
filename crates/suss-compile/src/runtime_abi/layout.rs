//! Runtime recursive type indices, field layouts, and prelude.
use super::*;

pub(crate) const NUMBER: u32 = 0;
pub(crate) const STRING: u32 = 1;
pub(crate) const ARGS: u32 = 2;
pub(crate) const INVOKE: u32 = 3;
pub const CLOSURE: u32 = 4;
pub(crate) const BINDING: u32 = 5;
/// Bits of a binding cell's flag field. A cell is dynamic once a binding frame
/// has held it, and stays so; only a dynamic cell's reads search the frames, so
/// a read of a bound, never-bound-dynamically cell is its root (#354).
pub(crate) const CELL_BOUND: i32 = 1;
pub(crate) const CELL_DYNAMIC: i32 = 2;
/// Public Var macro status follows the actual root cell. Every root bind,
/// including with-redefs restoration, clears it; declaration metadata sets it.
pub(crate) const CELL_MACRO: i32 = 16;
pub(crate) const CELL_DECLARED: i32 = 32;
/// Transient compiler ownership of an isolated source declaration's root.
/// Language root writes clear it, even when they write the identical function.
/// It is neither Var metadata nor authority to access another cell/Store.
pub(crate) const CELL_STAGED_ROOT: i32 = 64;
/// Independently owned declaration metadata. Every actual language metadata
/// write clears this bit, including a write of the identical map object.
pub(crate) const CELL_STAGED_METADATA: i32 = 128;
/// An explicitly mapped import root is sealed only while AOT initializers run.
/// Clear before user invocations so ordinary Var rebinding remains available.
pub(crate) const CELL_IMPORT_INITIALIZING: i32 = 256;
/// Source declaration permission, independent of frame history (CELL_DYNAMIC)
/// and of the current metadata map on the public Var.
pub(crate) const CELL_BINDABLE: i32 = 512;
/// An input that is running is about to define the root. A definition clears
/// it, so that what a failed input did not reach is known. The temporary roots
/// of with-redefs and alter-var-root leave it as it was.
pub(crate) const CELL_AWAITED: i32 = 1024;
pub(crate) const DESCRIPTOR: u32 = 6;
/// A source object: `{descriptor, fields, native metadata, uid}`.
pub(crate) const OBJECT: u32 = 7;
pub(crate) const LANGUAGE_ERROR: u32 = 8;
pub const SENTINEL: u32 = 10;
pub const LONG: u32 = 11;
/// Packed primitive array storage, one type per element type, in
/// `packed_arrays::KINDS` order: byte, short, int, float, long, double (#336).
pub const PACKED_STORAGE: u32 = 12;
/// A packed primitive array: its storage and an identity UID.
pub const PACKED: u32 = 18;
/// ADR-0004's calling convention (ABI 4). `CLOSURE` is the non-final
/// `$closure {code, properties, uid}`; `CODE` is a function's shared code
/// struct `{name, e0 … e8, spread}`; `CALL + k` is `$callk`, the entry for k
/// arguments, `(ref $closure) eqref × k -> eqref`; `SPREAD` is the spread entry,
/// `(ref $closure) (ref $args) eqref -> eqref`, taking realized arguments and
/// the unrealized rest, a seq or nil. `UNIVERSAL` is the closure subtype the
/// runtime and host make: `{code, properties, uid, environment, invoke,
/// minimum arity, maximum arity (-1 variadic)}`, called through one shared
/// code struct whose entries pack their arguments for `invoke`.
pub const MAX_FIXED: u32 = 8;
pub const CODE: u32 = 19;
pub const CALL: u32 = 20;
pub const SPREAD: u32 = CALL + MAX_FIXED + 1;
pub const UNIVERSAL: u32 = SPREAD + 1;
/// ABI 5 (#378): a cached named-read site's state, one struct per site held in
/// an immutable global, so the site's code is a call to `named-site-get`:
/// `{descriptor, slot (-1 for a method), method, epoch, second descriptor,
/// second epoch, second method, function owner, owner epoch, owner value}`.
pub const NAMED_SITE: u32 = UNIVERSAL + 1;
/// ABI 8: immutable sign, GC-owned u32 limbs, normalized used length.
pub const BIGINT: u32 = NAMED_SITE + 1;
pub const RATIO: u32 = BIGINT + 1;
pub const DECIMAL: u32 = RATIO + 1;
pub const MATH_CONTEXT: u32 = DECIMAL + 1;
// ABI 15 gives boolean and UTF-16 arrays independent identities, even
// though their storage widths coincide with byte and short arrays.
pub const BOOLEAN_STORAGE: u32 = MATH_CONTEXT + 1;
pub const CHAR_STORAGE: u32 = BOOLEAN_STORAGE + 1;
pub const TYPE_COUNT: u32 = CHAR_STORAGE + 1;
/// `NAMED_SITE` fields.
pub(super) fn reference(index: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: false,
        heap_type: HeapType::Concrete(index),
    })
}
/// Exact type of the imported false, true and undefined globals.
pub fn sentinel_type() -> ValType {
    reference(SENTINEL)
}
/// A function's code struct reference, as a definition's global holds it.
pub(crate) fn code_type() -> ValType {
    reference(CODE)
}
/// The universal function type's reference, as `closure-new` takes it.
pub(crate) fn invoke_type() -> ValType {
    reference(INVOKE)
}
/// Exact shared binding-cell reference type for fragment imports.
pub(crate) fn binding_cell_type() -> ValType {
    reference(BINDING)
}
fn field(ty: ValType, mutable: bool) -> FieldType {
    FieldType {
        element_type: StorageType::Val(ty),
        mutable,
    }
}
fn structure(fields: Vec<FieldType>) -> CompositeInnerType {
    CompositeInnerType::Struct(StructType {
        fields: fields.into_boxed_slice(),
    })
}

/// The identical recursive group must begin at type index zero in every fragment.
/// Append fragment function types afterward; do not embed prototype GC layouts.
pub fn prelude() -> TypeSection {
    let mut types = TypeSection::new();
    let group = vec![
        structure(vec![field(ValType::F64, false)]),
        CompositeInnerType::Array(ArrayType(FieldType {
            element_type: StorageType::I16,
            mutable: true,
        })),
        CompositeInnerType::Array(ArrayType(field(VALUE, true))),
        CompositeInnerType::Func(FuncType::new([VALUE, reference(ARGS)], [VALUE])),
        // Closure (ADR-0004): its function's code struct, native protocol
        // properties (null, or a source display name until first use), and the
        // lazily assigned, owner-held identity UID.
        structure(closure_fields()),
        // Binding cell: root, flags, and its genuine Var-owned Unbound value.
        // The last root survives temporary root replacement/restoration; it
        // never makes the cell bound. Internal cells have no Var and leave nil.
        structure(vec![field(VALUE, true), field(ValType::I32, true), field(VALUE, true)]),
        // Descriptor: nominal identity, field schema, protocol table, metadata.
        structure(vec![
            field(ValType::I64, false),
            field(VALUE, false),
            field(VALUE, true),
            field(VALUE, true),
            field(VALUE, true), // Identity UID, separate from metadata.
            // Munged names of `^:mutable` fields (ARGS of strings), or nil.
            field(VALUE, false),
        ]),
        // User object: descriptor, fields, per-object metadata.
        structure(vec![
            field(reference(DESCRIPTOR), false),
            field(reference(ARGS), false),
            field(VALUE, false),
            field(VALUE, true), // Identity UID.
        ]),
        // Exception: descriptor, message, data, cause.
        structure(vec![
            field(reference(DESCRIPTOR), false),
            field(reference(STRING), false),
            field(VALUE, false),
            field(VALUE, false),
            field(VALUE, true), // Identity UID; message/data/cause offsets unchanged.
        ]),
        // Dynamic frame: parent and binding entries; scheduler roots it as Value.
        structure(vec![field(VALUE, false), field(reference(ARGS), false)]),
        // ABI v3. Sentinel: false, true or undefined, by the tag it holds.
        structure(vec![field(ValType::I32, false)]),
        // Long outside i31's range; one in range is always an i31.
        structure(vec![field(ValType::I64, false)]),
    ];
    // Packed primitive array storage (#336), then the array value itself:
    // storage and a lazily assigned identity UID, as `hash` needs one.
    let mut group = group;
    for element in [
        StorageType::I8,
        StorageType::I16,
        StorageType::Val(ValType::I32),
        StorageType::Val(ValType::F32),
        StorageType::Val(ValType::I64),
        StorageType::Val(ValType::F64),
    ] {
        group.push(CompositeInnerType::Array(ArrayType(FieldType {
            element_type: element,
            mutable: true,
        })));
    }
    group.push(structure(vec![field(VALUE, false), field(VALUE, true)]));
    // ABI 4 (ADR-0004): the code struct, the entry types and the runtime's
    // universal closure, appended so no earlier index moves.
    group.push(structure(code_fields()));
    // ABI 6 (#378): an entry takes its closure as eqref and casts it to its
    // own type, which is final, so a call site that holds the entry calls it
    // with no cast to the non-final `$closure`.
    for k in 0..=MAX_FIXED {
        let mut params = vec![VALUE];
        params.extend((0..k).map(|_| VALUE));
        group.push(CompositeInnerType::Func(FuncType::new(params, [VALUE])));
    }
    group.push(CompositeInnerType::Func(FuncType::new(
        [reference(CLOSURE), reference(ARGS), VALUE],
        [VALUE],
    )));
    let mut universal = closure_fields();
    universal.extend([
        field(VALUE, false),
        field(reference(INVOKE), false),
        field(ValType::I32, false),
        field(ValType::I32, false),
    ]);
    group.push(structure(universal));
    let mutable = |ty| field(ty, true);
    group.push(structure(vec![
        mutable(VALUE), mutable(ValType::I32), mutable(VALUE), mutable(ValType::I32),
        mutable(VALUE), mutable(ValType::I32), mutable(VALUE),
        mutable(VALUE), mutable(ValType::I32), mutable(VALUE),
    ]));
    group.push(structure(vec![field(ValType::I32, false), field(reference(PACKED_STORAGE + 2), false), field(ValType::I32, false), field(ValType::I32, false)]));
    group.push(structure(vec![field(reference(BIGINT), false), field(reference(BIGINT), false)]));
    group.push(structure(vec![field(reference(BIGINT), false), field(ValType::I32, false)]));
    group.push(structure(vec![field(ValType::I32, false), field(ValType::I32, false)]));
    for element_type in [StorageType::I8, StorageType::I16] {
        group.push(CompositeInnerType::Array(ArrayType(FieldType { element_type, mutable: true })));
    }
    debug_assert_eq!(group.len() as u32, TYPE_COUNT);
    types.ty().rec(group.into_iter().enumerate().map(|(index, inner)| {
        let index = index as u32;
        SubType {
            // Closures add captures; code subtypes add primitive entries.
            is_final: index != CLOSURE && index != CODE,
            supertype_idx: (index == UNIVERSAL).then_some(CLOSURE),
            composite_type: CompositeType {
                inner,
                shared: false,
                descriptor: None,
                describes: None,
            },
        }
    }));
    types
}

/// `$closure`'s fields, which every closure subtype begins with.
pub(crate) fn closure_fields() -> Vec<FieldType> {
    vec![
        field(reference(CODE), false),
        field(VALUE, true),
        field(VALUE, true),
    ]
}
/// `$code`'s immutable prefix. Primitive signature subtypes append their entries.
pub(crate) fn code_fields() -> Vec<FieldType> {
    let mut fields = vec![field(VALUE, false)];
    fields.extend((0..=MAX_FIXED).map(|k| field(reference(CALL + k), false)));
    fields.push(field(reference(SPREAD), false));
    fields.extend([field(ValType::I32, false), field(ValType::I32, false)]);
    fields
}
/// Fields of `$closure` and of the universal closure.
pub(crate) const CLOSURE_CODE: u32 = 0;
pub(crate) const CLOSURE_PROPERTIES: u32 = 1;
pub(crate) const CLOSURE_UID: u32 = 2;
/// Fields every closure begins with; a capture struct's captures follow.
pub(crate) const CLOSURE_FIELDS: u32 = 3;
pub(crate) const UNIVERSAL_ENVIRONMENT: u32 = 3;
pub(crate) const UNIVERSAL_INVOKE: u32 = 4;
pub(crate) const UNIVERSAL_MIN: u32 = 5;
pub(crate) const UNIVERSAL_MAX: u32 = 6;
/// Code struct fields: the name, then entry k at `CODE_ENTRY + k`, then spread.
pub(crate) const CODE_NAME: u32 = 0;
pub(crate) const CODE_ENTRY: u32 = 1;
pub(crate) const CODE_SPREAD: u32 = CODE_ENTRY + MAX_FIXED + 1;
/// A definition's minimum and maximum arity (-1 when variadic). Clojure calls
/// never read them; JavaScript-convention method calls (`.method` interop)
/// fill missing operands with undefined and drop surplus ones by them.
pub(crate) const CODE_MIN: u32 = CODE_SPREAD + 1;
pub(crate) const CODE_MAX: u32 = CODE_SPREAD + 2;
