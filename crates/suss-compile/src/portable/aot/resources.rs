//! Opaque source carriers for imported resources. Canonical indices stay private.
use crate::runtime_abi;
use wasm_encoder::*;

use super::VALUE;
mod borrows;
mod async_borrows;
pub(super) use async_borrows::Functions as BorrowFunctions;
mod loans;
mod wait;
pub(super) use borrows::Context as BorrowContext;
mod local;
mod local_pool;
mod scopes;
mod task;
pub(super) use local::emit as emit_local_operations;
pub(super) use local_pool::module as backing_module;
pub(super) const API_OPERATIONS: &[&str] = &["close!", "call-with-scope", "await-borrows",
    "task-scope-open", "task-scope-next", "owner-status"];
pub(super) const TYPE: u32 = 0;
const HANDLE: u32 = 1;
pub(super) const STATUS: u32 = 2;
const OWNED: u32 = 3;
const DROP: u32 = 4;
const SCOPE_OR_TOKEN: u32 = 5;
const BORROWS: u32 = 6;
const WAITERS: u32 = 7;
const MOVED: i32 = 1;
const CLOSED: i32 = 2;

fn next_type(types: &TypeSection) -> u32 {
    types.len() + runtime_abi::TYPE_COUNT - 1
}
fn reference(index: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: false,
        heap_type: HeapType::Concrete(index),
    })
}
#[derive(Clone, Copy)]
pub(super) struct Types {
    pub drop: u32,
    pub state: u32,
    pub token: u32,
    pub make: u32,
    pub check: u32,
    pub close: u32,
    pub reserve: u32,
    pub commit: u32,
    pub gather: u32,
}
impl Types {
    /// Append after the adapter's fixed helper types; no shared ABI type changes.
    pub fn declare(types: &mut TypeSection) -> Self {
        let drop = next_type(types);
        types.ty().function([ValType::I32], []);
        let state = next_type(types);
        types.ty().struct_([
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: true,
            },
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(reference(drop)),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(VALUE),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: true,
            },
            FieldType {
                element_type: StorageType::Val(VALUE),
                mutable: true,
            },
        ]);
        let token = next_type(types);
        types.ty().struct_([
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: true,
            },
            FieldType {
                element_type: StorageType::Val(VALUE),
                mutable: true,
            },
        ]);
        let make = next_type(types);
        types
            .ty()
            .function([ValType::I32, ValType::I32, reference(drop)], [VALUE]);
        let check = next_type(types);
        types
            .ty()
            .function([VALUE, ValType::I32, ValType::I32], [reference(state)]);
        let close = next_type(types);
        types.ty().function([VALUE], []);
        let reserve = next_type(types);
        types.ty().function([VALUE, ValType::I32, VALUE], [VALUE]);
        let commit = next_type(types);
        types.ty().function([VALUE], []);
        let gather = next_type(types);
        types.ty().function([VALUE, VALUE], [VALUE]);
        Self {
            drop,
            state,
            token,
            make,
            check,
            close,
            reserve,
            commit,
            gather,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct FutureHelpers {
    pub pending: u32,
    pub status: u32,
    pub resolve: u32,
    pub open_scope: u32,
    pub next_owner: u32,
    pub register_owner: u32,
}
#[derive(Clone, Copy)]
pub(super) struct Helpers {
    pub object_new: u32,
    pub string_new: u32,
    pub string_set: u32,
    pub error_new: u32,
    pub error_tag: u32,
    pub futures: Option<FutureHelpers>,
}
/// The descriptor is a closed, nonconstructible native class with one private
/// state slot. State is neither a source number nor a source-visible collection.
pub(super) struct Carrier {
    pub types: Types,
    pub helpers: Helpers,
    pub descriptor: u32,
    pub scope: u32,
    pub borrow_scope: u32,
    pub check_function: u32,
    pub close_function: u32,
}
fn emit(body: &mut Function, code: &[Instruction<'_>]) {
    for instruction in code {
        body.instruction(instruction);
    }
}
pub(super) fn string(body: &mut Function, helpers: Helpers, text: &str, scratch: u32) {
    use Instruction::*;
    let units = text.encode_utf16().collect::<Vec<_>>();
    emit(
        body,
        &[
            I32Const(units.len() as i32),
            Call(helpers.string_new),
            LocalSet(scratch),
        ],
    );
    for (index, unit) in units.into_iter().enumerate() {
        emit(
            body,
            &[
                LocalGet(scratch),
                I32Const(index as i32),
                I32Const(unit as i32),
                Call(helpers.string_set),
                Drop,
            ],
        );
    }
    body.instruction(&LocalGet(scratch));
}
impl Carrier {
    fn fail(&self, body: &mut Function, message: &str) {
        string(body, self.helpers, message, 5);
        emit(
            body,
            &[
                Instruction::Call(self.helpers.error_new),
                Instruction::Throw(self.helpers.error_tag),
            ],
        );
    }
    fn require(&self, body: &mut Function, message: &str) {
        use Instruction::*;
        emit(body, &[I32Eqz, If(BlockType::Empty)]);
        self.fail(body, message);
        body.instruction(&End);
    }
    fn state(&self, body: &mut Function, local: u32) {
        emit(
            body,
            &[
                Instruction::LocalGet(local),
                Instruction::RefCastNonNull(HeapType::Concrete(self.types.state)),
            ],
        );
    }
    pub fn make(&self) -> Function {
        self.make_with_ownership(true)
    }
    pub fn make_borrow(&self) -> Function {
        self.make_with_ownership(false)
    }
    fn make_with_ownership(&self, owned: bool) -> Function {
        use Instruction::*;
        let mut body = Function::new([(2, VALUE)]);
        emit(
            &mut body,
            &[
                GlobalGet(self.descriptor),
                LocalGet(1),
                LocalGet(0),
                I32Const(0),
                I32Const(i32::from(owned)),
                LocalGet(2),
                GlobalGet(if owned { self.scope } else { self.borrow_scope }),
                I32Const(0), // no outstanding asynchronous loans
                runtime_abi::sentinel_value(runtime_abi::NIL), // no borrow-retirement waiters
                StructNew(self.types.state),
                LocalTee(3),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 1,
                },
                Call(self.helpers.object_new),
                LocalSet(4),
            ],
        );
        if owned {
            scopes::register(self, &mut body, 3, 4);
        } else {
            borrows::register(self, &mut body, 3);
        }
        emit(&mut body, &[LocalGet(4), End]);
        body
    }
    /// Return the private state only after class, shape, type, status and owner
    /// checks. Failed validation throws a language exception before host calls.
    pub fn check(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(3, VALUE), (1, ValType::I32)]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                RefTestNonNull(HeapType::Concrete(runtime_abi::OBJECT)),
            ],
        );
        self.require(&mut body, "WIT resource requires an opaque handle");
        emit(
            &mut body,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::OBJECT)),
                StructGet {
                    struct_type_index: runtime_abi::OBJECT,
                    field_index: 0,
                },
                GlobalGet(self.descriptor),
                RefEq,
            ],
        );
        self.require(&mut body, "WIT resource requires an opaque handle");
        emit(
            &mut body,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::OBJECT)),
                StructGet {
                    struct_type_index: runtime_abi::OBJECT,
                    field_index: 1,
                },
                LocalTee(3),
                RefTestNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            ],
        );
        self.require(&mut body, "WIT resource handle storage is invalid");
        emit(
            &mut body,
            &[
                LocalGet(3),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                ArrayLen,
                I32Const(1),
                I32Eq,
            ],
        );
        self.require(&mut body, "WIT resource handle storage is invalid");
        emit(
            &mut body,
            &[
                LocalGet(3),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                LocalTee(4),
                RefTestNonNull(HeapType::Concrete(self.types.state)),
            ],
        );
        self.require(&mut body, "WIT resource handle storage is invalid");
        emit(
            &mut body,
            &[LocalGet(1), I32Const(0), I32GeS, If(BlockType::Empty)],
        );
        self.state(&mut body, 4);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: TYPE,
                },
                LocalGet(1),
                I32Eq,
            ],
        );
        self.require(&mut body, "WIT resource handle has the wrong declared type");
        body.instruction(&End);
        self.inspect_owner(&mut body);
        self.state(&mut body, 4);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: STATUS,
                },
                I32Eqz,
            ],
        );
        self.require(&mut body, "WIT resource handle is closed or moved");
        self.state(&mut body, 4);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: OWNED,
                },
                I32Eqz,
                If(BlockType::Empty),
            ],
        );
        self.state(&mut body, 4);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: SCOPE_OR_TOKEN,
                },
                RefCastNonNull(HeapType::Concrete(self.types.token)),
                StructGet {
                    struct_type_index: self.types.token,
                    field_index: 0,
                },
                LocalTee(6),
                I32Const(1),
                I32GeU,
                LocalGet(6),
                I32Const(2),
                I32LeU,
                I32And,
            ],
        );
        self.require(&mut body, "Borrowed WIT resource escaped its call");
        body.instruction(&End);
        emit(&mut body, &[LocalGet(2), I32Const(1), I32Eq, If(BlockType::Empty)]);
        self.state(&mut body, 4);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: OWNED,
                },
                I32Const(1),
                I32Eq,
            ],
        );
        self.require(&mut body, "WIT resource operation requires ownership");
        self.state(&mut body, 4);
        emit(&mut body, &[StructGet { struct_type_index: self.types.state, field_index: BORROWS }, I32Eqz]);
        self.require(&mut body, "WIT resource owner has outstanding asynchronous borrows");
        body.instruction(&End);
        emit(&mut body, &[LocalGet(2), I32Const(2), I32Eq, If(BlockType::Empty)]);
        self.state(&mut body, 4);
        emit(&mut body, &[StructGet { struct_type_index: self.types.state, field_index: OWNED }, I32Const(1), I32Eq]);
        self.require(&mut body, "Asynchronous WIT borrow requires a source owner");
        self.state(&mut body, 4);
        emit(&mut body, &[StructGet { struct_type_index: self.types.state, field_index: SCOPE_OR_TOKEN }, RefIsNull]);
        self.require(&mut body, "Asynchronous WIT borrow cannot escape a synchronous resource scope");
        body.instruction(&End);
        // Outgoing async codecs also accept a still-live incoming async view.
        // await-borrows retains mode 2 and its source-owner-only API contract.
        emit(&mut body, &[LocalGet(2), I32Const(3), I32Eq, If(BlockType::Empty)]);
        self.state(&mut body, 4);
        emit(&mut body, &[StructGet { struct_type_index: self.types.state, field_index: OWNED }, If(BlockType::Empty)]);
        self.state(&mut body, 4);
        emit(&mut body, &[StructGet { struct_type_index: self.types.state, field_index: SCOPE_OR_TOKEN }, RefIsNull]);
        self.require(&mut body, "Asynchronous WIT borrow cannot escape a synchronous resource scope");
        body.instruction(&Else);
        self.state(&mut body, 4);
        emit(&mut body, &[
            StructGet { struct_type_index: self.types.state, field_index: SCOPE_OR_TOKEN },
            RefCastNonNull(HeapType::Concrete(self.types.token)),
            StructGet { struct_type_index: self.types.token, field_index: 0 },
            I32Const(2), I32Eq,
        ]);
        self.require(&mut body, "Asynchronous WIT borrow requires an asynchronous call scope");
        emit(&mut body, &[End, End]);
        self.state(&mut body, 4);
        body.instruction(&End);
        body
    }
    pub fn close(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(1, VALUE)]);
        emit(
            &mut body,
            &[
                LocalGet(0),
                I32Const(-1),
                I32Const(1),
                Call(self.check_function),
                LocalSet(1),
            ],
        );
        self.state(&mut body, 1);
        emit(
            &mut body,
            &[
                I32Const(CLOSED),
                StructSet {
                    struct_type_index: self.types.state,
                    field_index: STATUS,
                },
            ],
        );
        self.state(&mut body, 1);
        body.instruction(&StructGet {
            struct_type_index: self.types.state,
            field_index: HANDLE,
        });
        self.state(&mut body, 1);
        emit(
            &mut body,
            &[
                StructGet {
                    struct_type_index: self.types.state,
                    field_index: DROP,
                },
                CallRef(self.types.drop),
                End,
            ],
        );
        body
    }
    /// Collect a private [state, own?, next] entry. Repeated borrows are
    /// permitted; any repeated state involving an own is rejected atomically.
    pub fn reserve(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(3, VALUE)]);
        emit(
            &mut body,
            &[
                LocalGet(2),
                LocalSet(3),
                Block(BlockType::Empty),
                Loop(BlockType::Empty),
                LocalGet(3),
                RefIsNull,
                BrIf(1),
                LocalGet(3),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                LocalGet(0),
                RefEq,
                If(BlockType::Empty),
                LocalGet(3),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                ArrayGet(runtime_abi::ARGS),
                RefCastNonNull(HeapType::I31),
                I31GetU,
                LocalGet(1),
                I32Or,
                I32Eqz,
            ],
        );
        self.require(
            &mut body,
            "WIT resource arguments contain conflicting ownership aliases",
        );
        emit(
            &mut body,
            &[
                End,
                LocalGet(3),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(2),
                ArrayGet(runtime_abi::ARGS),
                LocalSet(3),
                Br(0),
                End,
                End,
                LocalGet(0),
                LocalGet(1),
                RefI31,
                LocalGet(2),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 3,
                },
                End,
            ],
        );
        body
    }
    /// Revalidate every state before changing any status. There are no guest
    /// or host calls between this check and the complete move commit.
    pub fn commit(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([(5, VALUE)]);
        for commit in [false, true] {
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
                    I32Const(0),
                    ArrayGet(runtime_abi::ARGS),
                    LocalSet(2),
                ],
            );
            if commit {
                emit(
                    &mut body,
                    &[
                        LocalGet(1),
                        RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                        I32Const(1),
                        ArrayGet(runtime_abi::ARGS),
                        RefCastNonNull(HeapType::I31),
                        I31GetU,
                        I32Const(1), I32Eq,
                        If(BlockType::Empty),
                    ],
                );
                self.state(&mut body, 2);
                emit(
                    &mut body,
                    &[
                        I32Const(MOVED),
                        StructSet {
                            struct_type_index: self.types.state,
                            field_index: STATUS,
                        },
                        End,
                    ],
                );
            } else {
                self.state(&mut body, 2);
                emit(
                    &mut body,
                    &[
                        StructGet {
                            struct_type_index: self.types.state,
                            field_index: STATUS,
                        },
                        I32Eqz,
                    ],
                );
                self.require(&mut body, "WIT resource handle is closed or moved");
            }
            emit(
                &mut body,
                &[
                    LocalGet(1),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(2),
                    ArrayGet(runtime_abi::ARGS),
                    LocalSet(1),
                    Br(0),
                    End,
                    End,
                ],
            );
        }
        body.instruction(&End);
        body
    }
    pub fn invoke_close(&self) -> Function {
        use Instruction::*;
        let mut body = Function::new([]);
        emit(
            &mut body,
            &[
                LocalGet(1),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                Call(self.close_function),
                runtime_abi::sentinel_value(runtime_abi::NIL),
                End,
            ],
        );
        body
    }
}

