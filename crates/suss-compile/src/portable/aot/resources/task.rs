//! Narrow access to the existing opaque state for the compiled task-scope
//! cleanup loop. No reference to the private carrier state crosses into Source.
use super::*;
use Instruction::*;

pub(super) const INSPECT_OWNER: i32 = 4;

impl Carrier {
    pub(in crate::portable::aot) fn invoke_open_task_scope(&self) -> Function {
        let mut body = Function::new([]);
        let hooks = self.helpers.futures.unwrap();
        emit(&mut body, &[Call(hooks.open_scope), End]);
        body
    }

    pub(in crate::portable::aot) fn invoke_owner_status(&self) -> Function {
        let mut body = Function::new([(1, reference(self.types.state))]);
        emit(
            &mut body,
            &[
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                I32Const(-1),
                I32Const(INSPECT_OWNER),
                Call(self.check_function),
                LocalTee(2),
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: STATUS,
                },
                If(BlockType::Result(ValType::I32)),
                I32Const(1),
                Else,
                LocalGet(2),
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                I32Eqz,
                If(BlockType::Result(ValType::I32)),
                I32Const(0),
                Else,
                I32Const(2),
                End,
                End,
                RefI31,
                End,
            ],
        );
        body
    }

    // Shape, descriptor and instance have already been checked. This mode
    // observes closed/moved owners but cannot read the underlying handle.
    pub(super) fn inspect_owner(&self, body: &mut Function) {
        emit(
            body,
            &[
                LocalGet(2),
                I32Const(INSPECT_OWNER),
                I32Eq,
                If(BlockType::Empty),
            ],
        );
        self.state(body, 4);
        body.instruction(&StructGet {
            struct_type_index: self.types.state,
            field_index: OWNED,
        });
        self.require(body, "WIT resource status requires an owner");
        self.state(body, 4);
        emit(body, &[Return, End]);
    }
}
