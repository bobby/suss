//! Convert canonical copy results into the existing operation journal's receipts.
//! A readable is the waitable itself. Its full handle stays in the argument frame,
//! independent of the packed subtask receipts used by ordinary imports.
use super::{Instruction, Transfer, mem};
use Instruction::*;

pub(super) fn event(transfer: Option<Transfer>) -> i32 {
    transfer.map_or(1, |op| {
        (if op.stream { 2 } else { 4 }) + i32::from(op.writer)
    })
}

/// The frame starts with the single future parameter. Only subtask IDs are packed.
pub(super) fn handle(transfer: Option<Transfer>) -> Vec<Instruction<'static>> {
    if transfer.is_some() {
        vec![LocalGet(4), I32Load(mem())]
    } else {
        vec![LocalGet(5), I32Const(4), I32ShrU]
    }
}

/// Local 5 holds the canonical receipt. Local 6 feeds the journal's initial state.
pub(super) fn initial(
    body: &mut Vec<Instruction<'static>>,
    transfer: Option<Transfer>,
    drop_readable: u32,
) {
    if transfer.is_none() {
        body.extend([LocalGet(5), I32Const(15), I32And, LocalSet(6)]);
        return;
    }
    // Blocked retains the transfer and joins it to the invocation's waitable set.
    // An immediate read still owns the handle, unlike an immediate subtask return.
    body.extend([
        LocalGet(5),
        I32Const(-1),
        I32Eq,
        If(wasm_encoder::BlockType::Result(wasm_encoder::ValType::I32)),
        I32Const(1),
        Else,
        LocalGet(5),
        If(wasm_encoder::BlockType::Empty),
        Unreachable,
        End,
        LocalGet(4),
        I32Load(mem()),
        Call(drop_readable),
        I32Const(2),
        End,
        LocalSet(6),
    ]);
}

/// A write can also report Dropped (1), mapped to journal status 3.
/// A future's item count is always zero. Completed (0) and Cancelled (2)
/// correspond to returned (2) and cancelled (4) in the subtask journal.
/// Reads cannot observe an unwritten, dropped writer.
pub(super) fn terminal(body: &mut Vec<Instruction<'static>>, writer: bool) {
    body.extend([
        LocalTee(2),
        I32Const(if writer { 2 } else { !2 }),
        if writer { I32GtU } else { I32And },
        If(wasm_encoder::BlockType::Empty),
        Unreachable,
        End,
        LocalGet(2),
        I32Const(2),
        I32Add,
    ]);
}

/// An async cancellation may itself block. Leave that receipt untouched so the
/// journal rejoins the transfer and waits for the producer's acknowledgment.
pub(super) fn cancellation(body: &mut Vec<Instruction<'static>>, writer: bool) {
    body.extend([
        LocalTee(2),
        I32Const(-1),
        I32Eq,
        If(wasm_encoder::BlockType::Result(wasm_encoder::ValType::I32)),
        I32Const(-1),
        Else,
        LocalGet(2),
    ]);
    terminal(body, writer);
    body.push(End);
}
