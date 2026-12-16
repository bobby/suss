//! Edits and traversal of owned ArrayNodes.
use super::*;

pub(super) fn edit(code: &mut Vec<Instruction<'static>>, slots: &EditLocals, leaf: u32) {
    // ArrayNode: exactly32 slots and a supported count. Missing children are
    // built privately before publication; existing children retain edit checks.
    field(code, slots.node_fields, NODE_STATE);
    code.extend([
        cast(HeapType::I31, 1),
        I31GetS,
        LocalTee(slots.slot_count),
        I32Const(32),
        I32GtU,
        LocalGet(slots.capacity),
        I32Const(32),
        I32Ne,
        I32Or,
    ]);
    miss(code);
    code.extend([LocalGet(slots.shift), I32Const(30), I32GeU]);
    miss(code);
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        ArrayGet(ARGS),
        LocalTee(slots.node),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(slots.slot_count),
        I32Const(32),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(slots.edit),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        I32Const(5),
        I32Add,
        LocalGet(1),
        LocalGet(2),
        Call(leaf),
        LocalSet(slots.node),
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        LocalGet(slots.node),
        ArraySet(ARGS),
        LocalGet(slots.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STATE),
        LocalGet(slots.slot_count),
        I32Const(1),
        I32Add,
        RefI31,
        ArraySet(ARGS),
    ]);
    increment_map_count(code, slots);
    code.extend([
        LocalGet(0),
        Return,
        End,
        LocalGet(slots.node_storage),
        LocalSet(slots.parent_storage),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        LocalSet(slots.parent_index),
        LocalGet(slots.shift),
        I32Const(5),
        I32Add,
        LocalSet(slots.shift),
    ]);
}
