use super::*;

// A cancellation request is a rooted registration, not a terminal future write.
// Its flag 2 survives consumption as a latch through suspending cleanup.
pub(super) fn cancellation_exports(b: &mut Builder) {
    use Instruction::*;
    let append = b.names["async-array-append"];
    let read = b.names["async-continuation-read"];
    let status = b.names["future-status"];
    b.function(
        "async-cancelled-dependency-is",
        &[VALUE],
        &[ValType::I32],
        &[LocalGet(0), GlobalGet(DEPENDENCY_CANCEL_GLOBAL), RefEq],
    );

    // Filter either row or queue arrays without mutating a published snapshot.
    // Keep-token is used when dispatching cancellation to retain its latch.
    // Parameters: array, owner, rows?, keep-token. Locals: out, entry, token, i.
    let mut body = vec![
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(4),
        I32Const(0),
        LocalSet(7),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(7),
    ];
    arr(&mut body, 0);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 0);
    body.extend([
        LocalGet(7),
        ArrayGet(ARGS),
        LocalSet(5),
        LocalGet(2),
        If(BlockType::Result(VALUE)),
    ]);
    item(&mut body, 5, 0);
    body.extend([
        Else,
        LocalGet(5),
        End,
        LocalSet(6),
        LocalGet(6),
        LocalGet(3),
        RefEq,
    ]);
    producer(&mut body, 6, read);
    body.extend([
        LocalGet(1),
        RefEq,
        I32Eqz,
        I32Or,
        If(BlockType::Empty),
        LocalGet(4),
        LocalGet(5),
        Call(append),
        LocalSet(4),
        End,
        LocalGet(7),
        I32Const(1),
        I32Add,
        LocalSet(7),
        Br(0),
        End,
        End,
        LocalGet(4),
    ]);
    let filter = b.function_with_locals(
        "async-owner-filter",
        &[VALUE, VALUE, ValType::I32, VALUE],
        &[VALUE],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );

    // A newer generation makes consumed ordinary registrations obsolete. Keep
    // the current generation's tombstone (duplicate protection), cancellation
    // latches, and all pending/queued rows. The active record roots an executing
    // callback independently of these rows.
    let mut body = vec![
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(3),
        I32Const(0),
        LocalSet(6),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(6),
    ];
    arr(&mut body, 0);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 0);
    body.extend([LocalGet(6), ArrayGet(ARGS), LocalSet(4)]);
    item(&mut body, 4, 0);
    body.push(LocalSet(5));
    item(&mut body, 4, 1);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU, I32Const(2), I32Eq]);
    registration_item(&mut body, 5, 0);
    body.extend([LocalGet(1), RefEq, I32And]);
    registration_item(&mut body, 5, 3);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalGet(2),
        I32LtU,
        I32And,
    ]);
    registration_item(&mut body, 5, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Ne,
        I32And,
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(4),
        Call(append),
        LocalSet(3),
        End,
        LocalGet(6),
        I32Const(1),
        I32Add,
        LocalSet(6),
        Br(0),
        End,
        End,
        LocalGet(3),
    ]);
    b.function_with_locals(
        "async-registration-compact",
        &[VALUE, VALUE, ValType::I32],
        &[VALUE],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );

    // An unconsumed request takes precedence over terminal publication by the
    // currently executing callback. After cancellation dispatch, cleanup owns
    // the outcome and may fail instead of cancelling.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(1)];
    item(&mut body, 1, 0);
    body.extend([
        LocalSet(1),
        I32Const(0),
        LocalSet(4),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 1);
    body.extend([LocalGet(4), ArrayGet(ARGS), LocalSet(2)]);
    item(&mut body, 2, 0);
    body.push(LocalSet(3));
    registration_item(&mut body, 3, 4);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU, I32Const(2), I32Eq]);
    producer(&mut body, 3, read);
    body.extend([LocalGet(0), RefEq, I32And]);
    item(&mut body, 2, 1);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Ne,
        I32And,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        LocalGet(4),
        I32Const(1),
        I32Add,
        LocalSet(4),
        Br(0),
        End,
        End,
        I32Const(0),
    ]);
    b.function_with_locals(
        "async-owner-cancellation-pending",
        &[VALUE],
        &[ValType::I32],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );

    // Producer services need the retained cancellation latch, including a
    // consumed request whose owner is still Pending while finally suspends.
    // Do not reuse async-owner-cancellation-pending: that terminal arbitration
    // helper deliberately excludes consumed phase-2 rows.
    for protect_cleanup in [false, true] {
        let mut body = vec![
            LocalGet(0),
            Call(status),
            I32Eqz,
            I32Eqz,
            If(BlockType::Empty),
            I32Const(0),
            Return,
            End,
            GlobalGet(SCHEDULER_GLOBAL),
            LocalSet(1),
        ];
        item(&mut body, 1, 0);
        body.extend([
            LocalSet(1),
            I32Const(0),
            LocalSet(4),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(4),
        ]);
        arr(&mut body, 1);
        body.extend([ArrayLen, I32GeU, BrIf(1)]);
        arr(&mut body, 1);
        body.extend([LocalGet(4), ArrayGet(ARGS), LocalSet(2)]);
        item(&mut body, 2, 0);
        body.push(LocalSet(3));
        registration_item(&mut body, 3, 4);
        body.extend([RefCastNonNull(HeapType::I31), I31GetU, I32Const(2), I32Eq]);
        producer(&mut body, 3, read);
        body.extend([
            LocalGet(0),
            RefEq,
            I32And,
        ]);
        if protect_cleanup {
            // A deferred cancellation must not abort an owned completion already
            // awaited by finally. Use the actual continuation unwind state, not
            // whether cancellation happened before or after the operation began.
            registration_item(&mut body, 3, 0);
            body.extend([
                Call(b.names["async-continuation-cleanup-active"]),
                I32Eqz,
                I32And,
            ]);
        }
        body.extend([
            If(BlockType::Empty),
            I32Const(1),
            Return,
            End,
            LocalGet(4),
            I32Const(1),
            I32Add,
            LocalSet(4),
            Br(0),
            End,
            End,
            I32Const(0),
        ]);
        b.function_with_locals(
            if protect_cleanup { "async-task-cancel-aborts-owned-result" } else { "async-task-cancel-requested" },
            &[VALUE],
            &[ValType::I32],
            &[(3, VALUE), (1, ValType::I32)],
            &body,
        );
    }
    // Active roots already commit before dispatch; reading ownership executes
    // no source and does not switch frames or invocation selection.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 3);
    body.extend([
        LocalTee(0),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Result(VALUE)),
        sentinel_value(NIL),
        Else,
    ]);
    item(&mut body, 0, 0);
    body.extend([Call(read), LocalSet(0)]);
    item(&mut body, 0, 4);
    body.push(End);
    b.function_with_locals("async-current-owner", &[], &[VALUE], &[(1, VALUE)], &body);

    // Request accepts active owners too. It queues work, never invokes the
    // resume closure. The active record independently roots the old callback.
    // Parameters owner; locals old, rows, queue, token, cont, state, resume,
    // new-rows, new-queue, active, candidate (1..11); i/gen (12..13).
    let mut body = vec![
        LocalGet(0),
        Call(status),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(1),
    ];
    item(&mut body, 1, 0);
    body.push(LocalSet(2));
    item(&mut body, 1, 1);
    body.push(LocalSet(3));
    body.extend([
        sentinel_value(NIL),
        LocalSet(4),
        I32Const(0),
        LocalSet(12),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(12),
    ]);
    arr(&mut body, 2);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 2);
    body.extend([
        LocalGet(12),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(11),
    ]);
    producer(&mut body, 11, read);
    body.extend([LocalGet(0), RefEq, If(BlockType::Empty)]);
    registration_item(&mut body, 11, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Eq,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(11),
        LocalSet(4),
        End,
        LocalGet(12),
        I32Const(1),
        I32Add,
        LocalSet(12),
        Br(0),
        End,
        End,
    ]);
    item(&mut body, 1, 3);
    body.extend([
        LocalTee(10),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    item(&mut body, 10, 0);
    body.extend([Call(read), LocalSet(6)]);
    item(&mut body, 6, 4);
    body.extend([LocalGet(0), RefEq, If(BlockType::Empty)]);
    item(&mut body, 10, 2);
    body.extend([
        LocalSet(4),
        End,
        End,
        LocalGet(4),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Empty),
    ]);
    error(&mut body); // Pending storage without a task registration is not a task.
    body.push(End);
    registration_item(&mut body, 4, 0);
    body.extend([LocalTee(5), Call(read), LocalSet(6)]);
    registration_item(&mut body, 4, 2);
    body.push(LocalSet(7));
    item(&mut body, 6, 5);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalTee(13),
        I32Const(0x7fffffff),
        I32Eq,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.extend([
        End,
        GlobalGet(REGISTRATION_GLOBAL),
        LocalGet(5),
        LocalGet(0),
        LocalGet(7),
        LocalGet(13),
        I32Const(1),
        I32Add,
        RefI31,
        I32Const(2),
        RefI31,
        LocalGet(4),
        Call(b.names["async-registration-invocation"]),
        Call(b.names["long-box-u32"]),
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 6,
        },
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(OBJECT),
        LocalSet(4),
        LocalGet(5),
        Call(b.names["async-continuation-cleanup-active"]),
        If(BlockType::Empty),
        LocalGet(2),
        LocalSet(8),
        LocalGet(3),
        LocalSet(9),
        Else,
        LocalGet(2),
        LocalGet(0),
        I32Const(1),
        sentinel_value(NIL),
        Call(filter),
        LocalSet(8),
        LocalGet(3),
        LocalGet(0),
        I32Const(0),
        sentinel_value(NIL),
        Call(filter),
        LocalSet(9),
        End,
        LocalGet(8),
        LocalGet(4),
        I32Const(1),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        Call(append),
        LocalSet(8),
        LocalGet(9),
        LocalGet(4),
        Call(append),
        LocalSet(9),
    ]);
    // One publication simultaneously invalidates old awaits and roots the
    // cancellation request. Fuel interruption has no partially accepted request.
    snapshot(&mut body, 1, 8, 9);
    body.push(Call(b.names["async-wake-notify"]));
    body.push(I32Const(1));
    b.function_with_locals(
        "async-task-cancel",
        &[VALUE],
        &[ValType::I32],
        &[(11, VALUE), (2, ValType::I32)],
        &body,
    );
}

