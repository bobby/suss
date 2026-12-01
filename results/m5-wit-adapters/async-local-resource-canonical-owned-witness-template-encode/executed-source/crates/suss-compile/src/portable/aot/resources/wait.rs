//! A Source future for explicit cancellation cleanup; close stays synchronous.
use super::*;
impl Carrier {
    pub fn await_borrows(&self) -> Function {
        use Instruction::*;
        let futures = self
            .helpers
            .futures
            .expect("AOT carrier has future helpers");
        let mut body = Function::new([(2, VALUE)]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                I32Const(-1),
                I32Const(2),
                Call(self.check_function),
                LocalSet(1),
            ],
        );
        self.state(&mut body, 1);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                I32Eqz,
                If(BlockType::Result(VALUE)),
            ],
        );
        // No live loan: return a fresh already-ready nil future without rooting
        // it in the carrier. Promise settlement only queues Source callbacks.
        emit(
            &mut body,
            &[
                Call(futures.pending),
                LocalTee(2),
                runtime_abi::sentinel_value(runtime_abi::NIL),
                Call(futures.resolve),
                Drop,
                LocalGet(2),
                Else,
            ],
        );
        self.state(&mut body, 1);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: WAITERS,
                },
                LocalTee(2),
                RefIsNull,
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(2),
                Call(futures.status),
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(2),
                Return,
                End,
                End,
            ],
        );
        // Pending waiters share this epoch. An abandoned/settled promise cannot
        // prevent a later caller from waiting on still-live canonical loans.
        emit(&mut body, &[Call(futures.pending), LocalSet(2)]);
        self.state(&mut body, 1);
        emit(
            &mut body,
            &[
                LocalGet(2),
                StructSet {
                    struct_type_index: self.types.state,
                    field_index: WAITERS,
                },
                LocalGet(2),
                End,
                End,
            ],
        );
        body
    }
    pub fn invoke_await_borrows(&self, target: u32) -> Function {
        use Instruction::*;
        let mut body = Function::new([]);
        emit(
            &mut body,
            &[
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                Call(target),
                End,
            ],
        );
        body
    }
    pub(super) fn notify_unborrowed(&self, body: &mut Function, state: u32, future: u32) {
        use Instruction::*;
        let futures = self
            .helpers
            .futures
            .expect("AOT loan retirement has future helpers");
        self.state(body, state);
        emit(
            body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                I32Eqz,
                If(BlockType::Empty),
            ],
        );
        self.state(body, state);
        emit(
            body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: WAITERS,
                },
                LocalTee(future),
                RefIsNull,
                I32Eqz,
                If(BlockType::Empty),
            ],
        );
        // Forget the epoch before fallible allocation/notification. Unexpected
        // VM errors consume the Store; neither the marker nor wake is replayed.
        self.state(body, state);
        emit(
            body,
            &[
                runtime_abi::sentinel_value(runtime_abi::NIL),
                StructSet {
                    struct_type_index: self.types.state,
                    field_index: WAITERS,
                },
                LocalGet(future),
                runtime_abi::sentinel_value(runtime_abi::NIL),
                Call(futures.resolve),
                Drop,
                End,
                End,
            ],
        );
    }
}
