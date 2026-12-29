//! Errors for a value that lacks a protocol method or named member, or that
//! cannot be called. Core installs a function that words them (#935).
use super::*;
use Instruction::*;

const HANDLER_GLOBAL: u32 = MAP_ENTRY_DESCRIPTOR_GLOBAL + 12;

/// `missing-method` takes the member's name, a string or nil, and the value.
/// `not-callable` takes the value. Both always throw.
pub(super) fn functions(b: &mut Builder) {
    // The handler is a function of exactly two arguments.
    let handle = |body: &mut Vec<Instruction<'static>>, member: &[Instruction<'static>], value: u32| {
        let handler = [GlobalGet(HANDLER_GLOBAL), RefCastNonNull(HeapType::Concrete(CLOSURE))];
        body.extend([GlobalGet(HANDLER_GLOBAL), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty)]);
        body.extend(handler.iter().cloned());
        body.extend(member.iter().cloned());
        body.push(LocalGet(value));
        body.extend(handler);
        body.extend([
            StructGet { struct_type_index: CLOSURE, field_index: CLOSURE_CODE },
            StructGet { struct_type_index: CODE, field_index: CODE_ENTRY + 2 },
            CallRef(CALL + 2), Call(THROW_FUNCTION), Unreachable, End,
        ]);
    };
    let mut body = vec![];
    handle(&mut body, &[LocalGet(0)], 1);
    nominal::error(&mut body);
    b.function("missing-method", &[VALUE, VALUE], &[], &body);
    let mut body = vec![];
    handle(&mut body, &[sentinel_value(TRUE)], 0);
    throw_described(&mut body, 2, "Not callable"); // The fixed descriptor, before core loads.
    b.function("not-callable", &[VALUE], &[], &body);
}

pub(super) fn append(b: &mut Builder, globals: &GlobalSection) {
    assert_eq!(globals.len(), HANDLER_GLOBAL + 1);
    b.function("missing-method-install", &[VALUE], &[VALUE], &[LocalGet(0), GlobalSet(HANDLER_GLOBAL), sentinel_value(NIL)]);
}
