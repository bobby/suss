//! UTF-16 keys and validation for descriptor schemas and static tables.
use super::*;
use Instruction::*;

pub(super) fn key_equal(b: &mut Builder) -> u32 {
    // UTF-16 equality stays separate from the explicit native-name normalization.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(STRING)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ];
    guard(&mut body, 1, STRING);
    // One string equals itself, as a compiled key literal does its own entry.
    body.extend([LocalGet(0), LocalGet(1), RefEq, If(BlockType::Empty), I32Const(1), Return, End]);
    for local in [0, 1] {
        body.extend([
            LocalGet(local),
            RefCastNonNull(HeapType::Concrete(STRING)),
            ArrayLen,
        ]);
        if local == 0 {
            body.push(LocalTee(3));
        }
    }
    body.extend([
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    // Names that share a prefix, as a function's arity keys do, differ at
    // their end: compare the last unit first.
    body.extend([LocalGet(3), If(BlockType::Empty)]);
    for local in [0, 1] {
        body.extend([LocalGet(local), RefCastNonNull(HeapType::Concrete(STRING)), LocalGet(3), I32Const(1), I32Sub, ArrayGetU(STRING)]);
    }
    body.extend([I32Ne, If(BlockType::Empty), I32Const(0), Return, End, End]);
    // Short property names avoid loop bookkeeping. Both operand guards and the
    // length comparison above still run before any unit access; no callback
    // occurs, and longer strings continue through the original live-unit loop.
    for index in 0..4 {
        body.extend([LocalGet(3), I32Const(index), I32LeU, If(BlockType::Empty), I32Const(1), Return, End]);
        for local in [0, 1] {
            body.extend([LocalGet(local), RefCastNonNull(HeapType::Concrete(STRING)), I32Const(index), ArrayGetU(STRING)]);
        }
        body.extend([I32Ne, If(BlockType::Empty), I32Const(0), Return, End]);
    }
    body.extend([
        I32Const(4),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
        LocalGet(3),
        I32GeU,
        BrIf(1),
    ]);
    for local in [0, 1] {
        body.extend([
            LocalGet(local),
            RefCastNonNull(HeapType::Concrete(STRING)),
            LocalGet(2),
            ArrayGetU(STRING),
        ]);
    }
    body.extend([
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
        I32Const(1),
    ]);
    b.function_with_locals(
        "property-key-equal",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(2, ValType::I32)],
        &body,
    )
}

pub(super) fn normalize_key(b: &mut Builder) -> u32 {
    // Public JS native names and internal kind keys name the same owned entry.
    let mut body = vec![];
    guard(&mut body, 0, STRING);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        ArrayLen,
        LocalSet(1),
    ]);
    let mut native_names = std::collections::BTreeMap::<usize, Vec<(usize, &str)>>::new();
    for (kind, spelling) in [
        "null", "boolean", "number", "string", "function", "object", "array", "_",
    ]
    .into_iter()
    .enumerate()
    {
        native_names.entry(spelling.len()).or_default().push((kind, spelling));
    }
    // These closed ASCII spellings need no temporary GC strings. Length is
    // immutable; read the live UTF-16 units on every call, without callbacks.
    for (length, spellings) in native_names {
        body.extend([
            LocalGet(1),
            I32Const(length as i32),
            I32Eq,
            If(BlockType::Empty),
        ]);
        for (kind, spelling) in spellings {
            body.push(I32Const(1));
            for (index, unit) in spelling.encode_utf16().enumerate() {
                body.extend([
                    LocalGet(0),
                    RefCastNonNull(HeapType::Concrete(STRING)),
                    I32Const(index as i32),
                    ArrayGetU(STRING),
                    I32Const(i32::from(unit)),
                    I32Eq,
                    I32And,
                ]);
            }
            body.extend([
                If(BlockType::Empty),
                // Private closure-table kind key 0..7 (not a sentinel, though 0/2/4/6
                // alias the i31 nil/false/true/undefined); never returned to user code.
                I32Const(kind as i32),
                RefI31,
                Return,
                End,
            ]);
        }
        body.push(End);
    }
    body.push(LocalGet(0));
    b.function_with_locals(
        "property-native-name", &[VALUE], &[VALUE], &[(1, ValType::I32)], &body,
    )
}

