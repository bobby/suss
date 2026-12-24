//! Packed primitive arrays (ADR-0003, #336).
//!
//! `byte-array`, `short-array`, `int-array`, `float-array`, `long-array` and
//! `double-array` hold their elements in packed WasmGC storage. `aget` returns
//! an element as a long or double; `aset` converts its value with the cast of
//! the element type, so a narrow integer array checks the range, while core's
//! constructors store with the unchecked casts, as Java's `Number` methods do.
//!
//! `object-array` and a vector's arrays are the seventh kind (#378): Clojure's
//! `Object[]`, a fixed-length array of values, nil-filled, with no holes,
//! properties or methods. Its storage is `ARGS`, `(array (mut eqref))`.
use super::*;

/// Element types, in `PACKED_STORAGE` order, then objects: name, checked
/// cast and unchecked cast, as `bitwise::CASTS` names them (none for
/// objects), and the JVM's array class name.
pub(crate) const KINDS: [(&str, &str, &str, &str); 9] = [
    ("byte", "byte", "unchecked-byte", "[B"),
    ("short", "short", "unchecked-short", "[S"),
    ("int", "int", "unchecked-int", "[I"),
    // aset rounds a float, as Clojure's float conversion does.
    ("float", "unchecked-float", "unchecked-float", "[F"),
    ("long", "long", "unchecked-long", "[J"),
    ("double", "double", "double", "[D"),
    ("object", "", "", "[Ljava.lang.Object;"),
    ("boolean", "", "", "[Z"),
    ("char", "", "", "[C"),
];
/// The object kind (#378).
pub(crate) const OBJECTS: usize = 6;
const BOOLEANS: usize = 7;
const CHARS: usize = 8;

