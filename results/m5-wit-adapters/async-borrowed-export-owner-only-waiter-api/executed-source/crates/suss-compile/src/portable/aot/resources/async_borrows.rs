//! Incoming asynchronous borrows use the existing carrier and a detached call
//! token. The private driver roots that token until Source and nested canonical
//! loans retire; dropping its borrowed table entries never disposes the owner.
use super::*;

pub(in crate::portable::aot) struct Functions {
    pub begin: u32,
    pub detach: u32,
    pub retire: u32,
}
pub(super) const NAMES: [&str; 3] = [
    "begin-borrow-scope",
    "detach-borrow-scope",
    "retire-borrow-scope",
];
impl Functions {
    pub fn wire(types: &mut TypeSection, imports: &mut ImportSection, first: u32) -> Self {
        for (index, name) in NAMES.into_iter().enumerate() {
            let ty = next_type(types);
            types.ty().function(
                if index == 0 { vec![] } else { vec![VALUE] },
                if index == 2 { vec![] } else { vec![VALUE] },
            );
            imports.import(SHARED_MODULE, &shared_name(name), EntityType::Function(ty));
        }
        Self {
            begin: first,
            detach: first + 1,
            retire: first + 2,
        }
    }
    pub fn export_aliases(&self, exports: &mut ExportSection) {
        for (name, index) in NAMES
            .into_iter()
            .zip([self.begin, self.detach, self.retire])
        {
            exports.export(name, ExportKind::Func, index);
        }
    }
}
impl Carrier {
    pub fn emit_async_borrow_functions(
        &self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        exports: &mut ExportSection,
        imported: u32,
    ) {
        for (index, (name, body)) in NAMES
            .into_iter()
            .zip([
                self.begin_async_borrow(),
                self.detach_async_borrow(),
                self.retire_async_borrow(),
            ])
            .enumerate()
        {
            let ty = next_type(types);
            types.ty().function(
                if index == 0 { vec![] } else { vec![VALUE] },
                if index == 2 { vec![] } else { vec![VALUE] },
            );
            exports.export(
                &shared_name(name),
                ExportKind::Func,
                imported + functions.len(),
            );
            functions.function(ty);
            code.function(&body);
        }
    }
    fn begin_async_borrow(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(1, VALUE)]);
        emit(
            &mut body,
            &[
                GlobalGet(self.borrow_scope),
                // 0 = expired, 1 = synchronous call, 2 = asynchronous call.
                I32Const(2),
                RefNull(HeapType::Abstract {
                    shared: false,
                    ty: AbstractHeapType::Eq,
                }),
                StructNew(self.types.token),
                LocalTee(0),
                GlobalSet(self.borrow_scope),
                LocalGet(0),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 2,
                },
                End,
            ],
        );
        body
    }
    fn detach_async_borrow(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                GlobalSet(self.borrow_scope),
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                ArrayGet(runtime_abi::ARGS),
                End,
            ],
        );
        body
    }
    fn retire_async_borrow(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(2, VALUE)]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(self.types.token)),
                StructGet {
                    struct_type_index: self.types.token,
                    field_index: 0,
                },
                I32Const(2),
                I32Ne,
                If(BlockType::Empty),
                Unreachable,
                End,
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(self.types.token)),
                I32Const(0),
                StructSet {
                    struct_type_index: self.types.token,
                    field_index: 0,
                },
                Block(BlockType::Empty),
                Loop(BlockType::Empty),
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(self.types.token)),
                StructGet {
                    struct_type_index: self.types.token,
                    field_index: 1,
                },
                LocalTee(1),
                RefIsNull,
                BrIf(1),
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                LocalSet(2),
            ],
        );
        self.state(&mut body, 2);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: BORROWS,
                },
                If(BlockType::Empty),
                Unreachable,
                End,
            ],
        );
        self.state(&mut body, 2);
        body.instruction(&StructGet {
            struct_type_index: self.types.state,
            field_index: HANDLE,
        });
        self.state(&mut body, 2);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: DROP,
                },
                CallRef(self.types.drop),
                // Retain the current entry through fallible canonical drop, then
                // checkpoint without allocation. A trap requires whole-Store disposal.
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(self.types.token)),
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                ArrayGet(runtime_abi::ARGS),
                StructSet {
                    struct_type_index: self.types.token,
                    field_index: 1,
                },
                Br(0),
                End,
                End,
                End,
            ],
        );
        body
    }
}
