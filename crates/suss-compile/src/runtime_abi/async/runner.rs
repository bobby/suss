use super::*;

pub(super) fn scheduler_runner(b: &mut Builder, refresh: u32, _enqueue: u32) {
    use Instruction::*;
    let find = b.names["async-registration-find"];
    let status = b.names["future-status"];
    let read = b.names["async-continuation-read"];
    let commit = b.names["async-continuation-commit"];
    let prune = b.names["async-scheduler-prune"];
    let service = b.names["async-producer-service"];
    let mut body = vec![
        LocalGet(0),
        Call(b.names["async-registration-generation"]),
        Drop,
    ];
    producer(&mut body, 0, read);
    body.extend([Call(status), I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    body.extend([Call(prune), I32Eqz, I32Eqz]);
    b.function(
        "async-registration-retire",
        &[VALUE],
        &[ValType::I32],
        &body,
    );

    // Normal and language-error exits restore the caller. Host trap recovery
    // restores the rooted caller separately and never replays a consumed token.
    // Active: [continuation,caller-frame,registration,caller-invocation].
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 3);
    body.extend([
        LocalTee(1),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Empty),
        Call(prune),
        Drop,
        Call(service),
        Drop,
        Return,
        End,
    ]);
    item(&mut body, 1, 3);
    body.extend([
        Call(b.names["number-unbox"]),
        I32TruncF64U,
        GlobalSet(INVOCATION_GLOBAL),
    ]);
    item(&mut body, 1, 1);
    body.extend([
        Call(b.names["dynamic-switch"]),
        Drop,
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(0),
    ]);
    item(&mut body, 0, 0);
    item(&mut body, 0, 1);
    item(&mut body, 0, 2);
    body.extend([
        sentinel_value(NIL),
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 4,
        },
        GlobalSet(SCHEDULER_GLOBAL),
        Call(prune),
        Drop,
        Call(service),
        Drop,
    ]);
    let recover = b.function_with_locals(
        "async-scheduler-finish-turn",
        &[],
        &[],
        &[(2, VALUE)],
        &body,
    );

    // Host calls only after a trapped run-one, with fresh fuel. Keep active
    // rooted until failure publication succeeds; retry cannot replay effects.
    // The original Wasmtime trap remains the host error, not a language throw.
    b.function(
        "async-runtime-trap-is",
        &[VALUE],
        &[ValType::I32],
        &[LocalGet(0), GlobalGet(TRAP_VALUE_GLOBAL), RefEq],
    );
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 3);
    body.extend([
        LocalTee(1),
        sentinel_value(NIL),
        RefEq,
        If(BlockType::Empty),
        Call(prune),
        Drop,
        Call(service),
        Drop,
        Return,
        End,
    ]);
    item(&mut body, 1, 3);
    body.extend([
        Call(b.names["number-unbox"]),
        I32TruncF64U,
        GlobalSet(INVOCATION_GLOBAL),
    ]);
    item(&mut body, 1, 1);
    body.extend([Call(b.names["dynamic-switch"]), Drop]);
    item(&mut body, 1, 0);
    body.extend([Call(read), LocalSet(0)]);
    item(&mut body, 0, 4);
    body.extend([
        GlobalGet(TRAP_VALUE_GLOBAL),
        Call(b.names["future-reject"]),
        Drop,
        Call(recover),
    ]);
    b.function_with_locals("async-scheduler-recover", &[], &[], &[(2, VALUE)], &body);

    // Values 0..9: old,rows,queue,token,newrows,newqueue,continuation,
    // next-state,caller-frame,language-payload. Integers 10=index,11=event,
    // 12=caught,13=stale. Each call executes at most one compiled resume.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 3);
    body.extend([sentinel_value(NIL), RefEq, I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    body.extend([
        // Retire cancelled/terminal operations before matching or dispatch.
        // Service settlement refreshes ready work but never resumes source.
        Call(service),
        Drop,
        Call(refresh),
        Drop,
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(0),
    ]);
    item(&mut body, 0, 0);
    body.push(LocalSet(1));
    item(&mut body, 0, 1);
    body.push(LocalSet(2));
    arr(&mut body, 2);
    body.extend([
        ArrayLen,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    body.extend([
        I32Const(0),
        LocalSet(15),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(15),
    ]);
    arr(&mut body, 2);
    body.extend([
        ArrayLen,
        I32GeU,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    arr(&mut body, 2);
    body.extend([
        LocalGet(15),
        ArrayGet(ARGS),
        LocalSet(3),
        LocalGet(10001),
        I32Eqz,
    ]);
    body.extend([
        LocalGet(3),
        Call(b.names["async-registration-invocation"]),
        LocalGet(10000),
        I32Eq,
        I32Or,
        BrIf(1),
        LocalGet(15),
        I32Const(1),
        I32Add,
        LocalSet(15),
        Br(0),
        End,
        End,
    ]);
    registration_item(&mut body, 3, 0);
    body.extend([LocalTee(6), Call(read), LocalSet(7)]);
    registration_item(&mut body, 3, 4);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU, LocalSet(14)]);
    body.extend([
        LocalGet(14),
        I32Const(2),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        LocalGet(6),
        Call(b.names["async-continuation-cleanup-active"]),
        Else,
        I32Const(0),
        End,
        If(BlockType::Empty),
    ]);
    // Removing the queued request while retaining its phase-0 row is atomic.
    // Preserve existing cleanup waiters; refresh will requeue when cleanup exits.
    body.extend([
        LocalGet(1),
        Call(b.names["async-snapshot-copy"]),
        LocalSet(4),
        LocalGet(1),
        LocalGet(3),
        Call(find),
        LocalSet(10),
    ]);
    arr(&mut body, 4);
    body.extend([
        LocalGet(10),
        LocalGet(3),
        I32Const(0),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        ArraySet(ARGS),
    ]);
    body.extend([
        LocalGet(2),
        LocalGet(3),
        Call(b.names["async-queue-without-token"]),
        LocalSet(5),
    ]);
    snapshot(&mut body, 0, 4, 5);
    body.extend([I32Const(1), Return, End]);
    // Cancellation tokens remain valid across active-turn suspension. Other
    // tokens must match their committed generation exactly.
    body.extend([
        LocalGet(14),
        I32Const(2),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
        Else,
    ]);
    item(&mut body, 7, 5);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU]);
    registration_item(&mut body, 3, 3);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Ne,
        End,
        LocalSet(13),
    ]);
    // Preparation is retryable before claim. Cancellation generation is the
    // maximum of the request target and latest state, not a repeated increment.
    body.extend([
        LocalGet(13),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(7),
        Call(b.names["async-snapshot-copy"]),
        LocalSet(7),
        LocalGet(14),
        I32Const(2),
        I32Eq,
        If(BlockType::Empty),
    ]);
    item(&mut body, 7, 5);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU, LocalSet(16)]);
    registration_item(&mut body, 3, 3);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalGet(16),
        I32GtU,
        If(BlockType::Empty),
    ]);
    registration_item(&mut body, 3, 3);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU, LocalSet(16), End]);
    arr(&mut body, 7);
    body.extend([
        I32Const(5),
        LocalGet(16),
        RefI31,
        ArraySet(ARGS),
        End,
        LocalGet(14),
        I32Const(2),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        I32Const(CANCELLED),
        Else,
        LocalGet(14),
        I32Const(1),
        I32Eq,
        LocalGet(14),
        I32Const(3),
        I32Eq,
        I32Or,
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
        Else,
    ]);
    registration_item(&mut body, 3, 1);
    body.extend([
        Call(status),
        LocalTee(15),
        I32Const(CANCELLED),
        I32Eq,
        If(BlockType::Result(ValType::I32)),
        I32Const(FAILED),
        Else,
        LocalGet(15),
        End,
        End,
        End,
        LocalSet(11),
    ]);
    arr(&mut body, 7);
    body.extend([I32Const(6), LocalGet(11), RefI31, ArraySet(ARGS)]);
    arr(&mut body, 7);
    body.extend([
        I32Const(7),
        LocalGet(14),
        I32Eqz,
        If(BlockType::Result(VALUE)),
        LocalGet(15),
        I32Const(CANCELLED),
        I32Eq,
        If(BlockType::Result(VALUE)),
        GlobalGet(DEPENDENCY_CANCEL_GLOBAL),
        Else,
    ]);
    registration_item(&mut body, 3, 1);
    body.extend([
        Call(b.names["future-result"]),
        End,
        Else,
        sentinel_value(NIL),
        End,
        ArraySet(ARGS),
        LocalGet(6),
        LocalGet(7),
        Call(commit),
        Drop,
        End,
        LocalGet(14),
        I32Const(2),
        I32Eq,
        If(BlockType::Empty),
    ]);
    // An active source callback may have registered a new await after requesting
    // cancellation. Remove it at dispatch, retaining only this request's latch.
    producer(&mut body, 3, read);
    body.push(LocalSet(9));
    body.extend([
        LocalGet(1),
        LocalGet(9),
        I32Const(1),
        LocalGet(3),
        Call(b.names["async-owner-filter"]),
        LocalSet(1),
        LocalGet(2),
        LocalGet(9),
        I32Const(0),
        LocalGet(3),
        Call(b.names["async-owner-filter"]),
        LocalSet(2),
        End,
    ]);
    body.extend([LocalGet(1), LocalGet(3), Call(find), LocalSet(10)]);
    arr(&mut body, 1);
    body.extend([ArrayLen, ArrayNewDefault(ARGS), LocalSet(4)]);
    arr(&mut body, 4);
    body.push(I32Const(0));
    arr(&mut body, 1);
    body.push(I32Const(0));
    arr(&mut body, 1);
    body.extend([
        ArrayLen,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
    ]);
    arr(&mut body, 4);
    body.extend([
        LocalGet(10),
        LocalGet(3),
        I32Const(2),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        ArraySet(ARGS),
    ]);
    body.extend([
        LocalGet(2),
        LocalGet(3),
        Call(b.names["async-queue-without-token"]),
        LocalSet(5),
    ]);
    body.extend([LocalGet(13), If(BlockType::Empty)]);
    snapshot(&mut body, 0, 4, 5);
    body.extend([
        I32Const(1),
        Return,
        End,
        Call(b.names["dynamic-save"]),
        LocalSet(8),
        GlobalGet(INVOCATION_GLOBAL),
        LocalSet(16),
        LocalGet(4),
        LocalGet(5),
    ]);
    item(&mut body, 0, 2);
    body.extend([
        LocalGet(6),
        LocalGet(8),
        LocalGet(3),
        LocalGet(16),
        Call(b.names["long-box-u32"]),
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 4,
        },
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 4,
        },
        GlobalSet(SCHEDULER_GLOBAL),
    ]);
    body.extend([
        Block(BlockType::Empty),
        Block(BlockType::Result(VALUE)),
        TryTable(
            BlockType::Empty,
            Cow::Owned(vec![wasm_encoder::Catch::One { tag: 0, label: 0 }]),
        ),
    ]);
    body.extend([
        LocalGet(3),
        Call(b.names["async-registration-invocation"]),
        GlobalSet(INVOCATION_GLOBAL),
    ]);
    item(&mut body, 7, 3);
    body.extend([Call(b.names["dynamic-switch"]), Drop]);
    registration_item(&mut body, 3, 2);
    body.extend([
        LocalGet(6),
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 1,
        },
        Call(b.names["invoke"]),
        Drop,
        Br(2),
        End,
        Unreachable,
        End,
        LocalSet(9),
        I32Const(1),
        LocalSet(12),
        End,
    ]);
    // Restore before completion/pruning (which may allocate or exhaust fuel).
    body.extend([
        LocalGet(16),
        GlobalSet(INVOCATION_GLOBAL),
        LocalGet(8),
        Call(b.names["dynamic-switch"]),
        Drop,
        LocalGet(12),
        If(BlockType::Empty),
    ]);
    producer(&mut body, 3, read);
    body.extend([
        LocalGet(9),
        Call(b.names["future-reject"]),
        Drop,
        End,
        Call(recover),
        I32Const(1),
    ]);
    // Keep original local numbering while adding private selector parameters.
    for instruction in &mut body {
        match instruction {
            LocalGet(n) | LocalSet(n) | LocalTee(n) => {
                *n = match *n {
                    10000 => 0,
                    10001 => 1,
                    n => n + 2,
                };
            }
            _ => {}
        }
    }
    let run = b.function_with_locals(
        "async-scheduler-run-selected",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
        &[(10, VALUE), (7, ValType::I32)],
        &body,
    );
    b.function(
        "async-scheduler-run-one",
        &[],
        &[ValType::I32],
        &[I32Const(0), I32Const(0), Call(run)],
    );
    b.function(
        "async-run-invocation",
        &[ValType::I32],
        &[ValType::I32],
        &[LocalGet(0), I32Const(1), Call(run)],
    );
    // Pure idle proof over private global scheduler state. Queue length alone
    // misses ready dependencies, cancellation, terminal rows and actionable stream service.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 3);
    body.extend([sentinel_value(NIL), RefEq, I32Eqz]);
    item(&mut body, 0, 1);
    body.extend([
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Or,
        Call(b.names["stream-service-needed"]),
        I32Or,
        Call(b.names["async-owned-result-service-needed"]),
        I32Or,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    item(&mut body, 0, 0);
    body.extend([
        LocalSet(1),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 1);
    body.extend([LocalGet(3), ArrayGet(ARGS), LocalSet(2)]);
    item(&mut body, 2, 0);
    body.push(LocalSet(2));
    producer(&mut body, 2, read);
    body.extend([
        Call(status),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    // Start/cancel registrations need dispatch without inspecting their sentinel
    // dependency. Ordinary await registrations need refresh when it is terminal.
    registration_item(&mut body, 2, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32GeU,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    registration_item(&mut body, 2, 1);
    body.extend([
        Call(status),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        LocalGet(3),
        I32Const(1),
        I32Add,
        LocalSet(3),
        Br(0),
        End,
        End,
        I32Const(0),
    ]);
    b.function_with_locals(
        "async-scheduler-dispatch-needed",
        &[],
        &[ValType::I32],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );

    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 0);
    body.extend([RefCastNonNull(HeapType::Concrete(ARGS)), ArrayLen]);
    item(&mut body, 0, 1);
    body.extend([RefCastNonNull(HeapType::Concrete(ARGS)), ArrayLen]);
    b.function_with_locals(
        "async-scheduler-counts",
        &[],
        &[ValType::I32, ValType::I32],
        &[(1, VALUE)],
        &body,
    );
}

// Determine task ownership from the scheduler's private rooted registrations,
// including an active callback. No public object field or invented marker is
// used. Terminal storage remains subject to future-status validation.
pub(super) fn source_api_cancellation(b: &mut Builder) {
    use Instruction::*;
    let read = b.names["async-continuation-read"];
    let mut body = vec![
        LocalGet(0),
        Call(b.names["future-status"]),
        I32Const(0),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(1),
    ];
    item(&mut body, 1, 0);
    body.extend([
        LocalSet(2),
        I32Const(0),
        LocalSet(4),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
    ]);
    arr(&mut body, 2);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 2);
    body.extend([LocalGet(4), ArrayGet(ARGS), LocalSet(3)]);
    item(&mut body, 3, 0);
    body.push(LocalSet(3));
    producer(&mut body, 3, read);
    body.extend([
        LocalGet(0),
        RefEq,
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
    ]);
    item(&mut body, 1, 3);
    body.extend([
        LocalTee(3),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    item(&mut body, 3, 0);
    body.push(Call(read));
    body.extend([
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(4),
        ArrayGet(ARGS),
        LocalGet(0),
        RefEq,
        Return,
        End,
        I32Const(0),
    ]);
    let owned = b.function_with_locals(
        "async-future-task-owned",
        &[VALUE],
        &[ValType::I32],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );
    b.function(
        "async-future-cancel",
        &[VALUE],
        &[ValType::I32],
        &[
            LocalGet(0),
            Call(owned),
            If(BlockType::Result(ValType::I32)),
            LocalGet(0),
            Call(b.names["async-task-cancel"]),
            Else,
            LocalGet(0),
            Call(b.names["future-cancel"]),
            End,
        ],
    );
}

// Reset preparation captures stable roots before requesting cancellation. The
// caller must still drive cleanup, or retain this Store while cleanup awaits I/O.
pub(super) fn scheduler_reset_exports(b: &mut Builder) {
    use Instruction::*;
    let append = b.names["async-array-append"];
    let read = b.names["async-continuation-read"];
    let status = b.names["future-status"];
    let contains = b.function_with_locals(
        "async-array-ref-contains",
        &[VALUE, VALUE],
        &[ValType::I32],
        &[(1, ValType::I32)],
        &[
            I32Const(0),
            LocalSet(2),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(2),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            I32GeU,
            BrIf(1),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            LocalGet(2),
            ArrayGet(ARGS),
            LocalGet(1),
            RefEq,
            If(BlockType::Empty),
            I32Const(1),
            Return,
            End,
            LocalGet(2),
            I32Const(1),
            I32Add,
            LocalSet(2),
            Br(0),
            End,
            End,
            I32Const(0),
        ],
    );
    // old snapshot, rows, owners, token, owner, active (0..5); index 6.
    let mut body = vec![
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(0),
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(2),
    ];
    item(&mut body, 0, 0);
    body.extend([
        LocalSet(1),
        I32Const(0),
        LocalSet(6),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(6),
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 1);
    body.extend([
        LocalGet(6),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(3),
    ]);
    producer(&mut body, 3, read);
    body.extend([
        LocalTee(4),
        Call(status),
        I32Eqz,
        LocalGet(2),
        LocalGet(4),
        Call(contains),
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        LocalGet(2),
        LocalGet(4),
        Call(append),
        LocalSet(2),
        End,
        LocalGet(6),
        I32Const(1),
        I32Add,
        LocalSet(6),
        Br(0),
        End,
        End,
    ]);
    item(&mut body, 0, 3);
    body.extend([
        LocalTee(5),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    item(&mut body, 5, 0);
    body.extend([
        Call(read),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(4),
        ArrayGet(ARGS),
        LocalTee(4),
        Call(status),
        I32Eqz,
        LocalGet(2),
        LocalGet(4),
        Call(contains),
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        LocalGet(2),
        LocalGet(4),
        Call(append),
        LocalSet(2),
        End,
        End,
        LocalGet(2),
    ]);
    let owners = b.function_with_locals(
        "async-scheduler-owner-snapshot",
        &[],
        &[VALUE],
        &[(6, VALUE), (1, ValType::I32)],
        &body,
    );
    b.function(
        "async-scheduler-pending-task-count",
        &[],
        &[ValType::I32],
        &[
            Call(owners),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
        ],
    );
    // All requests read the captured array, not the mutating registry. Existing
    // requests count zero; a fuel-interrupted partial pass can safely retry.
    let mut body = vec![
        Call(owners),
        LocalSet(0),
        I32Const(0),
        LocalSet(1),
        I32Const(0),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(1),
    ];
    arr(&mut body, 0);
    body.extend([ArrayLen, I32GeU, BrIf(1), LocalGet(2)]);
    arr(&mut body, 0);
    body.extend([
        LocalGet(1),
        ArrayGet(ARGS),
        Call(b.names["async-task-cancel"]),
        I32Add,
        LocalSet(2),
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalSet(1),
        Br(0),
        End,
        End,
        Call(b.names["async-producer-service"]),
        Drop,
        LocalGet(2),
    ]);
    b.function_with_locals(
        "async-scheduler-cancel-all",
        &[],
        &[ValType::I32],
        &[(1, VALUE), (2, ValType::I32)],
        &body,
    );
}
