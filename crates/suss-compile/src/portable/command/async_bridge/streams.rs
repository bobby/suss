//! A stream callback includes a status and an acknowledged element count.
//! Dispatch on the owning waitable before interpreting its receipt.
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

pub(super) fn complete(
    body: &mut Vec<Instruction<'static>>,
    accept: u32,
    join: u32,
    set: u32,
    status: u32,
    writer: bool,
) {
    // Unlink the waitable before dropping it, moving it into the next
    // result, or resubmitting the unacknowledged suffix.
    field(body, 5, 6);
    body.push(If(BlockType::Empty));
    progress_call(body, 5, 6, 0, &[LocalGet(1), I32Const(0), Call(join)]);
    body.push(End);
    field(body, 5, 4);
    body.push(LocalGet(2));
    if writer {
        field(body, 5, 5);
        body.extend([I32Const(1), I32Eq]);
        field(body, 5, 2);
        body.extend([Call(status), I32Eqz, I32And]);
    }
    body.extend([Call(accept), LocalSet(2)]);
    if writer {
        body.extend([LocalGet(2), I32Const(-1), I32Eq, If(BlockType::Empty)]);
        progress_call(body, 5, 6, 1, &[LocalGet(1), Call(set), Call(join)]);
        body.extend([I32Const(1), Return, End]);
    }
}