pub(super) fn field_supported(b: &mut Builder) -> u32 {
    // Named instance access must not mistake raw source names for munged fields.
    // Boundary spellings checked against cljs/analyzer.cljc js-reserved (line190)
    // and cljs/compiler.cljc munge at the pinned c4295f303100bbf5afac449242d30bca1126f1a1.
    // This original guard rejects the unsupported adaptation instead of porting it.
    let mut body = vec![];
    guard(&mut body, 0, STRING);
    // Length is immutable and no callback occurs during this validation.
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        ArrayLen,
        LocalSet(3),
        I32Const(0),
        LocalSet(1),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(1),
        LocalGet(3),
        I32GeU,
        BrIf(1),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        LocalGet(1),
        ArrayGetU(STRING),
        LocalSet(2),
    ]);
    // Exactly the existing ASCII whitelist, represented by two word masks.
    // Reject all non-ASCII units before Wasm's modulo-64 shift semantics apply.
    let mut allowed = [0_u64; 2];
    for unit in b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$" {
        allowed[usize::from(*unit) / 64] |= 1_u64 << (*unit % 64);
    }
    body.extend([
        // Lowercase letters dominate source field names. This only skips the
        // equivalent character mask, never the later reserved-spelling check.
        LocalGet(2),
        I32Const(i32::from(b'a')),
        I32Sub,
        I32Const(25),
        I32LeU,
        If(BlockType::Empty),
        Else,
        LocalGet(2),
        I32Const(128),
        I32GeU,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        I64Const(allowed[0] as i64),
        I64Const(allowed[1] as i64),
        LocalGet(2),
        I32Const(64),
        I32LtU,
        Select,
        LocalGet(2),
        I64ExtendI32U,
        I64ShrU,
        I64Const(1),
        I64And,
        I64Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        End,
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalSet(1),
        Br(0),
        End,
        End,
    ]);
    let reserved_names = [
        "arguments",
        "abstract",
        "await",
        "boolean",
        "break",
        "byte",
        "case",
        "catch",
        "char",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "double",
        "else",
        "enum",
        "export",
        "extends",
        "final",
        "finally",
        "float",
        "for",
        "function",
        "goto",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "int",
        "interface",
        "let",
        "long",
        "native",
        "new",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "short",
        "static",
        "super",
        "switch",
        "synchronized",
        "this",
        "throw",
        "throws",
        "transient",
        "try",
        "typeof",
        "var",
        "void",
        "volatile",
        "while",
        "with",
        "yield",
        "methods",
        "null",
        "constructor",
        "__proto__",
    ];
    // Schema reads validate every field. Compare only reserved spellings of the
    // same length/first unit. Compare literal units without allocating temporary
    // strings; every spelling and the preceding full character guard remain.
    let mut by_length = std::collections::BTreeMap::<usize, Vec<&str>>::new();
    for reserved in reserved_names {
        by_length.entry(reserved.len()).or_default().push(reserved);
    }
    body.extend([
        LocalGet(3),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        I32Const(0),
        ArrayGetU(STRING),
        LocalSet(2),
    ]);
    for (length, names) in by_length {
        body.extend([
            LocalGet(3),
            I32Const(length as i32),
            I32Eq,
            If(BlockType::Empty),
        ]);
        let mut by_first = std::collections::BTreeMap::<u8, Vec<&str>>::new();
        for reserved in names {
            by_first
                .entry(reserved.as_bytes()[0])
                .or_default()
                .push(reserved);
        }
        for (first, spellings) in by_first {
            body.extend([
                LocalGet(2),
                I32Const(i32::from(first)),
                I32Eq,
                If(BlockType::Empty),
            ]);
            for reserved in spellings {
                body.push(I32Const(1));
                for (index, unit) in reserved.encode_utf16().enumerate().skip(1) {
                    body.extend([
                        LocalGet(0),
                        RefCastNonNull(HeapType::Concrete(STRING)),
                        I32Const(index as i32),
                        ArrayGetU(STRING),
                        I32Const(i32::from(unit)),
                        I32Eq,
                        I32And,
                    ]);
                }
                body.extend([If(BlockType::Empty), I32Const(0), Return, End]);
            }
            body.push(End);
        }
        // Length buckets are disjoint. After every reserved spelling in this
        // bucket has failed, no later bucket can reject this fully checked name.
        body.extend([I32Const(1), Return, End]);
    }
    body.push(I32Const(1));
    let field_supported = b.function_with_locals(
        "property-field-name-supported",
        &[VALUE],
        &[ValType::I32],
        &[(3, ValType::I32)],
        &body,
    );

    field_supported
}

