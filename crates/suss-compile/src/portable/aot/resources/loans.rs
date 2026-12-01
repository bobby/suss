//! Pending imports pin existing source owners; no second handle representation.
//! The private reservation modes are 0=borrow, 1=own, 2=active loan, 3=retired.
use super::*;
impl Carrier {
    pub fn acquire_borrows(&self) -> Function {
        self.loan_entries(true)
    }
    pub fn release_borrows(&self) -> Function {
        self.loan_entries(false)
    }
    fn loan_entries(&self, acquire: bool) -> Function {
        use Instruction::*;
        let mut body = Function::new([(3, VALUE)]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                LocalSet(1),
                Block(BlockType::Empty),
                Loop(BlockType::Empty),
                LocalGet(1),
                RefIsNull,
                BrIf(1),
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                ArrayGet(runtime_abi::ARGS),
                RefCastNonNull(HeapType::I31),
                I31GetU,
                I32Const(if acquire { 0 } else { 2 }),
                I32Eq,
                If(BlockType::Empty),
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                LocalSet(2),
            ],
        );
        self.state(&mut body, 2);
        body.instruction(&StructGet {
            struct_type_index: self.types.state,
            field_index: BORROWS,
        });
        if acquire {
            emit(&mut body, &[I32Const(i32::MAX), I32LtU]);
        } else {
            emit(&mut body, &[I32Const(0), I32GtU]);
        }
        // An impossible counter transition is an internal VM failure, never a
        // recoverable Source boundary exception or an instruction to replay.
        emit(&mut body, &[I32Eqz, If(BlockType::Empty), Unreachable, End]);
        self.state(&mut body, 2);
        self.state(&mut body, 2);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                I32Const(1),
                if acquire { I32Add } else { I32Sub },
                StructSet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                // This counter update and checkpoint are in one allocation-free
                // basic block: retrying a completed entry cannot change it twice.
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                I32Const(if acquire { 2 } else { 3 }),
                RefI31,
                ArraySet(runtime_abi::ARGS),
            ],
        );
        if !acquire {
            self.notify_unborrowed(&mut body, 2, 3);
        }
        emit(
            &mut body,
            &[
                End,
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(2),
                ArrayGet(runtime_abi::ARGS),
                LocalSet(1),
                Br(0),
                End,
                End,
                End,
            ],
        );
        body
    }
}
