//! Opaque references to canonical error contexts. Forwarding copies a reference;
//! it never commits a resource move or changes the source wrapper's liveness.
use super::{VALUE, strings};
use crate::runtime_abi;
use wasm_encoder::*;
use wit_parser::{Resolve, Type, TypeId, TypeIdVisitor, WorldId};

pub(crate) const MODULE: &str = "suss.error-context.adapter";
pub(super) const OPERATIONS: &[&str] = &["new", "debug-message", "close!"];
pub(crate) const NEW: &str = "\0suss.error-context.new";
pub(crate) const DEBUG: &str = "\0suss.error-context.debug-message";
pub(crate) const DROP: &str = "\0suss.error-context.drop";
pub(super) const FUNCTIONS: u32 = 14;
pub(crate) fn shared_name(name: &str) -> String {
    format!("{}suss.error-context.{name}", char::from(0_u8))
}

/// The builtin can occur directly in a signature or behind shared aliases.
/// Use the selected-world traversal and visit each declared type at most once.
pub(crate) fn selected(resolve: &Resolve, world: WorldId) -> bool {
    #[derive(Default)]
    struct Contexts {
        seen: std::collections::HashSet<TypeId>,
        found: bool,
    }
    impl TypeIdVisitor for Contexts {
        fn before_visit_type_id(&mut self, id: TypeId) -> bool {
            !self.found && self.seen.insert(id)
        }

        fn visit_type(&mut self, resolve: &Resolve, ty: &Type) {
            match ty {
                Type::ErrorContext => self.found = true,
                Type::Id(id) => self.visit_type_id(resolve, *id),
                _ => {}
            }
        }
    }
    let mut contexts = Contexts::default();
    contexts.visit_world(resolve, world);
    contexts.found
}

