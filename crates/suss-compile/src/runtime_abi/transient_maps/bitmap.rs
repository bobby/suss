//! Edits of owned BitmapIndexedNodes.
use super::*;

/// Emits the bitmap arm inside the assoc traversal loop. A child descent
/// returns to that loop. A failed check exits before the first store.
pub(super) fn edit(code: &mut Vec<Instruction<'static>>, l: &EditLocals, b: &Builder, split: u32, promote: u32) {
    descriptor(code, l.checked_object, BITMAP);
    code.push(If(BlockType::Empty));
    // Bitmap is exactly a signed int32, either i31 or a boxed long.
    field(code, l.node_fields, NODE_STATE);
    code.extend([
        LocalTee(l.slot_key),
        RefTestNonNull(HeapType::I31),
        If(BlockType::Result(ValType::I32)),
        LocalGet(l.slot_key),
        RefCastNonNull(HeapType::I31),
        I31GetS,
        Else,
        LocalGet(l.slot_key),
        cast(HeapType::Concrete(LONG), 3),
        StructGet {
            struct_type_index: LONG,
            field_index: 0,
        },
        LocalTee(l.raw_key_or_bitmap),
        I64Const(i32::MIN as i64),
        I64LtS,
        LocalGet(l.raw_key_or_bitmap),
        I64Const(i32::MAX as i64),
        I64GtS,
        I32Or,
    ]);
    miss(code);
    code.extend([
        LocalGet(l.raw_key_or_bitmap),
        I32WrapI64,
        End,
        LocalTee(l.bitmap),
        I32Popcnt,
        LocalTee(l.slot_count),
        I32Const(1),
        I32Shl,
        LocalGet(l.capacity),
        I32GtU,
    ]);
    miss(code);
    code.extend([
        I32Const(1),
        LocalGet(l.hash),
        LocalGet(l.shift),
        I32ShrU,
        I32Const(31),
        I32And,
        I32Shl,
        LocalTee(l.insertion_bit),
        I32Const(1),
        I32Sub,
        LocalGet(l.bitmap),
        I32And,
        I32Popcnt,
        I32Const(1),
        I32Shl,
        LocalSet(l.pair_offset),
        LocalGet(l.bitmap),
        LocalGet(l.insertion_bit),
        I32And,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    insert(code, l, b, promote);
    replace_or_descend(code, l, split);
}

fn insert(code: &mut Vec<Instruction<'static>>, l: &EditLocals, b: &Builder, promote: u32) {
    // New leaf: reserve storage before writes. Odd/truncated storage declines;
    // a full bitmap node promotes only after every old key passes preflight.
    code.extend([LocalGet(l.capacity), I32Const(1), I32And]);
    miss(code);
    code.extend([
        I32Const(0),
        LocalSet(l.replace_storage),
        LocalGet(l.node_storage),
        LocalSet(l.next_storage),
        LocalGet(l.capacity),
        LocalGet(l.slot_count),
        I32Const(1),
        I32Add,
        I32Const(1),
        I32Shl,
        I32LtU,
        If(BlockType::Empty),
        LocalGet(l.slot_count),
        I32Const(16),
        I32GeU,
        If(BlockType::Empty),
        LocalGet(l.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(l.edit),
        LocalGet(l.bitmap),
        LocalGet(l.node_storage),
        LocalGet(1),
        LocalGet(2),
        LocalGet(l.hash),
        LocalGet(l.shift),
        Call(promote),
        LocalTee(l.node),
        sentinel_value(UNDEFINED),
        RefEq,
    ]);
    miss(code);
    // Publish the fresh promoted node in the map root or its parent slot.
    code.extend([
        LocalGet(l.parent_storage),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(l.map_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(MAP_ROOT),
        LocalGet(l.node),
        ArraySet(ARGS),
        Else,
        LocalGet(l.parent_storage),
        RefAsNonNull,
        LocalGet(l.parent_index),
        LocalGet(l.node),
        ArraySet(ARGS),
        End,
    ]);
    increment_map_count(code, l);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);
    code.extend([
        LocalGet(l.slot_count),
        I32Const(4),
        I32Add,
        I32Const(1),
        I32Shl,
        ArrayNewDefault(ARGS),
        LocalTee(l.next_storage),
        I32Const(0),
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        LocalGet(l.slot_count),
        I32Const(1),
        I32Shl,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        I32Const(1),
        LocalSet(l.replace_storage),
        End,
    ]);
    // In-place edits become visible at the copy below. For grown storage
    // the array remains private until it is installed on the bitmap node.
    // array.copy is overlap-safe; no callback can observe the private slots.
    code.extend([
        LocalGet(l.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(2),
        I32Add,
        LocalGet(l.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        LocalGet(l.slot_count),
        I32Const(1),
        I32Shl,
        LocalGet(l.pair_offset),
        I32Sub,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
        LocalGet(l.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        LocalGet(1),
        ArraySet(ARGS),
        LocalGet(l.next_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(l.replace_storage),
        If(BlockType::Empty),
        LocalGet(l.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STORAGE),
        LocalGet(l.next_storage),
        RefAsNonNull,
        I32Const(0),
        RefI31,
        StructNew(PACKED),
        ArraySet(ARGS),
        End,
        LocalGet(l.node_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(NODE_STATE),
        LocalGet(l.bitmap),
        LocalGet(l.insertion_bit),
        I32Or,
        Call(b.names["long-box-i32"]),
        ArraySet(ARGS),
    ]);
    increment_map_count(code, l);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);

}

fn replace_or_descend(code: &mut Vec<Instruction<'static>>, l: &EditLocals, split: u32) {
    // Existing slot: either descend without changing its ancestors, replace a
    // reference-identical i31 key's value, or let source handle key collision.
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        ArrayGet(ARGS),
        LocalTee(l.slot_key),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(l.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        ArrayGet(ARGS),
        LocalSet(l.node),
        LocalGet(l.node_storage),
        LocalSet(l.parent_storage),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        LocalSet(l.parent_index),
        LocalGet(l.shift),
        I32Const(5),
        I32Add,
        LocalSet(l.shift),
        Br(2),
        End,
        LocalGet(l.slot_key),
        LocalGet(1),
        RefEq,
        If(BlockType::Empty),
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(0),
        Return,
        End,
        LocalGet(l.shift),
        I32Const(30),
        I32GeU,
    ]);
    miss(code);
    code.extend([LocalGet(l.edit), LocalGet(l.slot_key)]);
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        ArrayGet(ARGS),
        LocalGet(1),
        LocalGet(2),
        LocalGet(l.shift),
        I32Const(5),
        I32Add,
        LocalGet(l.hash),
        Call(split),
        LocalTee(l.node),
        sentinel_value(UNDEFINED),
        RefEq,
    ]);
    miss(code);
    // The split succeeded privately. Replace the leaf pair with its child.
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        sentinel_value(NIL),
        ArraySet(ARGS),
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(l.pair_offset),
        I32Const(1),
        I32Add,
        LocalGet(l.node),
        ArraySet(ARGS),
    ]);
    increment_map_count(code, l);
    code.extend([
        LocalGet(0),
        Return,
        End,
    ]);
}
