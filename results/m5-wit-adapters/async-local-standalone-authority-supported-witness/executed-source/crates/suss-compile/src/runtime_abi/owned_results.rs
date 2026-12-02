//! Private leases for owned imported results that source has not claimed.
//! The future's ordinary two-slot outcome and first-terminal-wins contract stay
//! unchanged. Rows capture the source task before canonical handoff; callbacks
//! cannot reconstruct that task from the enclosing canonical invocation alone.
use super::*;

fn array(v: &mut Vec<Instruction<'static>>, local: u32) {
    v.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn field(v: &mut Vec<Instruction<'static>>, local: u32, slot: i32) {
    array(v, local);
    v.extend([Instruction::I32Const(slot), Instruction::ArrayGet(ARGS)]);
}
fn scan_start(v: &mut Vec<Instruction<'static>>, root: u32, rows: u32, row: u32, index: u32) {
    use Instruction::*;
    v.extend([
        GlobalGet(root),
        LocalSet(rows),
        I32Const(0),
        LocalSet(index),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(index),
    ]);
    array(v, rows);
    v.extend([ArrayLen, I32GeU, BrIf(1)]);
    array(v, rows);
    v.extend([
        LocalGet(index),
        ArrayGet(ARGS),
        LocalTee(row),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
}
fn scan_end(v: &mut Vec<Instruction<'static>>, index: u32) {
    use Instruction::*;
    v.extend([
        End,
        LocalGet(index),
        I32Const(1),
        I32Add,
        LocalSet(index),
        Br(0),
        End,
        End,
    ]);
}

/// Define before future-result so claiming cannot call user code or allocate.
pub(super) fn claim(b: &mut Builder, root: u32) {
    use Instruction::*;
    let mut v = vec![];
    scan_start(&mut v, root, 1, 2, 3);
    field(&mut v, 2, 0);
    v.extend([LocalGet(0), RefEq, If(BlockType::Empty)]);
    array(&mut v, 1);
    v.extend([
        LocalGet(3),
        RefNull(RefType::EQREF.heap_type),
        ArraySet(ARGS),
        Return,
        End,
    ]);
    scan_end(&mut v, 3);
    b.function_with_locals(
        "async-owned-result-claim",
        &[VALUE],
        &[],
        &[(2, VALUE), (1, ValType::I32)],
        &v,
    );
}

pub(super) fn intrinsics(b: &mut Builder, root: u32, invocation: u32) {
    use Instruction::*;
    let status = b.names["future-status"];
    let mut v = vec![];
    scan_start(&mut v, root, 1, 2, 3);
    field(&mut v, 2, 0);
    v.extend([
        LocalGet(0),
        RefEq,
        If(BlockType::Empty),
        LocalGet(2),
        Return,
        End,
    ]);
    scan_end(&mut v, 3);
    v.push(RefNull(RefType::EQREF.heap_type));
    let find = b.function_with_locals(
        "async-owned-result-find",
        &[VALUE],
        &[VALUE],
        &[(2, VALUE), (1, ValType::I32)],
        &v,
    );
    b.function(
        "async-owned-result-owned",
        &[VALUE],
        &[ValType::I32],
        // Only a pending producer rejects source settlement. Already terminal
        // futures keep the ordinary false/no-op outcome without claiming data.
        &[
            LocalGet(0),
            Call(status),
            I32Eqz,
            LocalGet(0),
            Call(find),
            RefIsNull,
            I32Eqz,
            I32And,
        ],
    );

    // Read-only observation of actual rooted rows and retained slot capacity.
    // No host calls, source invocation, allocation or service effects.
    let mut v = vec![I32Const(0), LocalSet(3)];
    scan_start(&mut v, root, 0, 1, 2);
    v.extend([LocalGet(3), I32Const(1), I32Add, LocalSet(3)]);
    scan_end(&mut v, 2);
    array(&mut v, 0);
    v.extend([
        ArrayLen,
        I64ExtendI32U,
        I64Const(32),
        I64Shl,
        LocalGet(3),
        I64ExtendI32U,
        I64Or,
    ]);
    b.function_with_locals(
        "suss.async.owned-result-stats",
        &[],
        &[ValType::I64],
        &[(2, VALUE), (2, ValType::I32)],
        &v,
    );

    // Register a future before allocation/handoff. Reuse vacant slots; capacity
    // is the high-water mark of live unclaimed futures, never total calls.
    let mut v = vec![
        Call(b.names["future-pending-new"]),
        LocalSet(0),
        Call(b.names["async-current-owner"]),
        LocalSet(1),
        GlobalGet(invocation),
        LocalSet(5),
        LocalGet(1),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(1),
        Call(b.names["async-task-cancel-requested"]),
        If(BlockType::Empty),
        // A consumed cancellation latch permits finally work to run. Keep its
        // owner and invocation so unclaimed work still retires at task exit.
        I32Const(1),
        LocalSet(6),
        End,
        End,
        LocalGet(0),
        LocalGet(1),
        // Canonical invocation keys use all 32 bits; i31 would alias bit31.
        LocalGet(5),
        I64ExtendI32U,
        StructNew(LONG),
        sentinel_value(NIL),
        LocalGet(6),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 5,
        },
        LocalSet(2),
        GlobalGet(root),
        LocalSet(3),
        I32Const(0),
        LocalSet(4),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
    ];
    array(&mut v, 3);
    v.extend([ArrayLen, I32GeU, BrIf(1)]);
    array(&mut v, 3);
    v.extend([LocalGet(4), ArrayGet(ARGS), RefIsNull, If(BlockType::Empty)]);
    array(&mut v, 3);
    v.extend([
        LocalGet(4),
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(0),
        Return,
        End,
        LocalGet(4),
        I32Const(1),
        I32Add,
        LocalSet(4),
        Br(0),
        End,
        End,
        LocalGet(3),
        LocalGet(2),
        Call(b.names["async-array-append"]),
        GlobalSet(root),
        LocalGet(0),
    ]);
    b.function_with_locals(
        "future-owned-pending-new",
        &[],
        &[VALUE],
        &[(4, VALUE), (3, ValType::I32)],
        &v,
    );

    // Delete the only lease before any fallible destructor. Unexpected traps
    // consume the Store; neither scheduler servicing nor claim can replay it.
    let mut v = vec![
        GlobalGet(root),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(1),
        RefNull(RefType::EQREF.heap_type),
        ArraySet(ARGS),
    ];
    field(&mut v, 0, 0);
    v.extend([Call(status), I32Eqz, If(BlockType::Empty)]);
    field(&mut v, 0, 0);
    v.extend([Call(b.names["future-cancel"]), Drop, End]);
    field(&mut v, 0, 3);
    v.extend([
        LocalTee(2),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(2),
        I32Const(0),
        ArrayNewDefault(ARGS),
        Call(b.names["invoke"]),
        Drop,
        End,
    ]);
    let discard = b.function_with_locals(
        "async-owned-result-discard",
        &[VALUE, ValType::I32],
        &[],
        &[(1, VALUE)],
        &v,
    );

    // The pack is private [payload, cleanup-closure], supplied by the codec.
    let mut v = vec![
        LocalGet(0),
        Call(find),
        LocalTee(2),
        RefIsNull,
        If(BlockType::Empty),
        Unreachable,
        End,
    ];
    array(&mut v, 2);
    v.push(I32Const(3));
    field(&mut v, 1, 1);
    v.push(ArraySet(ARGS));
    v.push(LocalGet(0));
    field(&mut v, 1, 0);
    v.extend([
        Call(b.names["future-resolve"]),
        LocalTee(3),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(0),
        Call(b.names["async-owned-result-claim"]),
    ]);
    field(&mut v, 1, 1);
    v.extend([
        I32Const(0),
        ArrayNewDefault(ARGS),
        Call(b.names["invoke"]),
        Drop,
        End,
        LocalGet(3),
    ]);
    b.function_with_locals(
        "future-owned-resolve",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(1, VALUE), (1, ValType::I32)],
        &v,
    );

    let mut v = vec![];
    field(&mut v, 0, 0);
    v.extend([
        Call(status),
        I32Const(3),
        I32Eq,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    field(&mut v, 0, 1);
    v.extend([
        LocalTee(1),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(1),
        Call(b.names["async-task-cancel-aborts-owned-result"]),
    ]);
    field(&mut v, 0, 4);
    v.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Eqz,
        I32And,
        LocalGet(1),
        Call(status),
        I32Const(2),
        I32GeU,
        I32Or,
    ]);
    let needs = b.function_with_locals(
        "async-owned-result-needs-discard",
        &[VALUE],
        &[ValType::I32],
        &[(1, VALUE)],
        &v,
    );
    for mutate in [false, true] {
        let mut v = vec![I32Const(0), LocalSet(3)];
        scan_start(&mut v, root, 0, 1, 2);
        v.extend([LocalGet(1), Call(needs), If(BlockType::Empty)]);
        if mutate {
            v.extend([
                LocalGet(1),
                LocalGet(2),
                Call(discard),
                I32Const(1),
                LocalSet(3),
            ]);
        } else {
            v.extend([I32Const(1), Return]);
        }
        v.push(End);
        scan_end(&mut v, 2);
        v.push(LocalGet(3));
        b.function_with_locals(
            if mutate {
                "async-owned-result-service"
            } else {
                "async-owned-result-service-needed"
            },
            &[],
            &[ValType::I32],
            &[(2, VALUE), (2, ValType::I32)],
            &v,
        );
    }
    let mut v = vec![I32Const(0), LocalSet(4)];
    scan_start(&mut v, root, 1, 2, 3);
    field(&mut v, 2, 2);
    v.extend([
        RefCastNonNull(HeapType::Concrete(LONG)),
        StructGet {
            struct_type_index: LONG,
            field_index: 0,
        },
        I32WrapI64,
        LocalGet(0),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(2),
        LocalGet(3),
        Call(discard),
        I32Const(1),
        LocalSet(4),
        End,
    ]);
    scan_end(&mut v, 3);
    v.push(LocalGet(4));
    b.function_with_locals(
        "async-owned-result-cancel-invocation",
        &[ValType::I32],
        &[ValType::I32],
        &[(2, VALUE), (2, ValType::I32)],
        &v,
    );
}
