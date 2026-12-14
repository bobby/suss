//! Original future storage and bounded cooperative registration/queue primitives.
//! Task cleanup, suspension lowering and host callback integration remain separate.
//! Futures are ordinary ABI objects, identified by a private rooted descriptor.
use super::*;

pub(super) const DESCRIPTOR_GLOBAL: u32 = identity_hash::COUNTER + 1;
const OBJECT: u32 = 7;
const PENDING: i32 = 0;
const READY: i32 = 1;
const FAILED: i32 = 2;
const CANCELLED: i32 = 3;
const REGISTRATION_GLOBAL: u32 = DESCRIPTOR_GLOBAL + 1;
const SCHEDULER_GLOBAL: u32 = REGISTRATION_GLOBAL + 1;
const CONTINUATION_GLOBAL: u32 = SCHEDULER_GLOBAL + 1;
const TRAP_DESCRIPTOR_GLOBAL: u32 = CONTINUATION_GLOBAL + 1;
const TRAP_VALUE_GLOBAL: u32 = TRAP_DESCRIPTOR_GLOBAL + 1;
const DEPENDENCY_CANCEL_GLOBAL: u32 = TRAP_VALUE_GLOBAL + 1;
const INVOCATION_GLOBAL: u32 = DEPENDENCY_CANCEL_GLOBAL + 1;
/// First global after all private async roots; streams append from this boundary.
const OWNED_RESULTS_GLOBAL: u32 = INVOCATION_GLOBAL + 1;
pub(super) const STREAM_GLOBAL_BASE: u32 = OWNED_RESULTS_GLOBAL + 1;

// Appended after existing optional native hooks, without moving ABI globals.
const WAKE_GLOBAL: u32 = MAP_ENTRY_DESCRIPTOR_GLOBAL + 9;

pub(super) fn declare_wake(b: &mut Builder) -> u32 {
    use Instruction::*;
    let ty = b.next_type;
    b.next_type += 1;
    b.types.ty().function([], []);
    b.function("async-wake-install", &[ValType::FUNCREF], &[], &[
        LocalGet(0), RefCastNullable(HeapType::Concrete(ty)), GlobalSet(WAKE_GLOBAL),
    ]);
    b.function("async-wake-notify", &[], &[], &[
        GlobalGet(WAKE_GLOBAL), RefIsNull, If(BlockType::Empty), Return, End,
        GlobalGet(WAKE_GLOBAL), RefAsNonNull, CallRef(ty),
    ]);
    ty
}
pub(super) fn append_wake(globals: &mut GlobalSection, ty: u32) {
    assert_eq!(globals.len(), WAKE_GLOBAL);
    globals.global(GlobalType {
        val_type: ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ty) }),
        mutable: true, shared: false,
    }, &ConstExpr::ref_null(HeapType::Concrete(ty)));
}

fn fields(body: &mut Vec<Instruction<'static>>) {
    use Instruction::*;
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
    ]);
}
fn slot(body: &mut Vec<Instruction<'static>>, index: i32) {
    use Instruction::*;
    fields(body);
    body.extend([
        I32Const(0),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(index),
        ArrayGet(ARGS),
    ]);
}
fn error(body: &mut Vec<Instruction<'static>>) {
    use Instruction::*;
    let text: Vec<_> = "Invalid future operation".encode_utf16().collect();
    body.push(GlobalGet(nominal::ERROR_GLOBAL));
    body.extend(text.iter().map(|unit| I32Const(*unit as i32)));
    body.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: text.len() as u32,
        },
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Throw(0),
    ]);
}
fn guard(body: &mut Vec<Instruction<'static>>, predicate: u32) {
    use Instruction::*;
    body.extend([LocalGet(0), Call(predicate), I32Eqz, If(BlockType::Empty)]);
    error(body);
    body.push(End);
}

