//! String.charAt uses a checked int index and returns one UTF-16 code unit.
use super::*;
use Instruction::*;
const METHOD_ROOT: u32 = arrays::RETIRED_JOIN_ACTIVE + 1;

pub(super) fn append_globals(globals: &mut GlobalSection) {
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([sentinel_value(NIL)]),
    );
}

pub(super) fn functions(b: &mut Builder) -> Vec<u32> {
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(STRING)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    nominal::error(&mut body);
    body.extend([
        End,
        LocalGet(1),
        Call(b.names["number-cast-int-raw"]),
        I32WrapI64,
        LocalTee(2),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        ArrayLen,
        I32GeU, // Also rejects negative indices.
        If(BlockType::Empty),
    ]);
    nominal::message_error(&mut body, "String index out of bounds");
    body.extend([
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(STRING)),
        LocalGet(2),
        ArrayGetU(STRING),
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: 1,
        },
    ]);
    let scalar = b.function_with_locals(
        "string-char-at",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, ValType::I32)],
        &body,
    );
    let anchored = b.count;
    b.functions.function(INVOKE);
    let mut code = vec![
        LocalGet(1),
        ArrayLen,
        I32Const(2),
        I32Ne,
        If(BlockType::Empty),
    ];
    nominal::error(&mut code);
    code.extend([
        End,
        LocalGet(1),
        I32Const(0),
        ArrayGet(ARGS),
        LocalGet(1),
        I32Const(1),
        ArrayGet(ARGS),
        Call(scalar),
        End,
    ]);
    let mut function = Function::new([]);
    for instruction in code {
        function.instruction(&instruction);
    }
    b.code.function(&function);
    b.count += 1;
    let detached = b.count;
    b.functions.function(INVOKE);
    let mut code = vec![];
    nominal::error(&mut code);
    code.push(End);
    let mut function = Function::new([]);
    for instruction in code {
        function.instruction(&instruction);
    }
    b.code.function(&function);
    b.count += 1;
    b.function(
        "string-char-at-method",
        &[],
        &[VALUE],
        &[
            GlobalGet(METHOD_ROOT),
            sentinel_value(NIL),
            RefEq,
            If(BlockType::Empty),
            GlobalGet(object_methods::TAG_GLOBAL),
            sentinel_value(NIL),
            RefFunc(anchored),
            I32Const(1),
            I32Const(-1),
            Call(b.names["closure-new"]),
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 1,
            },
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(7),
            RefFunc(detached),
            I32Const(0),
            I32Const(-1),
            Call(b.names["closure-new"]),
            GlobalSet(METHOD_ROOT),
            End,
            GlobalGet(METHOD_ROOT),
        ],
    );
    vec![anchored, detached]
}
