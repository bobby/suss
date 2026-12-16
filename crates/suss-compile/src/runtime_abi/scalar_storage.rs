//! Runtime allocation and access for primitive scalar storage.
use super::*;


pub(super) fn strings_and_args(b: &mut Builder) {
    use Instruction::*;
    let string = HeapType::Concrete(STRING);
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
}

/// `string-join(array)` (#446): the concatenation of an object array's
/// strings, in order, as one allocation: `str`'s variadic arity, which
/// concatenated pairwise and so copied its result once per argument. An
/// element that isn't a string throws, as `string-concat` does.
pub(super) fn string_join(b: &mut Builder) {
    use Instruction::*;
    // Param 0 the array. Locals: 1 its storage, 2 index, 3 length so far,
    // 4 the result, 5 an element, 6 the next length.
    let string = HeapType::Concrete(STRING);
    let element = [LocalGet(1), LocalGet(2), ArrayGet(ARGS), RefCastNonNull(string)];
    let each = |body: Vec<Instruction<'static>>| {
        let mut code = vec![I32Const(0), LocalSet(2), Block(BlockType::Empty), Loop(BlockType::Empty)];
        code.extend([LocalGet(2), LocalGet(1), ArrayLen, I32GeU, BrIf(1)]);
        code.extend(body);
        code.extend([LocalGet(2), I32Const(1), I32Add, LocalSet(2), Br(0), End, End]);
        code
    };
    let mut code = vec![
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(PACKED)),
        StructGet { struct_type_index: PACKED, field_index: 0 },
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalSet(1),
    ];
    // A part that isn't a string, as a toString may return, throws as
    // string-concat's operand check does; so does a total past i32.
    let mut total = vec![LocalGet(1), LocalGet(2), ArrayGet(ARGS), RefTestNonNull(string), I32Eqz, If(BlockType::Empty)];
    total.extend(numeric::error("String concatenation requires string operands", 4));
    total.push(End);
    total.extend(element.clone());
    total.extend([ArrayLen, LocalGet(3), I32Add, LocalTee(6), LocalGet(3), I32LtU, If(BlockType::Empty)]);
    total.extend(numeric::error("Numeric conversion scratch allocation failed", 5));
    total.extend([End, LocalGet(6), LocalSet(3)]);
    code.extend(each(total));
    code.extend([LocalGet(3), ArrayNewDefault(STRING), LocalSet(4), I32Const(0), LocalSet(3)]);
    let mut copy = element.to_vec();
    copy.extend([
        LocalSet(5),
        LocalGet(4),
        LocalGet(3),
        LocalGet(5),
        I32Const(0),
        LocalGet(5),
        ArrayLen,
        ArrayCopy { array_type_index_dst: STRING, array_type_index_src: STRING },
        LocalGet(3),
        LocalGet(5),
        ArrayLen,
        I32Add,
        LocalSet(3),
    ]);
    code.extend(each(copy));
    code.push(LocalGet(4));
    let nullable = |heap_type| ValType::Ref(RefType { nullable: true, heap_type });
    b.function_with_locals(
        "string-join",
        &[VALUE],
        &[VALUE],
        &[(1, nullable(HeapType::Concrete(ARGS))), (2, ValType::I32), (2, nullable(string)), (1, ValType::I32)],
        &code,
    );
}