#[cfg(all(test, suss_host, not(suss_generator)))]
mod tests;

mod plan;
pub(super) use plan::Plan;

/// Private core-module interface to the one installed source carrier. Async
/// codecs must share its descriptor and scopes instead of constructing another
/// nominal class for the same selected canonical resource.
pub(super) const SHARED_MODULE: &str = "suss.resource.adapter";
pub(super) fn shared_name(name: &str) -> String {
    format!("{}suss.resource.adapter.{name}", char::from(0_u8))
}
pub(super) struct Shared {
    pub types: Types,
    pub make: u32,
    pub make_borrow: u32,
    pub check: u32,
    pub close: u32,
    pub reserve: u32,
    pub commit: u32,
    pub acquire_borrows: u32,
    pub release_borrows: u32,
    pub drop_calls: Vec<u32>,
    pub local_borrow_drop: Option<u32>,
    pub import_count: u32,
}
impl Shared {
    pub fn wire(
        types: &mut TypeSection,
        imports: &mut ImportSection,
        first: u32,
        plan: &Plan,
    ) -> Self {
        let resources = plan.owner_count();
        let shared = Types::declare(types);
        for (name, ty) in [
            ("make-owned", shared.make),
            ("make-borrowed", shared.make),
            ("check", shared.check),
            ("close", shared.close),
            ("reserve", shared.reserve),
            ("commit", shared.commit),
        ] {
            imports.import(SHARED_MODULE, &shared_name(name), EntityType::Function(ty));
        }
        let mut drop_calls = Vec::new();
        for index in 0..resources {
            imports.import(SHARED_MODULE, &drop_name(index), EntityType::Function(shared.drop));
            drop_calls.push(first + 6 + index as u32);
        }
        let acquire_borrows = first + 6 + resources as u32;
        imports.import(SHARED_MODULE, &shared_name("acquire-borrows"), EntityType::Function(shared.commit));
        imports.import(SHARED_MODULE, &shared_name("release-borrows"), EntityType::Function(shared.commit));
        // Local borrowed arguments carry a backing representation, rather
        // than an imported canonical borrow-table entry. Reuse the installed
        // local no-op cleanup instead of applying resource.drop to that rep.
        // Append it so imported-only signatures and existing indices stay put.
        let local_borrow_drop = (!plan.local_ordinals().is_empty()).then(|| {
            imports.import(SHARED_MODULE, &shared_name("drop-local-borrow"), EntityType::Function(shared.drop));
            first + 8 + resources as u32
        });
        Self {
            types: shared,
            make: first,
            make_borrow: first + 1,
            check: first + 2,
            close: first + 3,
            reserve: first + 4,
            commit: first + 5,
            acquire_borrows,
            release_borrows: acquire_borrows + 1,
            drop_calls,
            local_borrow_drop,
            import_count: 8 + resources as u32 + u32::from(local_borrow_drop.is_some()),
        }
    }
    pub fn export(exports: &mut ExportSection, base: u32, drop_calls: &[u32]) {
        for (name, offset) in [
            ("make-owned", 0),
            ("make-borrowed", 9),
            ("check", 1),
            ("close", 2),
            ("reserve", 4),
            ("commit", 5),
        ] {
            exports.export(&shared_name(name), ExportKind::Func, base + offset);
        }
        for (index, function) in drop_calls.iter().enumerate() {
            exports.export(&drop_name(index), ExportKind::Func, *function);
        }
    }
}