pub(super) fn intrinsics(b: &mut Builder) {
    use Instruction::*;
    // Predicate validates identity before looking at the mutable storage shape.
    // It never treats a structural match or matching descriptor number as identity.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(OBJECT)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 0,
        },
        GlobalGet(DESCRIPTOR_GLOBAL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ];
    fields(&mut body);
    body.extend([
        ArrayLen,
        I32Const(1),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    fields(&mut body);
    body.extend([
        I32Const(0),
        ArrayGet(ARGS),
        LocalTee(1),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Const(2),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    slot(&mut body, 0);
    body.extend([
        LocalTee(1),
        RefTestNonNull(HeapType::I31),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(1),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalTee(2),
        I32Const(CANCELLED),
        I32GtU,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(2),
        I32Const(PENDING),
        I32Eq,
        LocalGet(2),
        I32Const(CANCELLED),
        I32Eq,
        I32Or,
        If(BlockType::Empty),
    ]);
    slot(&mut body, 1);
    body.extend([sentinel_value(NIL), RefEq, Return, End, I32Const(1)]);
    let predicate = b.function_with_locals(
        "future-is",
        &[VALUE],
        &[ValType::I32],
        &[(1, VALUE), (1, ValType::I32)],
        &body,
    );

    b.function(
        "future-pending-new",
        &[],
        &[VALUE],
        &[
            GlobalGet(DESCRIPTOR_GLOBAL),
            I32Const(PENDING),
            RefI31,
            sentinel_value(NIL),
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 2,
            },
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 1,
            },
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(OBJECT),
        ],
    );
    let mut body = vec![];
    guard(&mut body, predicate);
    slot(&mut body, 0);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU]);
    let status = b.function("future-status", &[VALUE], &[ValType::I32], &body);
    continuation_storage(b, predicate);
    let (refresh, enqueue) = scheduler_queue(b, predicate, status);

    super::owned_results::claim(b, OWNED_RESULTS_GLOBAL);

    // A result exists only in Ready/Failed; nil is a valid payload in either.
    let mut body = vec![
        LocalGet(0),
        Call(status),
        LocalTee(1),
        I32Const(READY),
        I32Eq,
        LocalGet(1),
        I32Const(FAILED),
        I32Eq,
        I32Or,
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.push(End);
    body.extend([LocalGet(0), Call(b.names["async-owned-result-claim"])]);
    slot(&mut body, 1);
    b.function_with_locals(
        "future-result",
        &[VALUE],
        &[VALUE],
        &[(1, ValType::I32)],
        &body,
    );

    // Cooperative first-terminal-wins: false means an already terminal future.
    // Construct the complete [state,payload] outcome before a single outer-slot
    // publication. Fuel/GC traps before or after that write leave valid Pending
    // or terminal storage; there is no partially published payload/state pair.
    for (name, terminal, payload) in [
        ("future-resolve", READY, true),
        ("future-reject", FAILED, true),
        ("future-cancel", CANCELLED, false),
    ] {
        let mut body = vec![
            LocalGet(0),
            Call(status),
            I32Const(PENDING),
            I32Ne,
            If(BlockType::Empty),
            I32Const(0),
            Return,
            End,
        ];
        fields(&mut body);
        body.extend([I32Const(0), I32Const(terminal), RefI31]);
        if payload {
            body.push(LocalGet(1));
        } else {
            body.extend([sentinel_value(NIL)]);
        }
        body.extend([
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 2,
            },
            ArraySet(ARGS),
            Call(refresh),
            Drop,
            Call(b.names["async-wake-notify"]),
            I32Const(1),
        ]);
        let params = if payload {
            vec![VALUE, VALUE]
        } else {
            vec![VALUE]
        };
        b.function(name, &params, &[ValType::I32], &body);
    }
    task_exports(b);
    source_api_cancellation(b);
    // Streams depend only on the future/task primitives above. Interleave them
    // before scheduler emission so service calls use actual defined indices.
    super::owned_results::intrinsics(b, OWNED_RESULTS_GLOBAL, INVOCATION_GLOBAL);
    super::streams::intrinsics(b, STREAM_GLOBAL_BASE);
    b.function("async-producer-service", &[], &[ValType::I32], &[
        Call(b.names["async-owned-result-service"]),
        Call(b.names["stream-raw-service"]), I32Or,
    ]);
    scheduler_runner(b, refresh, enqueue);
    scheduler_reset_exports(b);
    invocation_exports(b);
}

