//! Canonical acknowledgement and retirement of transfer frames.
use super::*;

pub(super) struct Hooks {
    pub teardown: u32,
    pub join: u32,
    pub set: u32,
    pub drop_task: u32,
    pub cancel_task: u32,
    pub cancel_future: u32,
    pub release: u32,
    pub stream: Option<u32>,
    pub fallback: Option<u32>,
    pub release_borrows: Option<u32>,
}

pub(super) fn append(
    types: &mut TypeSection,
    functions: &mut FunctionSection,
    code: &mut CodeSection,
    next_type: &mut u32,
    hooks: Hooks,
    data: bool,
    transfer: Option<Transfer>,
) {
    use Instruction::*;
    let Hooks {
        teardown,
        join,
        set,
        drop_task,
        cancel_task,
        cancel_future,
        release,
        release_borrows,
        stream,
        fallback,
    } = hooks;
    // Resource journal: joined(6), dropped(7), released(8), acknowledgment(9).
    // Every successful external action is immediately followed by a prevalidated
    // nonallocating progress write, before another call/loop checkpoint.
    let ty = *next_type;
    *next_type += 1;
    types.ty().function([VALUE, ValType::I32], []);
    functions.function(ty);
    let mut body = Vec::new();
    field(&mut body, 0, 6);
    body.push(If(BlockType::Empty));
    progress_call(
        &mut body,
        0,
        6,
        0,
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(RECORD)),
            StructGet {
                struct_type_index: RECORD,
                field_index: 3,
            },
            I32Const(0),
            Call(join),
        ],
    );
    body.push(End);
    field(&mut body, 0, 7);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    progress_call(
        &mut body,
        0,
        7,
        1,
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(RECORD)),
            StructGet {
                struct_type_index: RECORD,
                field_index: 3,
            },
            Call(drop_task),
        ],
    );
    body.push(End);
    field(&mut body, 0, 8);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    // Recursive data retirement has multiple fallible frees. Its outcome is
    // uncertain after interruption: retain roots and prohibit replay.
    if data {
        field_set(&mut body, 0, 5, &[I32Const(9)]);
    }
    let mut release_action = Vec::new();
    if let Some(release_borrows) = release_borrows {
        // Join/drop have completed above, so the canonical borrow scope ended.
        // Recursive retirement is already marked uncertain: a VM interruption
        // cannot replay guest cleanup. Entries also checkpoint each loan once.
        field(&mut release_action, 0, 11);
        release_action.push(Call(release_borrows));
    }
    field(&mut release_action, 0, 4);
    if data {
        field(&mut release_action, 0, 9);
    } else {
        release_action.push(I32Const(4));
    }
    release_action.push(Call(release));
    progress_call(&mut body, 0, 8, 1, &release_action);
    body.push(End);
    root(&mut body);
    body.extend([
        LocalGet(1),
        RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }),
        ArraySet(runtime_abi::ARGS),
        End,
    ]);
    emit(code, [], body);

    let ty = *next_type;
    *next_type += 1;
    types.ty().function([VALUE, ValType::I32], []);
    functions.function(ty);
    let mut body = Vec::new();
    field(&mut body, 0, 5);
    body.extend([I32Const(9), I32Eq, If(BlockType::Empty)]);
    fail(&mut body);
    body.push(End);
    field(&mut body, 0, 5);
    body.extend([I32Eqz]);
    field(&mut body, 0, 9);
    body.extend([I32Eqz, I32And, If(BlockType::Empty)]);
    // Interrupted before the initial receipt: retain ownership for explicit
    // quarantine/Store retirement; never replay the source import or guess a handle.
    fail(&mut body);
    body.push(End);
    if fallback.is_some() {
        // A pending terminal write cannot be cancelled a second time.
        field(&mut body, 0, 5);
        body.extend([I32Const(3), I32Eq, If(BlockType::Empty), Return, End]);
    }
    field_set(&mut body, 0, 5, &[I32Const(2)]);
    // Completion storage cancellation is retryable and never executes source.
    field(&mut body, 0, 2);
    body.extend([Call(cancel_future), Drop]);
    field(&mut body, 0, 9);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    field(&mut body, 0, 6);
    body.push(If(BlockType::Empty));
    progress_call(
        &mut body,
        0,
        6,
        0,
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(RECORD)),
            StructGet {
                struct_type_index: RECORD,
                field_index: 3,
            },
            I32Const(0),
            Call(join),
        ],
    );
    body.push(End);
    // Store the returned receipt immediately. -1 means Blocked, not a status.
    body.extend([LocalGet(0), RefCastNonNull(HeapType::Concrete(RECORD))]);
    field(&mut body, 0, 3);
    body.push(Call(cancel_task));
    if let Some(accept) = stream {
        body.push(LocalSet(2));
        field(&mut body, 0, 4);
        body.push(LocalGet(2));
        if transfer.unwrap().writer {
            body.push(I32Const(0));
        }
        body.push(Call(accept));
    } else if transfer.is_some() {
        receipt::cancellation(&mut body, fallback.is_some());
    }
    body.extend([
        StructSet {
            struct_type_index: RECORD,
            field_index: 9,
        },
        End,
    ]);
    if let Some(fallback) = fallback {
        writer::terminal(&mut body, fallback);
    }
    field(&mut body, 0, 9);
    body.extend([I32Const(-1), I32Eq, If(BlockType::Empty)]);
    field(&mut body, 0, 6);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    body.extend([LocalGet(0), RefCastNonNull(HeapType::Concrete(RECORD))]);
    field(&mut body, 0, 3);
    body.extend([
        Call(set),
        Call(join),
        I32Const(1),
        StructSet {
            struct_type_index: RECORD,
            field_index: 6,
        },
        End,
        Return,
        End,
    ]);
    field(&mut body, 0, 9);
    body.extend([I32Const(2), I32Eq]);
    field(&mut body, 0, 9);
    body.extend([I32Const(3), I32Eq, I32Or]);
    field(&mut body, 0, 9);
    body.extend([I32Const(4), I32Eq, I32Or, I32Eqz, If(BlockType::Empty)]);
    fail(&mut body);
    body.push(End);
    // A terminal return is the acknowledgment; do not wait for a second event.
    body.extend([LocalGet(0), LocalGet(1), Call(teardown), End]);
    if transfer.is_some() {
        emit(code, [(1, ValType::I32)], body);
    } else {
        emit(code, [], body);
    }
}
