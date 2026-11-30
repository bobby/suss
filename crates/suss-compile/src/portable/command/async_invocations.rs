//! Rooted state for suspended canonical invocations. Slot zero holds the
//! invocation key; neither another public context slot nor a suspended Wasm
//! stack is needed. The bound matches the existing context registry.
use super::{emit, emit_with_locals};
use crate::runtime_abi;
use wasm_encoder::*;

const VALUE: ValType = ValType::Ref(RefType::EQREF);
const ROW: u32 = runtime_abi::TYPE_COUNT;
const CAPACITY: i32 = 64;
const ROWS: u32 = 9;
const NEXT: u32 = 10;
const SLOT: u32 = 11;
const LIVE: u32 = 12;

pub(super) fn types(types: &mut TypeSection) {
    types.ty().struct_((0..4).map(|i| FieldType {
        element_type: StorageType::Val(if i == 0 { VALUE } else { ValType::I32 }),
        mutable: false,
    }));
}
pub(super) fn globals(globals: &mut GlobalSection) {
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            Instruction::I32Const(CAPACITY),
            Instruction::ArrayNewDefault(runtime_abi::ARGS),
        ]),
    );
    for initial in [i32::MAX, -1, 0] {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(initial),
        );
    }
}
fn rows(body: &mut Vec<Instruction<'static>>) {
    body.extend([
        Instruction::GlobalGet(ROWS),
        Instruction::RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
    ]);
}
fn field(body: &mut Vec<Instruction<'static>>, index: u32) {
    body.extend([
        Instruction::LocalGet(1),
        Instruction::RefCastNonNull(HeapType::Concrete(ROW)),
        Instruction::StructGet {
            struct_type_index: ROW,
            field_index: index,
        },
    ]);
}
fn clear(body: &mut Vec<Instruction<'static>>) {
    use Instruction::*;
    body.extend([runtime_abi::sentinel_value(runtime_abi::NIL), GlobalSet(1)]);
    for global in [2, 3, 4, 5, 6, 8] {
        body.extend([I32Const(0), GlobalSet(global)]);
    }
    body.extend([I32Const(-1), GlobalSet(SLOT)]);
}

/// Emit allocate, restore, save and retire, in that order. Driver globals are
/// scratch only while a Wasm entry/callback runs. The row owns every suspended
/// task root and its cancellation intent. Failed Stores retain both row and
/// scratch roots until their host disposes of the Store.
pub(super) fn functions(
    types: &mut TypeSection,
    functions: &mut FunctionSection,
    code: &mut CodeSection,
    next_type: &mut u32,
    context: u32,
    context_set: u32,
) {
    use Instruction::*;
    let ty = *next_type;
    *next_type += 1;
    types.ty().function([], []);
    for _ in 0..4 {
        functions.function(ty);
    }
    let mut body = vec![
        Call(context),
        If(BlockType::Empty),
        Unreachable,
        End,
        I32Const(0),
        LocalSet(0),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(0),
        I32Const(CAPACITY),
        I32GeU,
        If(BlockType::Empty),
        Unreachable,
        End,
    ];
    rows(&mut body);
    body.extend([
        LocalGet(0),
        ArrayGet(runtime_abi::ARGS),
        RefIsNull,
        BrIf(1),
        LocalGet(0),
        I32Const(1),
        I32Add,
        LocalSet(0),
        Br(0),
        End,
        End,
        LocalGet(0),
        GlobalSet(SLOT),
        GlobalGet(NEXT),
        I32Const(1),
        I32Add,
        GlobalSet(NEXT),
        GlobalGet(NEXT),
        I32Eqz,
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(NEXT),
        GlobalSet(3),
    ]);
    rows(&mut body);
    body.extend([
        GlobalGet(SLOT),
        runtime_abi::sentinel_value(runtime_abi::NIL),
        I32Const(0),
        GlobalGet(3),
        I32Const(0),
        StructNew(ROW),
        ArraySet(runtime_abi::ARGS),
        GlobalGet(LIVE),
        I32Const(1),
        I32Add,
        GlobalSet(LIVE),
        End,
    ]);
    emit_with_locals(code, [(1, ValType::I32)], body);

    let mut body = vec![
        I32Const(0),
        LocalSet(0),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(0),
        I32Const(CAPACITY),
        I32GeU,
        If(BlockType::Empty),
        Unreachable,
        End,
    ];
    rows(&mut body);
    body.extend([
        LocalGet(0),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(1),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    field(&mut body, 2);
    body.extend([
        Call(context),
        I32Eq,
        BrIf(2),
        End,
        LocalGet(0),
        I32Const(1),
        I32Add,
        LocalSet(0),
        Br(0),
        End,
        End,
        LocalGet(0),
        GlobalSet(SLOT),
    ]);
    for (field_index, global) in [(0, 1), (1, 2), (2, 3), (3, 8)] {
        field(&mut body, field_index);
        body.push(GlobalSet(global));
    }
    body.extend([I32Const(1), GlobalSet(4), End]);
    emit_with_locals(code, [(1, ValType::I32), (1, VALUE)], body);

    let mut body = vec![GlobalGet(4), If(BlockType::Empty)];
    rows(&mut body);
    body.extend([
        GlobalGet(SLOT),
        GlobalGet(1),
        GlobalGet(2),
        GlobalGet(3),
        GlobalGet(8),
        StructNew(ROW),
        ArraySet(runtime_abi::ARGS),
        End,
    ]);
    clear(&mut body);
    body.push(End);
    emit(code, body);

    let mut body = vec![];
    rows(&mut body);
    body.extend([
        GlobalGet(SLOT),
        RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }),
        ArraySet(runtime_abi::ARGS),
        GlobalGet(LIVE),
        I32Const(1),
        I32Sub,
        GlobalSet(LIVE),
        I32Const(0),
        Call(context_set),
        End,
    ]);
    emit(code, body);
}

pub(super) fn live() -> Instruction<'static> {
    Instruction::GlobalGet(LIVE)
}