/// The storage type of an element kind.
pub(crate) fn storage(kind: usize) -> u32 {
    match kind {
        OBJECTS => ARGS,
        BOOLEANS => BOOLEAN_STORAGE,
        CHARS => CHAR_STORAGE,
        _ => PACKED_STORAGE + kind as u32,
    }
}
pub(super) fn string(text: &str) -> Vec<Instruction<'static>> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut code = units
        .iter()
        .map(|unit| Instruction::I32Const(i32::from(*unit)))
        .collect::<Vec<_>>();
    code.push(Instruction::ArrayNewFixed {
        array_type_index: STRING,
        array_size: units.len() as u32,
    });
    code
}
/// Throw a language error with the message on the stack.
fn throw() -> [Instruction<'static>; 6] {
    use Instruction::*;
    [
        RefCastNonNull(HeapType::Concrete(STRING)),
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
    ]
}
fn raise(b: &Builder, parts: &[Result<&str, u32>]) -> Vec<Instruction<'static>> {
    use Instruction::*;
    // Each part is literal text or a local holding a value to print.
    let mut code = vec![GlobalGet(nominal::ERROR_GLOBAL)];
    for (index, part) in parts.iter().enumerate() {
        match part {
            Ok(text) => code.extend(string(text)),
            Err(local) => code.extend([LocalGet(*local), Call(b.names["coerce-string"])]),
        }
        if index > 0 {
            code.push(Call(b.names["string-concat"]));
        }
    }
    code.extend(throw());
    code.extend([Call(THROW_FUNCTION), Unreachable]);
    code
}
/// The storage of the packed array in local 0, into local `data`.
fn data(data: u32) -> [Instruction<'static>; 4] {
    use Instruction::*;
    [
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet {
            struct_type_index: PACKED,
            field_index: 0,
        },
        LocalSet(data),
    ]
}
/// For each element type, `body(kind)` when local `data` holds its storage;
/// each body returns.
fn each_kind(
    code: &mut Vec<Instruction<'static>>,
    data: u32,
    mut body: impl FnMut(usize) -> Vec<Instruction<'static>>,
) {
    use Instruction::*;
    for kind in 0..KINDS.len() {
        code.extend([
            LocalGet(data),
            RefTestNonNull(HeapType::Concrete(storage(kind))),
            If(BlockType::Empty),
        ]);
        code.extend(body(kind));
        code.push(End);
    }
    code.push(Unreachable);
}
fn cast_storage(kind: usize, data: u32) -> [Instruction<'static>; 2] {
    [
        Instruction::LocalGet(data),
        Instruction::RefCastNonNull(HeapType::Concrete(storage(kind))),
    ]
}
/// The element at the index on the stack of the storage in `data`, as a value.
fn element(b: &Builder, kind: usize) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let ty = storage(kind);
    match kind {
        0 | 1 => vec![ArrayGetS(ty), I64ExtendI32S, Call(b.names["long-box"])],
        2 => vec![ArrayGet(ty), I64ExtendI32S, Call(b.names["long-box"])],
        3 => vec![ArrayGet(ty), F64PromoteF32, Call(b.names["number-box"])],
        4 => vec![ArrayGet(ty), Call(b.names["long-box"])],
        BOOLEANS => std::iter::once(ArrayGetU(ty)).chain(boolean()).collect(),
        CHARS => vec![ArrayGetU(ty), ArrayNewFixed { array_type_index: STRING, array_size: 1 }],
        OBJECTS => vec![ArrayGet(ty)],
        _ => vec![ArrayGet(ty), Call(b.names["number-box"])],
    }
}
/// Unbox a converted value on the stack to its storage's element operand.
fn operand(b: &Builder, kind: usize) -> Vec<Instruction<'static>> {
    use Instruction::*;
    match kind {
        0..=2 => vec![Call(b.names["long-unbox"]), I32WrapI64],
        // Already rounded to binary32, so the demotion is exact.
        3 => vec![Call(b.names["number-unbox"]), F32DemoteF64],
        4 => vec![Call(b.names["long-unbox"])],
        BOOLEANS => vec![GlobalGet(TRUE_GLOBAL), RefEq],
        CHARS => vec![I32Const(0), Call(b.names["string-unit"])],
        OBJECTS => vec![],
        _ => vec![Call(b.names["number-unbox"])],
    }
}
/// The index value in local 1 as an i32 in local `index`, checked against the
/// length of the storage in `data` (local `length`), as Java's arrays check it.
fn index(b: &Builder, kind: usize, data: u32, index: u32, value: u32, length: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = vec![
        // aget's index is `(int i)`, as Clojure's inline aget casts it.
        LocalGet(1),
        Call(b.names["number-cast-int"]),
        LocalTee(value),
        Call(b.names["long-unbox"]),
        I32WrapI64,
        LocalSet(index),
    ];
    code.extend(cast_storage(kind, data));
    code.extend([
        ArrayLen,
        LocalSet(length),
        LocalGet(index),
        LocalGet(length),
        I32GeU,
        If(BlockType::Empty),
        LocalGet(length),
        I64ExtendI32U,
        Call(b.names["long-box"]),
        LocalSet(data),
    ]);
    code.extend(raise(
        b,
        &[Ok("Index "), Err(value), Ok(" out of bounds for length "), Err(data)],
    ));
    code.push(End);
    code
}

fn native_operation(b: &Builder, operation: i32, first: Option<u32>, second: Option<u32>) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut body = native_values::kind(b, 0, native_values::OBJECT_ARRAY);
    body.push(If(BlockType::Empty));
    body.extend(native_values::operation(b, 0, operation, vec![I32Const(0)],
        vec![first.map_or_else(|| sentinel_value(NIL), LocalGet)],
        vec![second.map_or_else(|| sentinel_value(NIL), LocalGet)]));
    if operation == native_values::ARRAY_ELEMENTS { body.push(RefCastNonNull(HeapType::Concrete(ARGS))); }
    body.extend([Return, End]);
    body
}

