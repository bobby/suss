//! Canonical future.write owns its buffers until the peer consumes or drops
//! the value. Cancellation returns the writable end, so the previously checked
//! terminal transfer has to run before that handle can be dropped.
use super::*;
use Instruction::*;

pub(super) struct Hooks {
    pub pair: u32,
    pub release: u32,
    pub outcome: u32,
    pub fallback: Option<u32>,
    pub close_local: u32,
}

pub(super) fn imports(
    mut add: impl FnMut(&str, &str, Vec<ValType>, Vec<ValType>) -> u32,
    stream: bool,
) -> Hooks {
    let i = ValType::I32;
    Hooks {
        pair: add(
            "suss.codecs",
            "writer-pair",
            vec![i, VALUE, VALUE],
            vec![VALUE, VALUE],
        ),
        release: add("suss.codecs", "release-arguments", vec![VALUE], vec![]),
        outcome: add(
            "suss.codecs",
            "write-outcome",
            vec![i; 1 + usize::from(stream)],
            vec![VALUE],
        ),
        fallback: (!stream).then(|| add("suss.codecs", "write-terminal", vec![i], vec![i])),
        close_local: add("suss.codecs", "retire-local-reader", vec![VALUE], vec![]),
    }
}

impl Hooks {
    pub fn publish(&self, body: &mut Vec<Instruction<'static>>) {
        // No peer has seen this reader yet. A nonempty first write blocks.
        body.extend([LocalGet(5), I32Const(-1), I32Ne]);
        if self.fallback.is_none() {
            body.extend([LocalGet(5), I32Eqz, I32Eqz, I32And]);
        }
        body.extend([
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(8),
            RefCastNonNull(HeapType::Concrete(RECORD)),
            LocalGet(4),
            LocalGet(9),
            LocalGet(11),
            Call(self.pair),
            LocalSet(9),
            StructSet {
                struct_type_index: RECORD,
                field_index: 11,
            },
            LocalGet(5),
            I32Const(2),
            I32Add,
            LocalSet(6),
        ]);
    }

    pub fn empty(&self, body: &mut Vec<Instruction<'static>>, drop_task: u32) {
        if self.fallback.is_some() {
            body.push(Unreachable);
        } else {
            body.extend([LocalGet(4), I32Load(mem()), Call(drop_task)]);
            field(body, 8, 2);
            body.extend([LocalGet(4), I32Const(2), Call(self.outcome)]);
        }
    }

    pub fn outcome(&self, body: &mut Vec<Instruction<'static>>) {
        if self.fallback.is_none() {
            field(body, 5, 4);
        }
        body.extend([LocalGet(2), Call(self.outcome)]);
    }

    pub fn drain(&self) -> Vec<Instruction<'static>> {
        let mut body = scan_prefix();
        field(&mut body, 3, 0);
        body.extend([LocalGet(0), I32Eq, If(BlockType::Empty)]);
        // A transferred reader belongs to the receiver. A reader still local
        // when the invocation exits would leave its writer waiting forever.
        field(&mut body, 3, 11);
        body.extend([
            Call(self.close_local),
            LocalGet(2),
            I32Const(1),
            I32Add,
            LocalSet(2),
            End,
        ]);
        scan_suffix(&mut body);
        body
    }
}

/// Enter the mandatory terminal copy only on an actual Cancelled receipt.
/// Inline and deferred acknowledgments both pass here. A late Completed or
/// Dropped consumes the operation without sending a second value.
pub(super) fn terminal(body: &mut Vec<Instruction<'static>>, fallback: u32) {
    field(body, 0, 9);
    body.extend([I32Const(4), I32Eq, If(BlockType::Empty)]);
    field_set(body, 0, 5, &[I32Const(3)]);
    body.extend([LocalGet(0), RefCastNonNull(HeapType::Concrete(RECORD))]);
    field(body, 0, 4);
    body.extend([
        Call(fallback),
        LocalTee(2),
        I32Const(-1),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        I32Const(-1),
        Else,
        LocalGet(2),
        I32Const(1),
        I32GtU,
        If(BlockType::Empty),
        Unreachable,
        End,
        LocalGet(2),
        I32Const(2),
        I32Add,
        End,
        StructSet {
            struct_type_index: RECORD,
            field_index: 9,
        },
        End,
    ]);
}