/// Data codecs validate handles and write raw indices without changing state.
/// The enclosing invoker commits complete ownership transfers before handoff.
pub(super) struct Codec<'a> {
    pub plan: &'a Plan,
    pub resolve: &'a wit_parser::Resolve,
    pub drop_calls: &'a [u32],
    pub make_function: u32,
    pub make_borrow_function: u32,
    pub check_function: u32,
    pub state_type: u32,
    pub local_borrow_drop: Option<u32>,
    pub async_borrow: bool,
}
impl Codec<'_> {
    fn check_mode(&self, owned: bool) -> i32 { if owned { 1 } else if self.async_borrow { 3 } else { 0 } }
    fn ordinal(&self, id: wit_parser::TypeId) -> u32 {
        self.plan
            .owned_ordinal(self.resolve, id)
            .expect("validated canonical ownership domain")
    }
    pub fn copy(&self, body: &mut Function, id: wit_parser::TypeId, owned: bool) {
        use Instruction::*;
        let ordinal = self.ordinal(id);
        emit(
            body,
            &[
                LocalGet(0),
                I32Load(MemArg {
                    offset: 0,
                    align: 2,
                    memory_index: 0,
                }),
                I32Const(ordinal as i32),
                RefFunc(if !owned && self.plan.resources[ordinal as usize].local {
                    self.local_borrow_drop
                        .expect("local borrowed representation cleanup")
                } else {
                    self.drop_calls[ordinal as usize]
                }),
                Call(if owned {
                    self.make_function
                } else {
                    self.make_borrow_function
                }),
            ],
        );
    }
    /// Destroy an unlifted canonical owner at the current memory pointer. This
    /// is separate from freeing its containing transfer buffers, and must never
    /// be used after COPY has transferred responsibility to a source carrier.
    pub fn discard_owned(&self, body: &mut Function, id: wit_parser::TypeId) {
        body.instruction(&Instruction::LocalGet(0))
            .instruction(&Instruction::I32Load(MemArg {
                offset: 0, align: 2, memory_index: 0,
            }))
            .instruction(&Instruction::Call(self.drop_calls[self.ordinal(id) as usize]));
    }
    pub fn validate(&self, body: &mut Function, id: wit_parser::TypeId, owned: bool) {
        use Instruction::*;
        emit(
            body,
            &[
                LocalGet(0),
                I32Const(self.ordinal(id) as i32),
                I32Const(self.check_mode(owned)),
                Call(self.check_function),
                Drop,
            ],
        );
    }
    pub fn gather(&self, body: &mut Function, id: wit_parser::TypeId, owned: bool, reserve: u32) {
        use Instruction::*;
        emit(
            body,
            &[
                LocalGet(0),
                I32Const(self.ordinal(id) as i32),
                I32Const(self.check_mode(owned)),
                Call(self.check_function),
                I32Const(i32::from(owned)),
                LocalGet(1),
                Call(reserve),
                LocalSet(1),
            ],
        );
    }
    pub fn write(&self, body: &mut Function, id: wit_parser::TypeId, owned: bool) {
        use Instruction::*;
        emit(
            body,
            &[
                LocalGet(1),
                LocalGet(0),
                I32Const(self.ordinal(id) as i32),
                I32Const(self.check_mode(owned)),
                Call(self.check_function),
                StructGet {
                    struct_type_index: self.state_type,
                    field_index: HANDLE,
                },
                I32Store(MemArg {
                    offset: 0,
                    align: 2,
                    memory_index: 0,
                }),
            ],
        );
    }
}