pub(super) fn functions(b: &mut Builder) {
    use Instruction::*;
    b.function(
        "packed-array?",
        &[VALUE],
        &[ValType::I32],
        &[LocalGet(0), RefTestNonNull(HeapType::Concrete(PACKED))],
    );
    // The same test as a boolean, for core's `suss.bootstrap/packed-array?`.
    let mut body = vec![LocalGet(0), RefTestNonNull(HeapType::Concrete(PACKED))];
    body.extend(boolean());
    b.function("packed-array-test", &[VALUE], &[VALUE], &body);
    // An object array (#378): a packed array whose storage holds values.
    let mut body = vec![
        Block(BlockType::Result(ValType::I32)),
        I32Const(0),
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(PACKED)),
        I32Eqz,
        BrIf(0),
        Drop,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet { struct_type_index: PACKED, field_index: 0 },
        RefTestNonNull(HeapType::Concrete(ARGS)),
        If(BlockType::Result(ValType::I32)), I32Const(1), Else,
        LocalGet(0), Call(b.names["native-value-kind"]), I32Const(native_values::OBJECT_ARRAY), I32Eq, End,
        End,
    ];
    body.extend(boolean());
    b.function("object-array-test", &[VALUE], &[VALUE], &body);
    // A new zeroed array: element kind and length, as core's constructors
    // pass them. The length is `(int n)`, so 2.5 makes two elements.
    // An i31 kind and length, as core passes them, are read directly
    // (#443); anything else converts as `(int n)` and long-unbox do.
    let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
    let mut body = vec![
        LocalGet(1), RefTestNonNull(i31), LocalGet(0), RefTestNonNull(i31), I32And,
        If(BlockType::Empty),
        LocalGet(1), RefCastNonNull(i31), I31GetS, LocalSet(2),
        LocalGet(0), RefCastNonNull(i31), I31GetS, LocalSet(3),
        Else,
        LocalGet(1),
        Call(b.names["number-cast-int"]),
        LocalTee(1),
        Call(b.names["long-unbox"]),
        I32WrapI64,
        LocalSet(2),
        LocalGet(0), Call(b.names["long-unbox"]), I32WrapI64, LocalSet(3),
        End,
        LocalGet(2),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
    ];
    // Java's NegativeArraySizeException message is the length alone.
    body.extend(raise(b, &[Ok(""), Err(1)]));
    // Any int length is allowed, as on the JVM: (int n) bounds it.
    body.push(End);
    for kind in 0..KINDS.len() {
        body.extend([
            LocalGet(3),
            I32Const(kind as i32),
            I32Eq,
            If(BlockType::Empty),
        ]);
        if kind == OBJECTS {
            body.extend([sentinel_value(NIL), LocalGet(2), ArrayNew(ARGS)]);
        } else {
            body.extend([LocalGet(2), ArrayNewDefault(storage(kind))]);
        }
        body.extend([
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(PACKED),
            Return,
            End,
        ]);
    }
    body.extend(raise(b, &[Ok("Invalid packed array kind: "), Err(0)]));
    b.function_with_locals(
        "packed-array-new",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, ValType::I32)],
        &body,
    );
    // Object arrays (#378). `(array a b ...)` in a collection literal: the
    // fresh argument array becomes the storage, with no copy.
    b.function(
        "object-array-new",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(PACKED),
        ],
    );
    // `(array a b ...)` called as a function (#425): the arguments' array may
    // be the caller's, so the object array holds a copy.
    b.function_with_locals(
        "object-array-copy",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ARGS) })), (1, ValType::I32)],
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            LocalTee(2),
            ArrayNewDefault(ARGS),
            LocalSet(1),
            LocalGet(1),
            I32Const(0),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            LocalGet(2),
            ArrayCopy { array_type_index_dst: ARGS, array_type_index_src: ARGS },
            LocalGet(1),
            RefAsNonNull,
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(PACKED),
        ],
    );
    // `(make-array n)`, `(make-array type n)` and `(make-array type n & dims)`
    // (#425): Clojure's nil-filled object array. With more dimensions each
    // element is a new array of the next, as the JVM's multi-dimensional
    // arrays are. Its argument holds the sizes, outermost first; the type is
    // not evaluated. Params: 0 the sizes, 1 the dimension. Locals: 2 the
    // array, 3 its storage, 4 the index.
    let dimension = b.count;
    let mut body = vec![
        I32Const(OBJECTS as i32),
        RefI31,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(1),
        ArrayGet(ARGS),
        Call(b.names["packed-array-new"]),
        LocalSet(2),
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32LtU,
        If(BlockType::Empty),
    ];
    body.extend([
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet { struct_type_index: PACKED, field_index: 0 },
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
        LocalGet(3),
        ArrayLen,
        I32GeU,
        BrIf(1),
        LocalGet(3),
        LocalGet(4),
        LocalGet(0),
        LocalGet(1),
        I32Const(1),
        I32Add,
        Call(dimension),
        ArraySet(ARGS),
        LocalGet(4),
        I32Const(1),
        I32Add,
        LocalSet(4),
        Br(0),
        End,
        End,
        End,
        LocalGet(2),
    ]);
    b.function_with_locals(
        "object-array-dimension",
        &[VALUE, ValType::I32],
        &[VALUE],
        &[(1, VALUE), (1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ARGS) })), (1, ValType::I32)],
        &body,
    );
    let mut body = vec![
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Eqz,
        If(BlockType::Empty),
    ];
    body.extend(raise(b, &[Ok("make-array requires a size")]));
    // Every size is checked first, as the JVM checks them: with an empty
    // outer dimension, a negative inner size still throws. Locals: 1 the
    // index, 2 a size.
    body.extend([
        End,
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(1),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32GeU,
        BrIf(1),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(1),
        ArrayGet(ARGS),
        Call(b.names["number-cast-int"]),
        LocalTee(2),
        Call(b.names["long-unbox"]),
        I64Const(0),
        I64LtS,
        If(BlockType::Empty),
    ]);
    // Java's NegativeArraySizeException message is the size alone.
    body.extend(raise(b, &[Ok(""), Err(2)]));
    body.extend([
        End,
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalSet(1),
        Br(0),
        End,
        End,
        LocalGet(0),
        I32Const(0),
        Call(dimension),
    ]);
    let make = b.function_with_locals("object-array-make", &[VALUE], &[VALUE], &[(1, ValType::I32), (1, VALUE)], &body);
    // make-array called as a function: its first argument, when there are
    // more, is the type, which is not used. Locals: 1 the sizes.
    let args = || [LocalGet(0), RefCastNonNull(HeapType::Concrete(ARGS))];
    let mut body = args().to_vec();
    body.extend([ArrayLen, I32Const(2), I32LtU, If(BlockType::Empty), LocalGet(0), Call(make), Return, End]);
    body.extend(args());
    body.extend([ArrayLen, I32Const(1), I32Sub, ArrayNewDefault(ARGS), LocalTee(1), I32Const(0)]);
    body.extend(args());
    body.extend([I32Const(1), LocalGet(1), ArrayLen, ArrayCopy { array_type_index_dst: ARGS, array_type_index_src: ARGS }]);
    body.extend([LocalGet(1), Call(make)]);
    b.function_with_locals(
        "object-array-make-args",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ARGS) }))],
        &body,
    );
    // An object array's elements as a fresh argument array, as `.apply`
    // spreads them (#425), or null for any other value.
    b.function_with_locals(
        "object-array-elements",
        &[VALUE],
        &[ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ARGS) })],
        &[(2, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ARGS) })), (1, VALUE)],
        &{
            let mut body = native_operation(b, native_values::ARRAY_ELEMENTS, None, None);
            body.extend([
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(PACKED)),
            I32Eqz,
            If(BlockType::Empty),
            RefNull(HeapType::Concrete(ARGS)),
            Return,
            End,
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(PACKED)),
            StructGet { struct_type_index: PACKED, field_index: 0 },
            LocalTee(3),
            RefTestNonNull(HeapType::Concrete(ARGS)),
            I32Eqz,
            If(BlockType::Empty),
            RefNull(HeapType::Concrete(ARGS)),
            Return,
            End,
            LocalGet(3),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            LocalTee(1),
            ArrayLen,
            ArrayNewDefault(ARGS),
            LocalTee(2),
            I32Const(0),
            LocalGet(1),
            I32Const(0),
            LocalGet(1),
            ArrayLen,
            ArrayCopy { array_type_index_dst: ARGS, array_type_index_src: ARGS },
            LocalGet(2),
            ]);
            body
        },
    );

    let mut body = native_operation(b, native_values::ARRAY_LENGTH, None, None);
    body.extend(data(1));
    each_kind(&mut body, 1, |kind| {
        let mut code = cast_storage(kind, 1).to_vec();
        code.extend([ArrayLen, Call(b.names["long-box-u32"]), Return]);
        code
    });
    b.function_with_locals("packed-array-length", &[VALUE], &[VALUE], &[(1, VALUE)], &body);
    // Locals: 2 storage, 3 index, 4 index value, 5 length.
    let mut body = native_operation(b, native_values::ARRAY_GET, Some(1), None);
    body.extend(data(2));
    each_kind(&mut body, 2, |kind| {
        let mut code = index(b, kind, 2, 3, 4, 5);
        code.extend(cast_storage(kind, 2));
        code.push(LocalGet(3));
        code.extend(element(b, kind));
        code.push(Return);
        code
    });
    b.function_with_locals(
        "packed-array-get",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE), (1, ValType::I32), (1, VALUE), (1, ValType::I32)],
        &body,
    );
    // aset converts with the checked cast, and core's constructors with the
    // unchecked one; both return the stored value. Locals as above.
    for (name, checked) in [("packed-array-set", true), ("packed-array-store", false)] {
        let mut body = native_operation(b, native_values::ARRAY_SET, Some(1), Some(2));
        body.extend(data(3));
        each_kind(&mut body, 3, |kind| {
            let (_, checked_cast, unchecked_cast, _) = KINDS[kind];
            let cast = if checked { checked_cast } else { unchecked_cast };
            let mut code = index(b, kind, 3, 4, 5, 6);
            if kind == BOOLEANS || kind == CHARS {
                // Validate the boxed storage representation before unboxing.
                // Failed writes must throw without modifying the previous unit.
                if kind == BOOLEANS {
                    code.extend([LocalGet(2), GlobalGet(TRUE_GLOBAL), RefEq,
                        LocalGet(2), GlobalGet(FALSE_GLOBAL), RefEq, I32Or]);
                } else {
                    code.extend([LocalGet(2), RefTestNonNull(HeapType::Concrete(STRING)),
                        If(BlockType::Result(ValType::I32)), LocalGet(2), Call(b.names["string-length"]),
                        I32Const(1), I32Eq, Else, I32Const(0), End]);
                }
                code.extend([I32Eqz, If(BlockType::Empty)]);
                throw_error(&mut code, "Invalid primitive array element");
                code.push(End);
            } else if kind != OBJECTS {
                code.extend([LocalGet(2), Call(b.names[&format!("number-cast-{cast}")]), LocalSet(2)]);
            }
            code.extend(cast_storage(kind, 3));
            code.extend([LocalGet(4), LocalGet(2)]);
            code.extend(operand(b, kind));
            code.extend([ArraySet(storage(kind)), LocalGet(2), Return]);
            code
        });
        b.function_with_locals(
            name,
            &[VALUE, VALUE, VALUE],
            &[VALUE],
            &[(1, VALUE), (1, ValType::I32), (1, VALUE), (1, ValType::I32)],
            &body,
        );
    }
    // `(aget a i)` and `(aset a i v)` on a packed array (#389): an i31 index
    // inside the length reads or writes the storage directly. aset does so for
    // the values whose conversion is exact: an i31 into long or int storage,
    // and an i31 or boxed double into double storage. Anything else, and every
    // error, takes packed-array-get or packed-array-set.
    // Kinds in order of likely use, each cast once (br_on_cast_fail) into its
    // own typed local. Locals: 2 storage, 3 index, then one per kind.
    const ORDER: [usize; 9] = [OBJECTS, 4, 5, 2, 0, 1, 3, BOOLEANS, CHARS];
    let typed = |base: u32, kind: usize| base + kind as u32;
    let locals = |base: usize| {
        let mut locals = vec![(1, VALUE), (1, ValType::I32)];
        locals.extend((0..KINDS.len()).map(|kind| (1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(storage(kind)) }))));
        let _ = base;
        locals
    };
    let cast_to = |body: &mut Vec<Instruction<'static>>, data: u32, local: u32, kind: usize| {
        body.extend([
            Block(BlockType::Result(VALUE)),
            LocalGet(data),
            BrOnCastFail {
                relative_depth: 0,
                from_ref_type: RefType::EQREF,
                to_ref_type: RefType { nullable: false, heap_type: HeapType::Concrete(storage(kind)) },
            },
            LocalSet(local),
        ]);
    };
    let mut body = vec![Block(BlockType::Empty)];
    body.extend([LocalGet(1), RefTestNonNull(HeapType::I31), I32Eqz, BrIf(0)]);
    body.extend([LocalGet(0), RefTestNonNull(HeapType::Concrete(PACKED)), I32Eqz, BrIf(0)]);
    body.extend(data(2));
    body.extend([LocalGet(1), RefCastNonNull(HeapType::I31), I31GetS, LocalSet(3)]);
    for kind in ORDER {
        let local = typed(4, kind);
        cast_to(&mut body, 2, local, kind);
        // Inside the cast's block, the slow path is one out.
        body.extend([LocalGet(3), LocalGet(local), ArrayLen, I32GeU, BrIf(1), LocalGet(local), LocalGet(3)]);
        body.extend(element(b, kind));
        body.extend([Return, End, Drop]);
    }
    body.extend([End, LocalGet(0), LocalGet(1), Call(b.names["packed-array-get"])]);
    b.function_with_locals("packed-array-get-2", &[VALUE, VALUE], &[VALUE], &locals(4), &body);
    // Locals: 3 storage, 4 index, then one per kind.
    let mut body = vec![Block(BlockType::Empty)];
    body.extend([LocalGet(1), RefTestNonNull(HeapType::I31), I32Eqz, BrIf(0)]);
    body.extend([LocalGet(0), RefTestNonNull(HeapType::Concrete(PACKED)), I32Eqz, BrIf(0)]);
    body.extend(data(3));
    body.extend([LocalGet(1), RefCastNonNull(HeapType::I31), I31GetS, LocalSet(4)]);
    // long (4) and int (2) storage take an i31 value as it is; double (5) an
    // i31, converted exactly, or a boxed double as it is. The result is the
    // stored value, as aset's casts give. Other kinds and values fall through.
    for kind in [OBJECTS, 4, 5, 2] {
        let local = typed(5, kind);
        cast_to(&mut body, 3, local, kind);
        body.extend([LocalGet(4), LocalGet(local), ArrayLen, I32GeU, BrIf(1)]);
        if kind == OBJECTS {
            body.extend([LocalGet(local), LocalGet(4), LocalGet(2), ArraySet(ARGS), LocalGet(2), Return]);
        } else if kind == 5 {
            body.extend([LocalGet(2), RefTestNonNull(HeapType::I31), If(BlockType::Empty)]);
            body.extend([LocalGet(local), LocalGet(4), LocalGet(2), RefCastNonNull(HeapType::I31), I31GetS, F64ConvertI32S, ArraySet(storage(5))]);
            body.extend([LocalGet(local), LocalGet(4), ArrayGet(storage(5)), Call(b.names["number-box"]), Return, End]);
            body.extend([LocalGet(2), RefTestNonNull(HeapType::Concrete(NUMBER)), I32Eqz, BrIf(1)]);
            body.extend([LocalGet(local), LocalGet(4), LocalGet(2), Call(b.names["number-unbox"]), ArraySet(storage(5)), LocalGet(2), Return]);
        } else {
            body.extend([LocalGet(2), RefTestNonNull(HeapType::I31), I32Eqz, BrIf(1)]);
            body.extend([LocalGet(local), LocalGet(4), LocalGet(2), RefCastNonNull(HeapType::I31), I31GetS]);
            if kind == 4 {
                body.push(I64ExtendI32S);
            }
            body.extend([ArraySet(storage(kind)), LocalGet(2), Return]);
        }
        body.extend([End, Drop]);
    }
    body.extend([End, LocalGet(0), LocalGet(1), LocalGet(2), Call(b.names["packed-array-set"])]);
    let mut set_locals = vec![(1, VALUE), (1, ValType::I32)];
    set_locals.extend((0..KINDS.len()).map(|kind| (1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(storage(kind)) }))));
    b.function_with_locals("packed-array-set-3", &[VALUE, VALUE, VALUE], &[VALUE], &set_locals, &body);
    // Clone from a single checked storage reference. Local 1 holds the
    // source, followed by a typed source and destination pair for each kind.
    let mut body = native_operation(b, native_values::ARRAY_CLONE, None, None);
    body.extend(data(1));
    let mut clone_locals = vec![(1, VALUE)];
    for (i, kind) in ORDER.into_iter().enumerate() {
        let src = 2 + 2 * i as u32;
        let dst = src + 1;
        let ty = storage(kind);
        clone_locals.push((2, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ty) })));
        cast_to(&mut body, 1, src, kind);
        if kind == OBJECTS {
            clone_objects(&mut body, src, dst, &[32, 2, 4, 6, 8]);
        } else {
            copy_storage(&mut body, ty, src, dst);
        }
        body.extend([LocalGet(dst), I32Const(0), RefI31, StructNew(PACKED), Return, End, Drop]);
    }
    body.push(Unreachable);
    b.function_with_locals("packed-array-clone", &[VALUE], &[VALUE], &clone_locals, &body);
    // Core's private `System/arraycopy` of two arrays of one element kind:
    // source, source index, destination, destination index and length, as
    // longs. It returns the destination. Callers are core's own collections,
    // which pass in-bounds ranges; `array.copy` traps otherwise. Locals: 5
    // source storage, 6 destination storage.
    let unbox = |local| [LocalGet(local), Call(b.names["long-unbox"]), I32WrapI64];
    let mut body = native_values::kind(b, 0, native_values::OBJECT_ARRAY);
    body.extend(native_values::kind(b, 2, native_values::OBJECT_ARRAY));
    body.extend([I32Or, If(BlockType::Empty)]);
    body.extend(native_values::kind(b, 0, native_values::OBJECT_ARRAY));
    body.extend([If(BlockType::Result(VALUE)), LocalGet(0), Else, LocalGet(2), End,
        I32Const(native_values::ARRAY_COPY), I32Const(0)]);
    for local in 0..5 { body.push(LocalGet(local)); }
    body.extend([ArrayNewFixed { array_type_index: ARGS, array_size: 5 }, sentinel_value(NIL),
        Call(b.names["native-value-operation"]), Return, End]);
    body.extend(data(5));
    body.extend([
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet {
            struct_type_index: PACKED,
            field_index: 0,
        },
        LocalSet(6),
    ]);
    each_kind(&mut body, 5, |kind| {
        let ty = storage(kind);
        let mut code = cast_storage(kind, 6).to_vec();
        code.extend(unbox(3));
        code.extend(cast_storage(kind, 5));
        code.extend(unbox(1));
        code.extend(unbox(4));
        code.extend([
            ArrayCopy {
                array_type_index_dst: ty,
                array_type_index_src: ty,
            },
            LocalGet(2),
            Return,
        ]);
        code
    });
    b.function_with_locals(
        "packed-array-copy",
        &[VALUE; 5],
        &[VALUE],
        &[(2, VALUE)],
        &body,
    );
}