pub(super) fn append_descriptor(globals: &mut GlobalSection) {
    use Instruction::*;
    // Check the derived append index against the actual section: later private
    // roots cannot silently redirect future operations at an unrelated global.
    assert_eq!(globals.len(), DESCRIPTOR_GLOBAL);
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(1),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    assert_eq!(globals.len(), REGISTRATION_GLOBAL);
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(5),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    assert_eq!(globals.len(), SCHEDULER_GLOBAL);
    // Immutable snapshot: registrations, FIFO ready tokens, next generation,
    // active invocation. One GlobalSet commits each queue/registration update.
    // Next generation is a private i31 counter; no active record is nil.
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(1),
            RefI31,
            sentinel_value(NIL),
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 4,
            },
        ]),
    );
    assert_eq!(globals.len(), CONTINUATION_GLOBAL);
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(1),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    assert_eq!(globals.len(), TRAP_DESCRIPTOR_GLOBAL);
    globals.global(
        GlobalType {
            val_type: reference(DESCRIPTOR),
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            I64Const(0),
            I32Const(0),
            ArrayNewDefault(ARGS),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            sentinel_value(NIL), StructNew(DESCRIPTOR),
        ]),
    );
    assert_eq!(globals.len(), TRAP_VALUE_GLOBAL);
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            GlobalGet(TRAP_DESCRIPTOR_GLOBAL),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(OBJECT),
        ]),
    );
    assert_eq!(globals.len(), DEPENDENCY_CANCEL_GLOBAL);
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            GlobalGet(TRAP_DESCRIPTOR_GLOBAL),
            I32Const(0),
            ArrayNewDefault(ARGS),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(OBJECT),
        ]),
    );
    assert_eq!(globals.len(), INVOCATION_GLOBAL);
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    assert_eq!(globals.len(), OWNED_RESULTS_GLOBAL);
    globals.global(
        GlobalType { val_type: VALUE, mutable: true, shared: false },
        &ConstExpr::extended([I32Const(0), ArrayNewDefault(ARGS)]),
    );
}

