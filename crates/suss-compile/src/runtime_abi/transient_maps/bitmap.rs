//! Edits of owned BitmapIndexedNodes.
use super::*;

/// Emits the bitmap arm inside the assoc traversal loop. A child descent
/// returns to that loop. A failed check exits before the first store.
pub(super) fn edit(code: &mut Vec<Instruction<'static>>, slots: &EditLocals, b: &Builder, split: u32, promote: u32) {
    descriptor(code, slots.checked_object, BITMAP);
    code.push(If(BlockType::Empty));
    // Bitmap is exactly a signed int32, either i31 or a boxed long.
    field(code, slots.node_fields, NODE_STATE);
    code.extend([
        LocalTee(slots.slot_key),
        RefTestNonNull(HeapType::I31),
        If(BlockType::Result(ValType::I32)),
        LocalGet(slots.slot_key),
        RefCastNonNull(HeapType::I31),
        I31GetS,
        Else,
        LocalGet(slots.slot_key),
        cast(HeapType::Concrete(LONG), 3),
        StructGet {
            struct_type_index: LONG,
            field_index: 0,
        },
        LocalTee(slots.raw_key_or_bitmap),
        I64Const(i32::MIN as i64),
        I64LtS,
        LocalGet(slots.raw_key_or_bitmap),
        I64Const(i32::MAX as i64),
        I64GtS,
        I32Or,
    ]);
    miss(code);
    code.extend([
        LocalGet(slots.raw_key_or_bitmap),
        I32WrapI64,
        End,
        LocalTee(slots.bitmap),
        I32Popcnt,
        LocalTee(slots.slot_count),
        I32Const(1),
        I32Shl,
        LocalGet(slots.capacity),
        I32GtU,
    ]);
    miss(code);
    code.extend([
        I32Const(1),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        I32Shl,
        LocalTee(slots.insertion_bit),
        I32Const(1),
        I32Sub,
        LocalGet(slots.bitmap),
        I32And,
        I32Popcnt,
        I32Const(1),
        I32Shl,
        LocalSet(slots.pair_offset),
        LocalGet(slots.bitmap),
        LocalGet(slots.insertion_bit),
        I32And,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    insert(code, slots, b, promote);
    replace_or_descend(code, slots, split);
}

fn insert(code: &mut Vec<Instruction<'static>>, slots: &EditLocals, b: &Builder, promote: u32) {
    // New leaf: reserve storage before writes. Odd/truncated storage declines;
    // a full bitmap node promotes only after every old key passes preflight.
    code.extend([LocalGet(slots.capacity), I32Const(1), I32And]);
    miss(code);
    code.extend([
        I32Const(0),
        LocalSet(slots.replace_storage),
        LocalGet(slots.node_storage),
        LocalSet(slots.next_storage),
        LocalGet(slots.capacity),
        LocalGet(slots.slot_count),
        I32Const(1),
        I32Add,
        I32Const(1),
        I32Shl,
        I32LtU,
        If(BlockType::Empty),
        LocalGet(slots.slot_count),
        I32Const(16),
        I32GeU,
        If(BlockType::Empty),
        LocalGet(slots.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(slots.edit),
        LocalGet(slots.bitmap),
        LocalGet(slots.node_storage),
        LocalGet(1),
        LocalGet(2),
        LocalGet(slots.hash),
        LocalGet(slots.shift),
        Call(promote),
        LocalTee(slots.node),
        sentinel_value(UNDEFINED),
        RefEq,
    ]);
    miss(code);
    // Publish the fresh promoted node in the map root or its parent slot.
    code.extend([
        LocalGet(slots.parent_storage),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(slots.map_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(MAP_ROOT),
        LocalGet(slots.node),
        ArraySet(ARGS),
        Else,
        LocalGet(slots.parent_storage),
        RefAsNonNull,
        LocalGet(slots.parent_index),
        LocalGet(slots.node),
        ArraySet(ARGS),
        End,
    ]);
    increment_map_count(code, slots);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);
    code.extend([
        LocalGet(slots.slot_count),
        I32Const(4),
        I32Add,
        I32Const(1),
        I32Shl,
        ArrayNewDefault(ARGS),
        LocalTee(slots.next_storage),
        I32Const(0),
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        LocalGet(slots.slot_count),
        I32Const(1),
        I32Shl,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        I32Const(1),
        LocalSet(slots.replace_storage),
        End,
    ]);
    // In-place edits become visible at the copy below. For grown storage
    // the array remains private until it is installed on the bitmap node.
    // array.copy is overlap-safe; no callback can observe the private slots.
    code.extend([
        LocalGet(slots.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(2),
        I32Add,
        LocalGet(slots.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        LocalGet(slots.slot_count),
        I32Const(1),
        I32Shl,
        LocalGet(slots.pair_offset),
        I32Sub,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        LocalGet(slots.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        LocalGet(1),
        ArraySet(ARGS),
        LocalGet(slots.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(slots.replace_storage),
        If(BlockType::Empty),
        LocalGet(slots.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STORAGE),
        LocalGet(slots.next_storage),
        RefAsNonNull,
        I32Const(0),
        RefI31,
        StructNew(PACKED),
        ArraySet(ARGS),
        End,
        LocalGet(slots.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STATE),
        LocalGet(slots.bitmap),
        LocalGet(slots.insertion_bit),
        I32Or,
        Call(b.names["long-box-i32"]),
        ArraySet(ARGS),
    ]);
    increment_map_count(code, slots);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);

}

fn replace_or_descend(code: &mut Vec<Instruction<'static>>, slots: &EditLocals, split: u32) {
    // Existing slot: either descend without changing its ancestors, replace a
    // reference-identical i31 key's value, or let source handle key collision.
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        ArrayGet(ARGS),
        LocalTee(slots.slot_key),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(slots.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        ArrayGet(ARGS),
        LocalSet(slots.node),
        LocalGet(slots.node_storage),
        LocalSet(slots.parent_storage),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        LocalSet(slots.parent_index),
        LocalGet(slots.shift),
        I32Const(5),
        I32Add,
        LocalSet(slots.shift),
        Br(2),
        End,
        LocalGet(slots.slot_key),
        LocalGet(1),
        RefEq,
        If(BlockType::Empty),
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(0),
        Return,
        End,
        LocalGet(slots.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([LocalGet(slots.edit), LocalGet(slots.slot_key)]);
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        ArrayGet(ARGS),
        LocalGet(1),
        LocalGet(2),
        LocalGet(slots.shift),
        I32Const(5),
        I32Add,
        LocalGet(slots.hash),
        Call(split),
        LocalTee(slots.node),
        sentinel_value(UNDEFINED),
        RefEq,
    ]);
    miss(code);
    // The split succeeded privately. Replace the leaf pair with its child.
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        sentinel_value(NIL),
        ArraySet(ARGS),
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(slots.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(slots.node),
        ArraySet(ARGS),
    ]);
    increment_map_count(code, slots);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);
}
