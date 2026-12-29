//! An optional host callback that sees each value as it is thrown. A session
//! uses it to note where an exception came from; compiled programs leave it
//! empty. The runtime itself remains import-free.
use super::*;
use Instruction::*;

const OBSERVER_GLOBAL: u32 = MAP_ENTRY_DESCRIPTOR_GLOBAL + 11;

/// `throw-value`, and the type of its observer.
pub(super) fn functions(b: &mut Builder) -> (u32, u32) {
    let ty = b.next_type;
    b.next_type += 1;
    b.types.ty().function([VALUE], []);
    let throw = b.function("throw-value", &[VALUE], &[], &[
        GlobalGet(OBSERVER_GLOBAL), RefIsNull, I32Eqz, If(BlockType::Empty),
        LocalGet(0), GlobalGet(OBSERVER_GLOBAL), RefAsNonNull, CallRef(ty), End,
        LocalGet(0), Throw(0),
    ]);
    (throw, ty)
}

pub(super) fn append(b: &mut Builder, globals: &mut GlobalSection, ty: u32) {
    assert_eq!(globals.len(), OBSERVER_GLOBAL);
    let reference = RefType { nullable: true, heap_type: HeapType::Concrete(ty) };
    globals.global(GlobalType { val_type: ValType::Ref(reference), mutable: true, shared: false },
        &ConstExpr::ref_null(reference.heap_type));
    b.function("throw-observer-install", &[ValType::Ref(reference)], &[], &[LocalGet(0), GlobalSet(OBSERVER_GLOBAL)]);
}
