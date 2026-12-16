//! Edits and traversal of owned ArrayNodes.
use super::*;

pub(super) fn edit(code: &mut Vec<Instruction<'static>>, l: &EditLocals, leaf: u32) {
    // ArrayNode: exactly32 slots and a supported count. Missing children are
    // built privately before publication; existing children retain edit checks.
    field(code, l.node_fields, NODE_STATE);
    code.extend([
        cast(HeapType::I31, 1),
        I31GetS,
        LocalTee(l.slot_count),
        I32Const(32),
        I32GtU,
        LocalGet(l.capacity),
        I32Const(32),
        I32Ne,
        I32Or,
    ]);
    miss(code);
    code.extend([LocalGet(l.shift), I32Const(30), I32GeU]);
    miss(code);
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.hash),
        LocalGet(l.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        ArrayGet(ARGS),
        LocalTee(l.node),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(l.slot_count),
        I32Const(32),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(l.edit),
        LocalGet(l.hash),
        LocalGet(l.shift),
        I32Const(5),
        I32Add,
        LocalGet(1),
        LocalGet(2),
        Call(leaf),
        LocalSet(l.node),
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.hash),
        LocalGet(l.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        LocalGet(l.node),
        ArraySet(ARGS),
        LocalGet(l.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STATE),
        LocalGet(l.slot_count),
        I32Const(1),
        I32Add,
        RefI31,
        ArraySet(ARGS),
    ]);
    increment_map_count(code, l);
    code.extend([
        LocalGet(0),
        Return,
        End,
        LocalGet(l.node_storage),
        LocalSet(l.parent_storage),
        LocalGet(l.hash),
        LocalGet(l.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        LocalSet(l.parent_index),
        LocalGet(l.shift),
        I32Const(5),
        I32Add,
        LocalSet(l.shift),
}