pub(super) fn drop_name(index: usize) -> String {
    format!("{}suss.resource.drop.{index}", char::from(0_u8))
}
pub(super) struct Wiring {
    pub descriptor_new: u32,
    pub object_new: u32,
    pub try_invoke: u32,
    pub futures: FutureHelpers,
    pub drop_calls: Vec<u32>,
    pub local: Option<local::Wiring>,
    pub import_count: u32,
}
pub(super) fn wire(
    types: &mut TypeSection,
    imports: &mut ImportSection,
    first: u32,
    plan: &Plan,
) -> Wiring {
    for (name, params) in [
        ("descriptor-new-core", vec![VALUE; 3]),
        ("object-new", vec![VALUE; 2]),
        ("try-invoke", vec![VALUE; 3]),
    ] {
        let ty = next_type(types);
        types.ty().function(params, [VALUE]);
        imports.import("suss.runtime", name, EntityType::Function(ty));
    }
    let mut drop_calls = Vec::new();
    for index in 0..plan.owner_count() {
        let ty = next_type(types);
        types.ty().function([ValType::I32], []);
        imports.import("suss.host", &drop_name(index), EntityType::Function(ty));
        drop_calls.push(first + 3 + index as u32);
    }
    let local = local::wire(
        types,
        imports,
        first + 3 + plan.owner_count() as u32,
        plan,
    );
    let import_count = 3
        + plan.owner_count() as u32
        + local.as_ref().map_or(0, |l| 2 + 2 * l.calls.len() as u32);
    // Append future helpers after existing drop/local imports, preserving their
    // established indices. These are compiled core imports, not WIT endpoints.
    let futures = FutureHelpers { pending: first + import_count, status: first + import_count + 1, resolve: first + import_count + 2,
        open_scope: first + import_count + 3,
        next_owner: first + import_count + 4,
        register_owner: first + import_count + 5,
    };
    for (name, params, results) in [
        ("future-pending-new", vec![], vec![VALUE]),
        ("future-status", vec![VALUE], vec![ValType::I32]),
        ("future-resolve", vec![VALUE, VALUE], vec![ValType::I32]),
        ("async-task-scope-open", vec![], vec![VALUE]),
        ("async-task-scope-next", vec![VALUE], vec![VALUE]),
        ("async-task-scope-register", vec![VALUE], vec![]),
    ] {
        let ty = next_type(types); types.ty().function(params, results);
        imports.import("suss.bindings.runtime", name, EntityType::Function(ty));
    }
    let import_count = import_count + 6;
    Wiring {
        local,
        futures,
        import_count,
        descriptor_new: first,
        object_new: first + 1,
        try_invoke: first + 2,
        drop_calls,
    }
}
pub(super) fn initialize_descriptor(
    body: &mut Function,
    helpers: Helpers,
    descriptor_new: u32,
    descriptor: u32,
) {
    use Instruction::*;
    string(body, helpers, "resource-state", 0);
    body.instruction(&ArrayNewFixed {
        array_type_index: runtime_abi::ARGS,
        array_size: 1,
    });
    string(body, helpers, "suss.resource.Handle", 0);
    emit(
        body,
        &[
            I32Const(0),
            RefI31,
            Call(descriptor_new),
            GlobalSet(descriptor),
        ],
    );
}
pub(super) fn install_operation(
    body: &mut Function,
    cell: u32,
    invoker: u32,
    arity: i32,
    wiring: &super::imports::Wiring,
) {
    use Instruction::*;
    emit(
        body,
        &[
            GlobalGet(cell),
            runtime_abi::sentinel_value(runtime_abi::NIL),
            RefFunc(invoker),
            I32Const(arity),
            I32Const(arity),
            Call(wiring.closure_new),
            Call(wiring.binding_set),
            Drop,
        ],
    );
}

pub(super) fn new_name(index: u32) -> String {
    format!("{}suss.resource.new.{index}", char::from(0_u8))
}
pub(super) fn rep_name(index: u32) -> String {
    format!("{}suss.resource.rep.{index}", char::from(0_u8))
}