fn signature<P, R>(types: &mut TypeSection, params: P, results: R) -> u32
where
    P: IntoIterator<Item = ValType>,
    P::IntoIter: ExactSizeIterator,
    R: IntoIterator<Item = ValType>,
    R::IntoIter: ExactSizeIterator,
{
    let index = types.len() + runtime_abi::TYPE_COUNT - 1;
    types.ty().function(params, results);
    index
}
#[derive(Clone, Copy)]
pub(super) struct Wiring {
    pub descriptor_new: u32,
    pub object_new: u32,
    pub class_value_new: u32,
    pub new: u32,
    pub debug: u32,
    pub drop: u32,
    pub import_count: u32,
}
pub(super) fn wire(
    types: &mut TypeSection,
    imports: &mut ImportSection,
    first: u32,
    objects: Option<(u32, u32)>,
) -> Wiring {
    let (descriptor_new, object_new, count) = if let Some((a, b)) = objects {
        (a, b, 0)
    } else {
        for (name, n) in [("descriptor-new-core", 3), ("object-new", 2)] {
            let ty = signature(types, vec![VALUE; n], [VALUE]);
            imports.import("suss.runtime", name, EntityType::Function(ty));
        }
        (first, first + 1, 2)
    };
    let class_value_new = first + count;
    let ty = signature(types, [VALUE], [VALUE]);
    imports.import("suss.runtime", "class-value-new", EntityType::Function(ty));
    let count = count + 1;
    for (name, params, results) in [
        (NEW, vec![ValType::I32; 2], vec![ValType::I32]),
        (DEBUG, vec![ValType::I32; 2], vec![]),
        (DROP, vec![ValType::I32], vec![]),
    ] {
        let ty = signature(types, params, results);
        imports.import("suss.host", name, EntityType::Function(ty));
    }
    Wiring {
        descriptor_new,
        object_new,
        class_value_new,
        new: first + count,
        debug: first + count + 1,
        drop: first + count + 2,
        import_count: count + 3,
    }
}
#[derive(Clone, Copy)]
pub(super) struct Codec {
    pub make: u32,
    pub handle: u32,
    pub close: u32,
    pub discard: u32,
    pub pin: u32,
    pub unpin: u32,
}
impl Codec {
    pub fn wire(types: &mut TypeSection, imports: &mut ImportSection, first: u32) -> Self {
        for (name, params, results) in [
            ("make", vec![ValType::I32], vec![VALUE]),
            ("handle", vec![VALUE], vec![ValType::I32]),
            ("close", vec![VALUE], vec![]),
            ("discard", vec![ValType::I32], vec![]),
            ("pin", vec![VALUE], vec![]),
            ("unpin", vec![VALUE], vec![]),
        ] {
            let ty = signature(types, params, results);
            imports.import(MODULE, &shared_name(name), EntityType::Function(ty));
        }
        Self {
            make: first,
            handle: first + 1,
            close: first + 2,
            discard: first + 3,
            pin: first + 4,
            unpin: first + 5,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Carrier {
    pub state: u32,
    pub descriptor: u32,
    pub base: u32,
    pub wiring: Wiring,
}
fn emit(f: &mut Function, code: &[Instruction<'_>]) {
    for instruction in code {
        f.instruction(instruction);
    }
}
fn memory(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 2,
        memory_index: 0,
    }
}
impl Carrier {
    pub fn state_type(types: &mut TypeSection) -> u32 {
        let index = types.len() + runtime_abi::TYPE_COUNT - 1;
        types.ty().struct_([
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: false,
            },
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: true,
            },
            // Copies into pending canonical writers may outlive Source close.
            FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: true,
            },
        ]);
        index
    }
    pub fn codec(self) -> Codec {
        Codec {
            make: self.base,
            handle: self.base + 1,
            close: self.base + 3,
            discard: self.base + 11,
            pin: self.base + 12,
            unpin: self.base + 13,
        }
    }
    fn cast(self) -> Instruction<'static> {
        Instruction::RefCastNonNull(HeapType::Concrete(self.state))
    }
    fn get(self, field: u32) -> Instruction<'static> {
        Instruction::StructGet {
            struct_type_index: self.state,
            field_index: field,
        }
    }
    fn string(self, f: &mut Function, text: &str, scratch: u32) {
        use Instruction::*;
        emit(
            f,
            &[
                I32Const(text.encode_utf16().count() as i32),
                Call(4),
                LocalSet(scratch),
            ],
        );
        for (i, unit) in text.encode_utf16().enumerate() {
            emit(
                f,
                &[
                    LocalGet(scratch),
                    I32Const(i as i32),
                    I32Const(i32::from(unit)),
                    Call(5),
                    Drop,
                ],
            );
        }
        f.instruction(&LocalGet(scratch));
    }
    fn fail(self, f: &mut Function, text: &str, scratch: u32) {
        self.string(f, text, scratch);
        emit(f, &[Instruction::Call(3), Instruction::Throw(0)]);
    }
    fn require(self, f: &mut Function, text: &str, scratch: u32) {
        emit(f, &[Instruction::I32Eqz, Instruction::If(BlockType::Empty)]);
        self.fail(f, text, scratch);
        f.instruction(&Instruction::End);
    }
    pub fn initialize(self, f: &mut Function) {
        use Instruction::*;
        self.string(f, "reference", 0);
        f.instruction(&ArrayNewFixed {
            array_type_index: runtime_abi::ARGS,
            array_size: 1,
        });
        // descriptor-new-core takes fields, mutable-field names, then type name.
        f.instruction(&RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }));
        self.string(f, "suss.error-context.Context", 0);
        emit(
            f,
            &[
                Call(self.wiring.descriptor_new),
                GlobalSet(self.descriptor),
                // Ordinary `type` reads the descriptor's cached class value.
                GlobalGet(self.descriptor),
                Call(self.wiring.class_value_new),
                Drop,
            ],
        );
    }
    fn count(self, f: &mut Function, offset: u32, amount: i64) {
        use Instruction::*;
        emit(
            f,
            &[
                GlobalGet(self.descriptor + offset),
                I64Const(amount),
                I64Add,
                GlobalSet(self.descriptor + offset),
            ],
        );
    }
    fn storage(self, f: &mut Function) {
        use Instruction::*;
        emit(
            f,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::OBJECT)),
                StructGet {
                    struct_type_index: runtime_abi::OBJECT,
                    field_index: 1,
                },
            ],
        );
    }
    pub fn emit(
        self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        exports: &mut ExportSection,
    ) {
        use Instruction::*;
        let state_ref = ValType::Ref(RefType {
            nullable: false,
            heap_type: HeapType::Concrete(self.state),
        });
        let signatures = [
            (vec![ValType::I32], vec![VALUE]),
            (vec![VALUE], vec![ValType::I32]),
            (vec![VALUE], vec![state_ref]),
            (vec![VALUE], vec![]),
            (vec![VALUE], vec![VALUE]),
            (vec![VALUE], vec![VALUE]),
            (vec![VALUE; 2], vec![VALUE]),
            (vec![VALUE; 2], vec![VALUE]),
            (vec![VALUE; 2], vec![VALUE]),
            (vec![], vec![ValType::I64]),
            (vec![], vec![ValType::I64]),
            (vec![ValType::I32], vec![]),
            (vec![VALUE], vec![]),
            (vec![VALUE], vec![]),
        ];
        for (index, (p, r)) in signatures.into_iter().enumerate() {
            let ty = if (6..=8).contains(&index) {
                runtime_abi::INVOKE
            } else {
                signature(types, p, r)
            };
            functions.function(ty);
        }
        for (name, offset) in [
            ("make", 0),
            ("handle", 1),
            ("close", 3),
            ("stats", 9),
            ("drops", 10),
            ("discard", 11),
            ("pin", 12),
            ("unpin", 13),
        ] {
            exports.export(&shared_name(name), ExportKind::Func, self.base + offset);
        }
        let mut make = Function::new([(1, VALUE)]);
        emit(
            &mut make,
            &[
                GlobalGet(self.descriptor),
                LocalGet(0),
                I32Const(0),
                I32Const(0),
                StructNew(self.state),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 1,
                },
                Call(self.wiring.object_new),
                LocalSet(1),
            ],
        );
        self.count(&mut make, 1, 1);
        self.count(&mut make, 2, 1);
        emit(&mut make, &[LocalGet(1), End]);
        code.function(&make);
        let mut handle = Function::new([(1, VALUE)]);
        emit(
            &mut handle,
            &[
                LocalGet(0),
                Call(self.base + 2),
                LocalSet(1),
                LocalGet(1),
                self.cast(),
                self.get(1),
                I32Eqz,
            ],
        );
        self.require(&mut handle, "WIT error-context reference is closed", 1);
        emit(&mut handle, &[LocalGet(1), self.cast(), self.get(0), End]);
        code.function(&handle);
        let mut unwrap = Function::new([(1, VALUE)]);
        emit(
            &mut unwrap,
            &[
                LocalGet(0),
                RefTestNonNull(HeapType::Concrete(runtime_abi::OBJECT)),
            ],
        );
        self.require(
            &mut unwrap,
            "WIT error-context requires an opaque reference",
            1,
        );
        emit(
            &mut unwrap,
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
        self.require(
            &mut unwrap,
            "WIT error-context reference belongs to another instance or class",
            1,
        );
        self.storage(&mut unwrap);
        emit(
            &mut unwrap,
            &[RefTestNonNull(HeapType::Concrete(runtime_abi::ARGS))],
        );
        self.require(&mut unwrap, "WIT error-context storage is invalid", 1);
        self.storage(&mut unwrap);
        emit(
            &mut unwrap,
            &[
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                ArrayLen,
                I32Const(1),
                I32Eq,
            ],
        );
        self.require(&mut unwrap, "WIT error-context storage is invalid", 1);
        self.storage(&mut unwrap);
        emit(
            &mut unwrap,
            &[
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                LocalTee(1),
                RefTestNonNull(HeapType::Concrete(self.state)),
            ],
        );
        self.require(&mut unwrap, "WIT error-context storage is invalid", 1);
        emit(&mut unwrap, &[LocalGet(1), self.cast(), End]);
        code.function(&unwrap);
        let mut close = Function::new([(1, VALUE)]);
        emit(
            &mut close,
            &[
                LocalGet(0),
                Call(self.base + 2),
                LocalSet(1),
                LocalGet(1),
                self.cast(),
                self.get(1),
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(1),
                self.cast(),
                I32Const(1),
                StructSet {
                    struct_type_index: self.state,
                    field_index: 1,
                },
                LocalGet(1),
                self.cast(),
                self.get(2),
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(1),
                self.cast(),
                self.get(0),
                Call(self.wiring.drop),
            ],
        );
        self.count(&mut close, 1, -1);
        self.count(&mut close, 3, 1);
        emit(&mut close, &[End, End, End]);
        code.function(&close);
        let helpers = strings::Helpers {
            new: 4,
            length: super::HELPERS,
            unit: super::HELPERS + 1,
            set_unit: 5,
            realloc: super::HELPERS + 2,
        };
        let mut new = Function::new([(1, VALUE), (5, ValType::I32)]);
        let locals = strings::Locals {
            value: 0,
            pointer: 2,
            length: 3,
            index: 4,
            unit: 5,
        };
        strings::validate(&mut new, &locals, &helpers, |f| {
            self.fail(f, "error-context/new requires a Unicode string", 1)
        });
        strings::copy_out(&mut new, &locals, &helpers);
        emit(
            &mut new,
            &[
                LocalGet(2),
                LocalGet(3),
                Call(self.wiring.new),
                LocalSet(6),
                LocalGet(2),
                LocalGet(3),
                I32Const(2),
                I32Mul,
                Call(super::HELPERS + 3),
                LocalGet(6),
                Call(self.base),
                End,
            ],
        );
        code.function(&new);
        let mut debug = Function::new([(1, VALUE), (6, ValType::I32)]);
        emit(
            &mut debug,
            &[
                LocalGet(0),
                Call(self.base + 1),
                LocalSet(7),
                I32Const(0),
                I32Const(0),
                I32Const(4),
                I32Const(8),
                Call(super::HELPERS + 2),
                LocalSet(6),
                LocalGet(7),
                LocalGet(6),
                Call(self.wiring.debug),
                LocalGet(6),
                I32Load(memory(0)),
                LocalSet(2),
                LocalGet(6),
                I32Load(memory(4)),
                LocalSet(3),
            ],
        );
        strings::copy_in(
            &mut debug,
            &strings::Locals {
                value: 1,
                pointer: 2,
                length: 3,
                index: 4,
                unit: 5,
            },
            &helpers,
        );
        emit(
            &mut debug,
            &[
                LocalGet(2),
                LocalGet(3),
                I32Const(2),
                I32Mul,
                Call(super::HELPERS + 3),
                LocalGet(6),
                I32Const(8),
                Call(super::HELPERS + 3),
                LocalGet(1),
                End,
            ],
        );
        code.function(&debug);
        for target in [self.base + 4, self.base + 5, self.base + 3] {
            let mut invoke = Function::new([]);
            emit(
                &mut invoke,
                &[
                    LocalGet(1),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(0),
                    ArrayGet(runtime_abi::ARGS),
                    Call(target),
                ],
            );
            if target == self.base + 3 {
                invoke.instruction(&runtime_abi::sentinel_value(runtime_abi::NIL));
            }
            invoke.instruction(&End);
            code.function(&invoke);
        }
        let mut stats = Function::new([]);
        emit(
            &mut stats,
            &[
                GlobalGet(self.descriptor + 2),
                I64Const(32),
                I64Shl,
                GlobalGet(self.descriptor + 1),
                I64Or,
                End,
            ],
        );
        code.function(&stats);
        let mut drops = Function::new([]);
        emit(&mut drops, &[GlobalGet(self.descriptor + 3), End]);
        code.function(&drops);
        // A Returned result can own a local canonical reference before COPY
        // creates any Source carrier. Retire it without fabricating a wrapper.
        let mut discard = Function::new([]);
        emit(&mut discard, &[LocalGet(0), Call(self.wiring.drop)]);
        self.count(&mut discard, 3, 1);
        discard.instruction(&End);
        code.function(&discard);

        // A pending canonical write can lift its argument only after a later
        // rendezvous. Close invalidates the wrapper immediately but defers the
        // single underlying drop until the final pin retires.
        for acquire in [true, false] {
            let mut f = Function::new([(1, VALUE)]);
            emit(
                &mut f,
                &[
                    LocalGet(0),
                    Call(self.base + 2),
                    LocalSet(1),
                    LocalGet(1),
                    self.cast(),
                    self.get(2),
                    I32Const(if acquire { -1 } else { 0 }),
                    I32Eq,
                    If(BlockType::Empty),
                    Unreachable,
                    End,
                    LocalGet(1),
                    self.cast(),
                    LocalGet(1),
                    self.cast(),
                    self.get(2),
                    I32Const(if acquire { 1 } else { -1 }),
                    I32Add,
                    StructSet {
                        struct_type_index: self.state,
                        field_index: 2,
                    },
                ],
            );
            if !acquire {
                emit(
                    &mut f,
                    &[
                        LocalGet(1),
                        self.cast(),
                        self.get(2),
                        I32Eqz,
                        LocalGet(1),
                        self.cast(),
                        self.get(1),
                        I32And,
                        If(BlockType::Empty),
                        LocalGet(1),
                        self.cast(),
                        self.get(0),
                        Call(self.wiring.drop),
                    ],
                );
                self.count(&mut f, 1, -1);
                self.count(&mut f, 3, 1);
                f.instruction(&End);
            }
            f.instruction(&End);
            code.function(&f);
        }
    }
}
