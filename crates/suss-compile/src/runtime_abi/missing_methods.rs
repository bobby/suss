//! Errors for a protocol method or named member that a value does not have.
//! Core installs a function that words them (#935).
use super::*;
use Instruction::*;

const HANDLER_GLOBAL: u32 = MAP_ENTRY_DESCRIPTOR_GLOBAL + 12;

/// `missing-method` takes the member's name, a string or nil, and the value.
/// It always throws.
pub(super) fn function(b: &mut Builder, invoke: u32) {
    let mut body = vec![
        GlobalGet(HANDLER_GLOBAL), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty),
        GlobalGet(HANDLER_GLOBAL),
        LocalGet(0), LocalGet(1), ArrayNewFixed { array_type_index: ARGS, array_size: 2 },
        Call(invoke), Call(THROW_FUNCTION), Unreachable, End,
    ];
    nominal::error(&mut body);
    b.function("missing-method", &[VALUE, VALUE], &[], &body);
}

pub(super) fn append(b: &mut Builder, globals: &GlobalSection) {
    assert_eq!(globals.len(), HANDLER_GLOBAL + 1);
    b.function("missing-method-install", &[VALUE], &[VALUE], &[LocalGet(0), GlobalSet(HANDLER_GLOBAL), sentinel_value(NIL)]);
}
