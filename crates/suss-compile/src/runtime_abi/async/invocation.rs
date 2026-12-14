use super::*;

// Invocation ownership is transport metadata, outside the compiler continuation
// and ABI2 recursive group. Exact f64-boxed u32 keys avoid i31 truncation.
pub(super) fn invocation_storage(b: &mut Builder) {
    use Instruction::*;
    let mut body = Vec::new();
    registration_item(&mut body, 0, 5);
    body.extend([
        Call(b.names["number-unbox"]),
        I32TruncF64U,
    ]);
    let scope = b.function(
        "async-registration-invocation",
        &[VALUE],
        &[ValType::I32],
        &body,
    );
    b.function(
        "async-enter-invocation",
        &[ValType::I32],
        &[ValType::I32],
        &[
            GlobalGet(INVOCATION_GLOBAL),
            LocalGet(0),
            GlobalSet(INVOCATION_GLOBAL),
        ],
    );
    // Existing task ownership wins over the current caller's selection on every
    // await/yield registration. New descendants inherit the running selection.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL), LocalSet(1)];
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
    registration_item(&mut body, 3, 0);
    body.extend([
        LocalGet(0),
        RefEq,
        If(BlockType::Empty),
        LocalGet(3),
        Call(scope),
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
    body.extend([LocalGet(0), RefEq, If(BlockType::Empty)]);
    item(&mut body, 3, 2);
    body.extend([Call(scope), Return, End, End, GlobalGet(INVOCATION_GLOBAL)]);
    b.function_with_locals(
        "async-continuation-invocation",
        &[VALUE],
        &[ValType::I32],
        &[(3, VALUE), (1, ValType::I32)],
        &body,
    );
    // Preserve the relative FIFO order of every unselected scope. Preparation
    // may trap; only the caller's final immutable scheduler publication commits.
    let mut body = vec![
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(2),
        I32Const(0),
        LocalSet(4),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(4),
    ];
    arr(&mut body, 0);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 0);
    body.extend([
        LocalGet(4),
        ArrayGet(ARGS),
        LocalTee(3),
        LocalGet(1),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(2),
        LocalGet(3),
        Call(b.names["async-array-append"]),
        LocalSet(2),
        End,
        LocalGet(4),
        I32Const(1),
        I32Add,
        LocalSet(4),
        Br(0),
        End,
        End,
        LocalGet(2),
    ]);
    b.function_with_locals(
        "async-queue-without-token",
        &[VALUE, VALUE],
        &[VALUE],
        &[(2, VALUE), (1, ValType::I32)],
        &body,
    );
}

pub(super) fn invocation_exports(b: &mut Builder) {
    use Instruction::*;
    let scope = b.names["async-registration-invocation"];
    let read = b.names["async-continuation-read"];
    let status = b.names["future-status"];
    let append = b.names["async-array-append"];
    let contains = b.names["async-array-ref-contains"];
    // Snapshot matching owners once, including an active callback. Cancellation
    // iterates this rooted immutable list, never the mutating live registry.
    // key0; snapshot1, rows2, owners3, token4, owner5, active6, index7.
    let mut body = vec![
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(1),
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(3),
    ];
    item(&mut body, 1, 0);
    body.extend([
        LocalSet(2),
        I32Const(0),
        LocalSet(7),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(7),
    ]);
    arr(&mut body, 2);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 2);
    body.extend([LocalGet(7), ArrayGet(ARGS), LocalSet(4)]);
    item(&mut body, 4, 0);
    body.push(LocalSet(4));
    body.extend([
        LocalGet(4),
        Call(scope),
        LocalGet(0),
        I32Eq,
        If(BlockType::Empty),
    ]);
    producer(&mut body, 4, read);
    body.extend([
        LocalTee(5),
        Call(status),
        I32Eqz,
        LocalGet(3),
        LocalGet(5),
        Call(contains),
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(5),
        Call(append),
        LocalSet(3),
        End,
        End,
        LocalGet(7),
        I32Const(1),
        I32Add,
        LocalSet(7),
        Br(0),
        End,
        End,
    ]);
    item(&mut body, 1, 3);
    body.extend([
        LocalTee(6),
        sentinel_value(NIL),
        RefEq,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    item(&mut body, 6, 2);
    body.extend([
        LocalTee(4),
        Call(scope),
        LocalGet(0),
        I32Eq,
        If(BlockType::Empty),
    ]);
    producer(&mut body, 4, read);
    body.extend([
        LocalTee(5),
        Call(status),
        I32Eqz,
        LocalGet(3),
        LocalGet(5),
        Call(contains),
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(5),
        Call(append),
        LocalSet(3),
        End,
        End,
        End,
        LocalGet(3),
    ]);
    let owners = b.function_with_locals(
        "async-invocation-owner-snapshot",
        &[ValType::I32],
        &[VALUE],
        &[(6, VALUE), (1, ValType::I32)],
        &body,
    );
    let mut body = vec![
        LocalGet(0),
        Call(owners),
        LocalSet(1),
        I32Const(0),
        LocalSet(2),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
    ];
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1), LocalGet(3)]);
    arr(&mut body, 1);
    body.extend([
        LocalGet(2),
        ArrayGet(ARGS),
        Call(b.names["async-task-cancel"]),
        I32Add,
        LocalSet(3),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
        Call(b.names["async-producer-service"]),
        Drop,
        LocalGet(0),
        Call(b.names["async-owned-result-cancel-invocation"]),
        Drop,
        LocalGet(3),
    ]);
    b.function_with_locals(
        "async-cancel-invocation",
        &[ValType::I32],
        &[ValType::I32],
        &[(1, VALUE), (2, ValType::I32)],
        &body,
    );
    // A cancellation wave remains live until every latched owner is terminal.
    // Flag-2 rows survive queued, deferred and consumed phases through cleanup,
    // including active callbacks. Ordinary cleanup-created children have no latch
    // and must not be cancelled by a new wave while their parent is retiring.
    // key0; rows1, unique owners2, token3, owner4; index5.
    let mut body = vec![GlobalGet(SCHEDULER_GLOBAL)];
    body.extend([
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        LocalSet(1),
        I32Const(0),
        ArrayNewDefault(ARGS),
        LocalSet(2),
        I32Const(0),
        LocalSet(5),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(5),
    ]);
    arr(&mut body, 1);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 1);
    body.extend([LocalGet(5), ArrayGet(ARGS), LocalSet(3)]);
    item(&mut body, 3, 0);
    body.push(LocalSet(3));
    registration_item(&mut body, 3, 4);
    body.extend([
        RefCastNonNull(HeapType::I31),
        I31GetU,
        I32Const(2),
        I32Eq,
        LocalGet(3),
        Call(scope),
        LocalGet(0),
        I32Eq,
        I32And,
        If(BlockType::Empty),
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
        End,
        LocalGet(5),
        I32Const(1),
        I32Add,
        LocalSet(5),
        Br(0),
        End,
        End,
    ]);
    arr(&mut body, 2);
    body.push(ArrayLen);
    b.function_with_locals(
        "async-invocation-retiring-count",
        &[ValType::I32],
        &[ValType::I32],
        &[(4, VALUE), (1, ValType::I32)],
        &body,
    );
    // Three core results, no public array decoding or ownership marker exposed.
    // key0; snapshot1, queue2, token3, active4; pending5, queued6, active7,index8.
    let mut body = vec![
        LocalGet(0),
        Call(owners),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(5),
        GlobalGet(SCHEDULER_GLOBAL),
        LocalSet(1),
    ];
    item(&mut body, 1, 1);
    body.extend([
        LocalSet(2),
        I32Const(0),
        LocalSet(8),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(8),
    ]);
    arr(&mut body, 2);
    body.extend([ArrayLen, I32GeU, BrIf(1)]);
    arr(&mut body, 2);
    body.extend([
        LocalGet(8),
        ArrayGet(ARGS),
        LocalSet(3),
        LocalGet(3),
        Call(scope),
        LocalGet(0),
        I32Eq,
    ]);
    producer(&mut body, 3, read);
    body.extend([
        Call(status),
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        LocalGet(6),
        I32Const(1),
        I32Add,
        LocalSet(6),
        End,
        LocalGet(8),
        I32Const(1),
        I32Add,
        LocalSet(8),
        Br(0),
        End,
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
    item(&mut body, 4, 2);
    body.extend([
        Call(scope),
        LocalGet(0),
        I32Eq,
        LocalSet(7),
        End,
        LocalGet(5),
        LocalGet(6),
        LocalGet(7),
    ]);
    b.function_with_locals(
        "async-invocation-counts",
        &[ValType::I32],
        &[ValType::I32, ValType::I32, ValType::I32],
        &[(4, VALUE), (4, ValType::I32)],
        &body,
    );
}
