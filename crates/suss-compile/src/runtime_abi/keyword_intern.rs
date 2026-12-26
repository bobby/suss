//! Runtime keyword interning and descriptor identity.
use super::*;

/// `keyword-intern(keyword)`: the first keyword interned with the same namespace
/// and name, interning this one if it is the first (#361). A keyword is a user
/// object whose fields are `[ns, name, fqn, hash]`; anything else is returned
/// unchanged. Clojure interns keywords weakly; Suss holds them.
pub(super) fn keyword_intern(b: &mut Builder) -> u32 {
    use Instruction::*;
    let string = HeapType::Concrete(STRING);
    let fields = |object: u32| {
        vec![
            LocalGet(object),
            RefCastNonNull(HeapType::Concrete(7)),
            StructGet { struct_type_index: 7, field_index: 1 },
            RefCastNonNull(HeapType::Concrete(ARGS)),
        ]
    };
    // Params: 0 keyword. Locals: 1 fqn, 2 hash, 3 index, 4 bucket table,
    // 5 node, 6 other fqn, 7 equal.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(7)),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        Return,
        End,
    ];
    body.extend(fields(0));
    body.extend([ArrayLen, I32Const(4), I32Ne, If(BlockType::Empty), LocalGet(0), Return, End]);
    // Only a well-formed keyword is interned: a nil or string namespace and a
    // string name and full name. Anything else is returned as constructed.
    body.extend(fields(0));
    body.extend([I32Const(0), ArrayGet(ARGS), LocalTee(1), RefIsNull, LocalGet(1), RefTestNonNull(string), I32Or, I32Eqz]);
    body.extend(fields(0));
    body.extend([I32Const(1), ArrayGet(ARGS), RefTestNonNull(string), I32Eqz, I32Or, If(BlockType::Empty), LocalGet(0), Return, End]);
    body.extend(fields(0));
    body.extend([
        I32Const(2),
        ArrayGet(ARGS),
        LocalTee(1),
        RefTestNonNull(string),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        Return,
        End,
        // FNV-1a over the name's UTF-16 units.
        I32Const(-2128831035),
        LocalSet(2),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
        LocalGet(1),
        RefCastNonNull(string),
        ArrayLen,
        I32GeU,
        BrIf(1),
        LocalGet(2),
        LocalGet(1),
        RefCastNonNull(string),
        LocalGet(3),
        ArrayGetU(STRING),
        I32Xor,
        I32Const(16777619),
        I32Mul,
        LocalSet(2),
        LocalGet(3),
        I32Const(1),
        I32Add,
        LocalSet(3),
        Br(0),
        End,
        End,
        LocalGet(2),
        I32Const(KEYWORD_BUCKETS - 1),
        I32And,
        LocalSet(3),
        GlobalGet(KEYWORDS_GLOBAL),
        RefIsNull,
        If(BlockType::Empty),
        sentinel_value(NIL),
        I32Const(KEYWORD_BUCKETS),
        ArrayNew(ARGS),
        GlobalSet(KEYWORDS_GLOBAL),
        End,
        GlobalGet(KEYWORDS_GLOBAL),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalTee(4),
        LocalGet(3),
        ArrayGet(ARGS),
        LocalSet(5),
        // Walk the bucket's chain for a keyword with the same name.
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(5),
        RefIsNull,
        BrIf(1),
        LocalGet(5),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(6),
    ]);
    // Equal FQNs can have different split points (nil + "a/b" and "a" + "b").
    // Compare the suffix length as well, without allocating a composite key.
    for object in [0, 6] {
        body.extend(fields(object));
        body.extend([I32Const(1), ArrayGet(ARGS), RefCastNonNull(string), ArrayLen]);
    }
    body.push(I32Eq);
    body.extend(fields(6));
    body.extend([
        I32Const(2),
        ArrayGet(ARGS),
        LocalSet(6),
        LocalGet(6),
        RefCastNonNull(string),
        ArrayLen,
        LocalGet(1),
        RefCastNonNull(string),
        ArrayLen,
        I32Eq,
        I32And,
        LocalSet(7),
        LocalGet(7),
        If(BlockType::Empty),
        I32Const(0),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
        LocalGet(1),
        RefCastNonNull(string),
        ArrayLen,
        I32GeU,
        BrIf(1),
        LocalGet(6),
        RefCastNonNull(string),
        LocalGet(2),
        ArrayGetU(STRING),
        LocalGet(1),
        RefCastNonNull(string),
        LocalGet(2),
        ArrayGetU(STRING),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        LocalSet(7),
        Br(2),
        End,
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
        End,
        LocalGet(7),
        If(BlockType::Empty),
        LocalGet(5),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        Return,
        End,
        LocalGet(5),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(1),
        ArrayGet(ARGS),
        LocalSet(5),
        Br(0),
        End,
        End,
        // The first of its name: chain it at the bucket's head, and remember
        // the keywords' descriptor.
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(7)),
        StructGet { struct_type_index: 7, field_index: 0 },
        GlobalSet(KEYWORD_DESCRIPTOR_GLOBAL),
        LocalGet(4),
        LocalGet(3),
        LocalGet(0),
        LocalGet(4),
        LocalGet(3),
        ArrayGet(ARGS),
        ArrayNewFixed { array_type_index: ARGS, array_size: 2 },
        ArraySet(ARGS),
        LocalGet(0),
    ]);
    b.function_with_locals(
        "keyword-intern",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE), (2, ValType::I32), (1, reference(ARGS)), (2, VALUE), (1, ValType::I32)],
        &body,
    )
}

pub(super) fn keyword_test(b: &mut Builder) {
    use Instruction::*;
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
}