pub(super) fn find(b: &mut Builder, equal: u32, field_supported: u32) -> u32 {
    // Stride one is a field schema, stride two a mixed native/name table.
    let mut body = vec![];
    guard(&mut body, 0, ARGS);
    body.extend([LocalGet(2), I32Const(1), I32Eq, If(BlockType::Empty)]);
    guard(&mut body, 1, STRING);
    body.extend([
        Else,
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(STRING)),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(1),
        // I31 here is a private kind key (<= 7), not a sentinel.
        RefTestNonNull(HeapType::I31),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(1),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(7),
        I32GtU,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([End, End, End]);
    body.extend([
        LocalGet(2),
        I32Const(1),
        I32Eq,
        LocalGet(2),
        I32Const(2),
        I32Eq,
        I32Or,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.push(End);
    array(&mut body, 0);
    body.extend([ArrayLen, LocalTee(6), LocalGet(2), I32RemU, If(BlockType::Empty)]);
    nominal::error(&mut body);
    body.extend([
        End,
        I32Const(-1),
        LocalSet(5),
        // Field schemas have already established a STRING lookup key above.
        // Keep full per-entry validation, but avoid repeating stride dispatch,
        // key type tests, and identity/equality selection for every field.
        LocalGet(2),
        I32Const(1),
        I32Eq,
        If(BlockType::Empty),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
    ]);
    body.extend([LocalGet(6), I32GeU, BrIf(1)]);
    array(&mut body, 0);
    body.extend([LocalGet(3), ArrayGet(ARGS), LocalSet(4)]);
    guard(&mut body, 4, STRING);
    body.extend([
        LocalGet(4),
        Call(field_supported),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(4),
        LocalGet(1),
        Call(equal),
        If(BlockType::Empty),
        LocalGet(3),
        LocalSet(5),
        End,
        LocalGet(3),
        I32Const(1),
        I32Add,
        LocalSet(3),
        Br(0),
        End,
        End,
        Else,
        // Stride-two tables retain native-key validation and first-match
        // behavior. This is the former mixed-table scan without field branches.
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
    ]);
    body.extend([LocalGet(6), I32GeU, BrIf(1)]);
    array(&mut body, 0);
    body.extend([
        LocalGet(3),
        ArrayGet(ARGS),
        LocalSet(4),
        LocalGet(4),
        RefTestNonNull(HeapType::Concrete(STRING)),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(4),
        // I31 here is a private kind key (<= 7), not a sentinel.
        RefTestNonNull(HeapType::I31),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(4),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(9),
        I32GtU,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut body);
    body.extend([
        End,
        End,
        LocalGet(4),
        LocalGet(1),
        RefEq,
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(STRING)),
        If(BlockType::Result(ValType::I32)),
        LocalGet(4),
        LocalGet(1),
        Call(equal),
        Else,
        I32Const(0),
        End,
        I32Or,
        If(BlockType::Empty),
        LocalGet(5),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
        LocalGet(3),
        LocalSet(5),
        End,
        End,
        LocalGet(3),
        I32Const(2),
        I32Add,
        LocalSet(3),
        Br(0),
        End,
        End,
        End,
        LocalGet(5),
    ]);
    b.function_with_locals(
        "property-find",
        &[VALUE, VALUE, ValType::I32],
        &[ValType::I32],
        &[(1, ValType::I32), (1, VALUE), (2, ValType::I32)],
        &body,
    )
}
