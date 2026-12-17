//! Stream receipts include both a status and an acknowledged element count.
//! Dispatch on the owning waitable before interpreting any stream event.
use super::*;
use Instruction::*;

pub(super) fn initial(body: &mut Vec<Instruction<'static>>, accept: u32) {
    body.extend([
        LocalGet(4),
        LocalGet(5),
        Call(accept),
        LocalTee(6),
        I32Const(-1),
        I32Eq,
        If(BlockType::Empty),
        I32Const(1),
        LocalSet(6),
        End,
    ]);
}

pub(super) fn complete(body: &mut Vec<Instruction<'static>>, accept: u32, join: u32) {
    // Unlink the waitable before dropping it or moving it into the next read.
    field(body, 5, 6);
    body.push(If(BlockType::Empty));
    progress_call(body, 5, 6, 0, &[LocalGet(1), I32Const(0), Call(join)]);
    body.push(End);
    field(body, 5, 4);
    body.extend([LocalGet(2), Call(accept), LocalSet(2)]);
}
