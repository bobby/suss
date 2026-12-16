//! Map, token, node, and packed-storage guards.
use super::*;

pub(super) fn map(code: &mut Vec<Instruction<'static>>, slots: &EditLocals) {
    code.extend([
        Block(BlockType::Result(VALUE)),
        LocalGet(1),
        cast(HeapType::I31, 0),
        I31GetS,
        I64ExtendI32S,
        LocalSet(slots.raw_key_or_bitmap),
    ]);
    object(code, 0, slots.map_fields, 5, 0, slots.checked_object);
    require_descriptor(code, slots.checked_object, MAP);
    field(code, slots.map_fields, MAP_COUNT);
    code.extend([
        cast(HeapType::I31, 0),
        I31GetS,
        LocalTee(slots.map_count),
        I32Const(0x3fff_ffff),
        I32GeU,
    ]);
    miss(code);
    field(code, slots.map_fields, MAP_EDIT);
    code.push(LocalSet(slots.edit));
    object(code, slots.edit, slots.node_fields, 0, 0, slots.checked_object);
    require_descriptor(code, slots.checked_object, TOKEN);
    field(code, slots.map_fields, MAP_ROOT);
    code.push(LocalSet(slots.node));
    code.extend(hash_long_in(slots.raw_key_or_bitmap, slots.hash_scratch));
}

pub(super) fn node(code: &mut Vec<Instruction<'static>>, slots: &EditLocals) {
    object(code, slots.node, slots.node_fields, 3, 1, slots.checked_object);
    field(code, slots.node_fields, NODE_EDIT);
    code.extend([LocalGet(slots.edit), RefEq, I32Eqz]);
    miss(code);
    // Both supported node classes have [edit bitmap-or-count object-array].
    // Validate nominal identity before looking through the object-array wrapper.
    descriptor(code, slots.checked_object, BITMAP);
    descriptor(code, slots.checked_object, ARRAY);
    code.extend([I32Or, I32Eqz]);
    miss(code);
    field(code, slots.node_fields, NODE_STORAGE);
    storage(code, 1, slots.node_storage);
    code.extend([
        LocalGet(slots.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(slots.capacity),
    ]);
}
