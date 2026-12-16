//! Map, token, node, and packed-storage guards.
use super::*;

pub(super) fn map(code: &mut Vec<Instruction<'static>>, l: &EditLocals) {
    code.extend([
        Block(BlockType::Result(VALUE)),
        LocalGet(1),
        cast(HeapType::I31, 0),
        I31GetS,
        I64ExtendI32S,
        LocalSet(l.raw_key_or_bitmap),
    ]);
    object(code, 0, l.map_fields, 5, 0, l.checked_object);
    require_descriptor(code, l.checked_object, MAP);
    field(code, l.map_fields, MAP_COUNT);
    code.extend([
        cast(HeapType::I31, 0),
        I31GetS,
        LocalTee(l.map_count),
        I32Const(0x3fff_ffff),
        I32GeU,
    ]);
    miss(code);
    field(code, l.map_fields, MAP_EDIT);
    code.push(LocalSet(l.edit));
    object(code, l.edit, l.node_fields, 0, 0, l.checked_object);
    require_descriptor(code, l.checked_object, TOKEN);
    field(code, l.map_fields, MAP_ROOT);
    code.push(LocalSet(l.node));
    code.extend(hash_long_in(l.raw_key_or_bitmap, l.hash_scratch));
}

pub(super) fn node(code: &mut Vec<Instruction<'static>>, l: &EditLocals) {
    object(code, l.node, l.node_fields, 3, 1, l.checked_object);
    field(code, l.node_fields, NODE_EDIT);
    code.extend([LocalGet(l.edit), RefEq, I32Eqz]);
    miss(code);
    // Both supported node classes have [edit bitmap-or-count object-array].
    // Validate nominal identity before looking through the object-array wrapper.
    descriptor(code, l.checked_object, BITMAP);
    descriptor(code, l.checked_object, ARRAY);
    code.extend([I32Or, I32Eqz]);
    miss(code);
    field(code, l.node_fields, NODE_STORAGE);
    storage(code, 1, l.node_storage);
    code.extend([
        LocalGet(l.node_storage),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(l.capacity),
    ]);
}