fn continuation_storage(b: &mut Builder, future_predicate: u32) {
    use Instruction::*;
    let copy = b.function_with_locals(
        "async-snapshot-copy",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            ArrayNewDefault(ARGS),
            LocalSet(1),
            LocalGet(1),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            ArrayCopy {
                array_type_index_dst: ARGS,
                array_type_index_src: ARGS,
            },
            LocalGet(1),
        ],
    );
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.push(End);
    arr(&mut body, 0);
    body.extend([ArrayLen, I32Const(8), I32Ne, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    for index in [0, 5, 6] {
        item(&mut body, 0, index);
        body.extend([RefTestNonNull(HeapType::I31), I32Eqz, If(BlockType::Empty)]);
        error(&mut body);
        body.push(End);
    }
    for index in [1, 2] {
        item(&mut body, 0, index);
        body.extend([
            RefTestNonNull(HeapType::Concrete(ARGS)),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.push(End);
    }
    item(&mut body, 0, 3);
    body.push(Call(b.names["dynamic-frame-check"]));
    item(&mut body, 0, 4);
    body.extend([Call(future_predicate), I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    item(&mut body, 0, 6);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(3),
        I32GtU,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    let check = b.function("async-continuation-state-check", &[VALUE], &[], &body);
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(OBJECT)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 0,
        },
        GlobalGet(CONTINUATION_GLOBAL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
        ArrayLen,
        I32Const(1),
        I32Ne,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    registration_item(&mut body, 0, 0);
    body.extend([LocalTee(1), Call(check), LocalGet(1)]);
    let read = b.function_with_locals(
        "async-continuation-read",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    b.function(
        "async-continuation-new",
        &[VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            Call(check),
            GlobalGet(CONTINUATION_GLOBAL),
            LocalGet(0),
            Call(copy),
            ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 1,
            },
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(OBJECT),
        ],
    );
    // Expose a shallow copy, not the owner-held snapshot array. Live slots and
    // unwind graphs retain identity; the compiler owns their update discipline.
    b.function(
        "async-continuation-snapshot",
        &[VALUE],
        &[VALUE],
        &[LocalGet(0), Call(read), Call(copy)],
    );
    let mut body = vec![
        LocalGet(0),
        Call(read),
        LocalSet(2),
        LocalGet(1),
        Call(check),
    ];
    item(&mut body, 2, 4);
    item(&mut body, 1, 4);
    body.extend([RefEq, I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    item(&mut body, 1, 5);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU]);
    item(&mut body, 2, 5);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32LtU,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(1),
        Call(copy),
        LocalSet(2),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
        I32Const(0),
        LocalGet(2),
        ArraySet(ARGS),
        LocalGet(0),
    ]);
    b.function_with_locals(
        "async-continuation-commit",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    // Compiler unwind nodes are [parent,phase,...] (9 slots). A cancellation
    // request never aborts an already running/suspended finally region.
    let mut body = vec![
        LocalGet(0),
        Call(b.names["async-continuation-read"]),
        LocalSet(1),
    ];
    item(&mut body, 1, 2);
    body.extend([LocalSet(1), Block(BlockType::Empty), Loop(BlockType::Empty)]);
    arr(&mut body, 1);
    body.extend([
        ArrayLen,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32Const(9), I32Ne, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    item(&mut body, 1, 1);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Eq,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    item(&mut body, 1, 0);
    body.extend([LocalSet(1), Br(0), End, End, I32Const(0)]);
    b.function_with_locals(
        "async-continuation-cleanup-active",
        &[VALUE],
        &[ValType::I32],
        &[(1, VALUE)],
        &body,
    );
}

fn producer(body: &mut Vec<Instruction<'static>>, token: u32, read: u32) {
    registration_item(body, token, 0);
    body.extend([
        Instruction::Call(read),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
        Instruction::I32Const(4),
        Instruction::ArrayGet(ARGS),
    ]);
}

fn arr(body: &mut Vec<Instruction<'static>>, local: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn item(body: &mut Vec<Instruction<'static>>, local: u32, index: i32) {
    arr(body, local);
    body.extend([Instruction::I32Const(index), Instruction::ArrayGet(ARGS)]);
}
fn registration_item(body: &mut Vec<Instruction<'static>>, local: u32, index: i32) {
    use Instruction::*;
    body.extend([
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
        I32Const(index),
        ArrayGet(ARGS),
    ]);
}
fn snapshot(body: &mut Vec<Instruction<'static>>, old: u32, rows: u32, queue: u32) {
    use Instruction::*;
    body.extend([LocalGet(rows), LocalGet(queue)]);
    item(body, old, 2);
    item(body, old, 3);
    body.extend([
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 4,
        },
        GlobalSet(SCHEDULER_GLOBAL),
    ]);
}

fn scheduler_queue(b: &mut Builder, predicate: u32, status: u32) -> (u32, u32) {
    use Instruction::*;
    // Immutable array append. Neither source array is modified before publication.
    let append = b.function_with_locals(
        "async-array-append",
        &[VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE), (1, ValType::I32)],
        &[
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            ArrayLen,
            LocalTee(3),
            I32Const(1),
            I32Add,
            ArrayNewDefault(ARGS),
            LocalSet(2),
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            LocalGet(0),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            LocalGet(3),
            ArrayCopy {
                array_type_index_dst: ARGS,
                array_type_index_src: ARGS,
            },
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(ARGS)),
            LocalGet(3),
            LocalGet(1),
            ArraySet(ARGS),
            LocalGet(2),
        ],
    );
    invocation_storage(b);
    cancellation_exports(b);

    // Row lookup: rows contain immutable [token,phase] records.
    let find = b.function_with_locals(
        "async-registration-find",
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
            RefCastNonNull(HeapType::Concrete(ARGS)),
            I32Const(0),
            ArrayGet(ARGS),
            LocalGet(1),
            RefEq,
            If(BlockType::Empty),
            LocalGet(2),
            Return,
            End,
            LocalGet(2),
            I32Const(1),
            I32Add,
            LocalSet(2),
            Br(0),
            End,
            End,
            I32Const(-1),
        ],
    );
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(OBJECT)),
        I32Eqz,
        If(BlockType::Empty),
    ];
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 0,
        },
        GlobalGet(REGISTRATION_GLOBAL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
        ArrayLen,
        I32Const(6),
        I32Ne,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    registration_item(&mut body, 0, 4);
    body.extend([RefTestNonNull(HeapType::I31), I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    registration_item(&mut body, 0, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(3),
        I32GtU,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    registration_item(&mut body, 0, 3);
    body.extend([RefTestNonNull(HeapType::I31), I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    registration_item(&mut body, 0, 3);
    body.extend([RefCastNonNull(HeapType::I31), I31GetU]);
    let generation = b.function(
        "async-registration-generation",
        &[VALUE],
        &[ValType::I32],
        &body,
    );

    // Enqueue is one snapshot publication: phase Pending=0 -> Queued=1 and
    // FIFO append occur together, so interrupted/duplicate events cannot lose
    // a claimed registration or append it twice.
    // params token,generation; locals old,rows,queue,row,newrows,index.
    // A deferred request wakes only after the active turn and existing cleanup.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(1)];
    registration_item(&mut body, 0, 0);
    body.push(LocalSet(2));
    producer(&mut body, 0, b.names["async-continuation-read"]);
    body.extend([
        LocalTee(3),
        Call(status),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    item(&mut body, 1, 3);
    body.extend([
        LocalTee(4),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    item(&mut body, 4, 0);
    body.extend([
        LocalGet(2),
        RefEq,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        End,
        LocalGet(2),
        Call(b.names["async-continuation-cleanup-active"]),
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    item(&mut body, 1, 0);
    body.extend([
        LocalTee(4),
        LocalGet(0),
        Call(find),
        LocalTee(6),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    arr(&mut body, 4);
    body.extend([
        LocalGet(6),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(1),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
        LocalGet(4),
        LocalGet(3),
        I32Const(1),
        LocalGet(0),
        Call(b.names["async-owner-filter"]),
        LocalSet(4),
    ]);
    item(&mut body, 1, 1);
    body.extend([
        LocalGet(3),
        I32Const(0),
        LocalGet(0),
        Call(b.names["async-owner-filter"]),
        LocalSet(5),
        LocalGet(4),
        LocalGet(0),
        Call(find),
        LocalSet(6),
    ]);
    arr(&mut body, 4);
    body.extend([
        LocalGet(6),
        LocalGet(0),
        I32Const(1),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        ArraySet(ARGS),
        LocalGet(5),
        LocalGet(0),
        Call(append),
        LocalSet(5),
    ]);
    snapshot(&mut body, 1, 4, 5);
    body.push(Call(b.names["async-wake-notify"]));
    body.push(I32Const(1));
    let cancellation_enqueue = b.function_with_locals(
        "async-cancellation-enqueue",
        &[VALUE],
        &[ValType::I32],
        &[(5, VALUE), (1, ValType::I32)],
        &body,
    );

    let mut body = vec![
        LocalGet(0),
        Call(generation),
        LocalGet(1),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ];
    registration_item(&mut body, 0, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(0),
        Call(cancellation_enqueue),
        Return,
        End,
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(2),
    ]);
    registration_item(&mut body, 0, 0);
    body.extend([
        Call(b.names["async-continuation-read"]),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(5),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalGet(1),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    producer(&mut body, 0, b.names["async-continuation-read"]);
    body.extend([
        Call(status),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    item(&mut body, 2, 0);
    body.push(LocalSet(3));
    item(&mut body, 2, 1);
    body.push(LocalSet(4));
    body.extend([
        LocalGet(3),
        LocalGet(0),
        Call(find),
        LocalTee(7),
        I32Const(0),
        I32LtS,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    arr(&mut body, 3);
    body.extend([LocalGet(7), ArrayGet(ARGS), LocalSet(5)]);
    item(&mut body, 5, 1);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    registration_item(&mut body, 0, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(3),
        I32Ne,
        If(BlockType::Empty),
    ]);
    registration_item(&mut body, 0, 1);
    body.extend([
        Call(status),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ]);
    body.push(End);
    arr(&mut body, 3);
    body.extend([ArrayLen, ArrayNewDefault(ARGS), LocalSet(6)]);
    arr(&mut body, 6);
    body.push(I32Const(0));
    arr(&mut body, 3);
    body.push(I32Const(0));
    arr(&mut body, 3);
    body.extend([
        ArrayLen,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
    ]);
    arr(&mut body, 6);
    body.extend([
        LocalGet(7),
        LocalGet(0),
        I32Const(1),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        ArraySet(ARGS),
    ]);
    body.extend([LocalGet(4), LocalGet(0), Call(append), LocalSet(4)]);
    snapshot(&mut body, 2, 6, 4);
    body.push(Call(b.names["async-wake-notify"]));
    body.push(I32Const(1));
    let enqueue = b.function_with_locals(
        "async-registration-enqueue",
        &[VALUE, ValType::I32],
        &[ValType::I32],
        &[(5, VALUE), (1, ValType::I32)],
        &body,
    );

    // Terminal producers retire all their registrations, not just the latest
    // token. Active invocation roots live in the snapshot's separate fourth slot.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 0);
    body.push(LocalSet(1));
    item(&mut body, 0, 1);
    body.push(LocalSet(2));
    body.extend([
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(3),
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(4),
        I32Const(0),
        LocalSet(8),
        I32Const(0),
        LocalSet(7),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(7),
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 1);
    body.extend([LocalGet(7), ArrayGet(ARGS), LocalSet(6)]);
    item(&mut body, 6, 0);
    body.push(LocalSet(5));
    producer(&mut body, 5, b.names["async-continuation-read"]);
    body.extend([
        Call(status),
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(6),
        Call(append),
        LocalSet(3),
        Else,
        LocalGet(8),
        I32Const(1),
        I32Add,
        LocalSet(8),
        End,
        LocalGet(7),
        I32Const(1),
        I32Add,
        LocalSet(7),
        Br(0),
        End,
        End,
        I32Const(0),
        LocalSet(7),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(7),
    ]);
    arr(&mut body, 2);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 2);
    body.extend([
        LocalGet(7),
        ArrayGet(ARGS),
        LocalSet(5),
        LocalGet(3),
        LocalGet(5),
        Call(find),
        I32Const(0),
        I32GeS,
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
    ]);
    snapshot(&mut body, 0, 3, 4);
    body.push(LocalGet(8));
    let prune = b.function_with_locals(
        "async-scheduler-prune",
        &[],
        &[ValType::I32],
        &[(7, VALUE), (2, ValType::I32)],
        &body,
    );

    // Refresh also recovers completion publication interrupted before wake-up.
    // Scan a fixed immutable row snapshot; enqueue reads the latest snapshot.
    let mut body = vec![Call(prune), Drop, GlobalGet(SCHEDULER_GLOBAL), LocalSet(0)];
    item(&mut body, 0, 0);
    body.push(LocalSet(0));
    body.extend([
        I32Const(0),
        LocalSet(2),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
    ]);
    body.push(LocalGet(2));
    arr(&mut body, 0);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 0);
    body.extend([
        LocalGet(2),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(1),
        LocalGet(3),
        LocalGet(1),
        LocalGet(1),
        Call(generation),
        Call(enqueue),
        I32Add,
        LocalSet(3),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
        LocalGet(3),
    ]);
    let refresh = b.function_with_locals(
        "async-scheduler-refresh",
        &[],
        &[ValType::I32],
        &[(2, VALUE), (2, ValType::I32)],
        &body,
    );

    let read = b.names["async-continuation-read"];
    let mut body = vec![LocalGet(0), Call(read), LocalSet(6)];
    body.extend([
        LocalGet(3),
        I32Const(3),
        I32GtU,
        LocalGet(3),
        I32Const(2),
        I32Eq,
        I32Or,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    item(&mut body, 6, 4);
    body.extend([Call(status), I32Eqz, I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    body.extend([LocalGet(1), Call(predicate), I32Eqz, If(BlockType::Empty)]);
    error(&mut body);
    body.push(End);
    body.extend([
        LocalGet(2),
        RefTestNonNull(HeapType::Concrete(CLOSURE)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.push(End);
    item(&mut body, 6, 5);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalSet(7),
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(4),
    ]);
    item(&mut body, 4, 0);
    body.push(LocalSet(6));
    // A continuation generation has at most one registered resume, including
    // consumed rows. Lowering increments generation before another suspension.
    body.extend([
        I32Const(0),
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(8),
    ]);
    arr(&mut body, 6);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 6);
    body.extend([
        LocalGet(8),
        ArrayGet(ARGS),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(9),
    ]);
    registration_item(&mut body, 9, 0);
    body.extend([LocalGet(0), RefEq]);
    registration_item(&mut body, 9, 3);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        LocalGet(7),
        I32Eq,
        I32And,
    ]);
    registration_item(&mut body, 9, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Ne,
        I32And,
        If(BlockType::Empty),
    ]);
    error(&mut body);
    body.extend([
        End,
        LocalGet(8),
        I32Const(1),
        I32Add,
        LocalSet(8),
        Br(0),
        End,
        End,
    ]);
    body.extend([
        LocalGet(6),
        LocalGet(0),
        LocalGet(7),
        Call(b.names["async-registration-compact"]),
        LocalSet(6),
    ]);
    body.extend([
        GlobalGet(REGISTRATION_GLOBAL),
        LocalGet(0),
        LocalGet(1),
        LocalGet(2),
        LocalGet(7),
        RefI31,
        LocalGet(3),
        RefI31,
        LocalGet(0),
        Call(b.names["async-continuation-invocation"]),
        Call(b.names["long-box-u32"]),
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 6,
        },
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(OBJECT),
        LocalSet(5),
    ]);
    body.extend([
        LocalGet(6),
        LocalGet(5),
        I32Const(0),
        RefI31,
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 2,
        },
        Call(append),
        LocalSet(6),
    ]);
    item(&mut body, 4, 1);
    body.push(LocalSet(9));
    snapshot(&mut body, 4, 6, 9);
    body.extend([LocalGet(5), LocalGet(7), Call(enqueue), Drop, LocalGet(5)]);
    let create = b.function_with_locals(
        "async-registration-create",
        &[VALUE, VALUE, VALUE, ValType::I32],
        &[VALUE],
        &[(3, VALUE), (2, ValType::I32), (1, VALUE)],
        &body,
    );
    b.function(
        "async-registration-new",
        &[VALUE, VALUE, VALUE],
        &[VALUE],
        &[
            LocalGet(0),
            LocalGet(1),
            LocalGet(2),
            I32Const(0),
            Call(create),
        ],
    );
    (refresh, enqueue)
}

mod cancellation;
use cancellation::*;
mod runner;
use runner::*;
mod invocation;
use invocation::*;