fn copy_storage(body: &mut Vec<Instruction<'static>>, ty: u32, src: u32, dst: u32) {
    use Instruction::*;
    body.extend([
        LocalGet(src), ArrayLen, ArrayNewDefault(ty), LocalTee(dst),
        I32Const(0), LocalGet(src), I32Const(0), LocalGet(src), ArrayLen,
        ArrayCopy { array_type_index_dst: ty, array_type_index_src: ty },
    ]);
}

/// For common fixed lengths, initialize directly with the source references.
/// This avoids filling and then copying, retaining array.copy for other lengths.
/// Both locals hold ARGS storage. The result is always a fresh array.
pub(super) fn clone_objects(body: &mut Vec<Instruction<'static>>, src: u32, dst: u32, lengths: &[u32]) {
    use Instruction::*;
    body.push(Block(BlockType::Empty));
    for &len in lengths {
        body.extend([LocalGet(src), ArrayLen, I32Const(len as i32), I32Eq, If(BlockType::Empty)]);
        for i in 0..len {
            body.extend([LocalGet(src), I32Const(i as i32), ArrayGet(ARGS)]);
        }
        body.extend([ArrayNewFixed { array_type_index: ARGS, array_size: len }, LocalSet(dst), Br(1), End]);
    }
    copy_storage(body, ARGS, src, dst);
    body.push(End);
}