pub(super) fn task_exports(b: &mut Builder) {
    use Instruction::*;
    // Queue the initial event using a private already-ready nil dependency.
    // Initial=1 is allocated into the token before queue publication; the pump
    // delivers event-kind 0/value nil, distinct from an awaited Ready event.
    b.function_with_locals(
        "async-task-start",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &[
            LocalGet(0),
            Call(b.names["async-continuation-read"]),
            Drop,
            Call(b.names["future-pending-new"]),
            LocalSet(2),
            LocalGet(2),
            sentinel_value(NIL),
            Call(b.names["future-resolve"]),
            Drop,
            LocalGet(0),
            LocalGet(2),
            LocalGet(1),
            I32Const(1),
            Call(b.names["async-registration-create"]),
        ],
    );
    // Lowering has already committed the next PC/live/unwind/frame and advanced
    // generation. A yield queues that exact state, without a fake dependency.
    // The owner is a storage placeholder; flag 3 bypasses dependency readiness.
    let mut body = vec![
        LocalGet(0),
        LocalGet(0),
        Call(b.names["async-continuation-read"]),
        LocalSet(2),
    ];
    item(&mut body, 2, 4);
    body.extend([
        LocalGet(1),
        I32Const(3),
        Call(b.names["async-registration-create"]),
    ]);
    b.function_with_locals(
        "async-task-yield",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );

    // Compiler-driven cleanup must have emptied the unwind stack before calling
    // this terminal publication. A request to cancel is not this operation.
    let mut body = vec![
        LocalGet(0),
        Call(b.names["async-continuation-read"]),
        LocalSet(3),
        LocalGet(1),
        I32Const(1),
        I32LtU,
        LocalGet(1),
        I32Const(3),
        I32GtU,
        I32Or,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.push(End);
    item(&mut body, 3, 2);
    body.extend([
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(1),
        I32Const(CANCELLED),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(2),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.extend([End, End]);
    item(&mut body, 3, 4);
    body.push(LocalSet(4));
    body.extend([
        LocalGet(1),
        I32Const(READY),
        I32Eq,
        LocalGet(4),
        Call(b.names["async-owner-cancellation-pending"]),
        I32And,
        If(BlockType::Empty),
        I32Const(CANCELLED),
        LocalSet(1),
        sentinel_value(NIL),
        LocalSet(2),
        End,
    ]);
    body.extend([
        LocalGet(1),
        I32Const(CANCELLED),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        LocalGet(4),
        Call(b.names["future-cancel"]),
        Else,
        LocalGet(1),
        I32Const(READY),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        LocalGet(4),
        LocalGet(2),
        Call(b.names["future-resolve"]),
        Else,
        LocalGet(4),
        LocalGet(2),
        Call(b.names["future-reject"]),
        End,
        End,
        LocalSet(5),
        Call(b.names["async-scheduler-prune"]),
        Drop,
        LocalGet(5),
    ]);
    b.function_with_locals(
        "async-task-complete",
        &[VALUE, ValType::I32, VALUE],
        &[ValType::I32],
        &[(2, VALUE), (1, ValType::I32)],
        &body,
    );
}
