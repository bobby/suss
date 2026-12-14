//! Raw continuation boundary checks and the optional component wake callback.
//! Scheduler policy and all mutable scheduling state live in compiled core.
use super::*;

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
    let notify = b.function("async-wake-notify", &[], &[], &[
        GlobalGet(WAKE_GLOBAL), RefIsNull, If(BlockType::Empty), Return, End,
        GlobalGet(WAKE_GLOBAL), RefAsNonNull, CallRef(ty),
    ]);
    b.function("async-source-wake", &[], &[VALUE], &[Call(notify), sentinel_value(NIL)]);
    ty
}
pub(super) fn append_wake(globals: &mut GlobalSection, ty: u32) {
    assert_eq!(globals.len(), WAKE_GLOBAL);
    globals.global(GlobalType {
        val_type: ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(ty) }),
        mutable: true, shared: false,
    }, &ConstExpr::ref_null(HeapType::Concrete(ty)));
}
fn error(body: &mut Vec<Instruction<'static>>) {
    throw_error(body, "Invalid future operation");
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

pub(super) fn intrinsics(b: &mut Builder) {
    use Instruction::*;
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
    // Compiler-owned raw GC layout. The source scheduler validates its own
    // future descriptor after this structural check.
    b.function("async-snapshot-check", &[VALUE], &[], &body);
    // Immutable array append. Neither source array is modified before publication.
    b.function_with_locals(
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
}
