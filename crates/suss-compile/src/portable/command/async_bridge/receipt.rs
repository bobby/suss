//! Convert canonical copy results into the existing operation journal's receipts.
//! A readable is the waitable itself. Its full handle stays in the argument frame,
//! independent of the packed subtask receipts used by ordinary imports.
use super::{Instruction, Read, mem};
use Instruction::*;

pub(super) fn event(reader: Option<Read>) -> i32 {
    if reader.is_some() { 4 } else { 1 }
}

/// The frame starts with the single future parameter. Only subtask IDs are packed.
pub(super) fn handle(reader: Option<Read>) -> Vec<Instruction<'static>> {
    if reader.is_some() {
        vec![LocalGet(4), I32Load(mem())]
    } else {
        vec![LocalGet(5), I32Const(4), I32ShrU]
    }
}

/// Local 5 holds the canonical receipt. Local 6 feeds the journal's initial state.
pub(super) fn initial(
    body: &mut Vec<Instruction<'static>>,
    reader: Option<Read>,
    drop_readable: u32,
) {
    if reader.is_none() {
        body.extend([LocalGet(5), I32Const(15), I32And, LocalSet(6)]);
        return;
    }
    // Blocked retains the reader and joins it to the invocation's waitable set.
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

/// A future's item count is always zero. Completed (0) and Cancelled (2)
/// correspond to returned (2) and cancelled (4) in the subtask journal.
/// Reads cannot observe an unwritten, dropped writer.
pub(super) fn terminal(body: &mut Vec<Instruction<'static>>) {
    body.extend([
        LocalTee(2),
        I32Const(!2),
        I32And,
        If(wasm_encoder::BlockType::Empty),
        Unreachable,
        End,
        LocalGet(2),
        I32Const(2),
        I32Add,
    ]);
}

/// An async cancellation may itself block. Leave that receipt untouched so the
/// journal rejoins the reader and waits for the producer's acknowledgment.
pub(super) fn cancellation(body: &mut Vec<Instruction<'static>>) {
    body.extend([
        LocalTee(2),
        I32Const(-1),
        I32Eq,
        If(wasm_encoder::BlockType::Result(wasm_encoder::ValType::I32)),
        I32Const(-1),
        Else,
        LocalGet(2),
    ]);
    terminal(body);
    body.push(End);
}
