//! Lower one typed write using the canonical argument frame. The selector's
//! private word becomes the write handle, the result slot holds the read handle,
//! and the copy flag distinguishes the primary from the terminal transfer.
use super::*;
use Instruction::*;
use wit_parser::{Type, TypeDefKind as Kind, TypeOwner};

fn selector(resolve: &Resolve, ty: Option<Type>) -> String {
    let Some(ty) = ty else { return "void".into() };
    let Type::Id(id) = ty else {
        return match ty {
            Type::ErrorContext => "error-context".into(),
            _ => format!("{ty:?}").to_ascii_lowercase(),
        };
    };
    let def = &resolve.types[id];
    let part = |t| selector(resolve, Some(t));
    let opt = |t| selector(resolve, t);
    match &def.kind {
        Kind::Type(t) => part(*t),
        Kind::List(t) => format!("list<{}>", part(*t)),
        Kind::FixedLengthList(t, n) => format!("list<{},{}>", part(*t), n),
        Kind::Map(k, v) => format!("map<{},{}>", part(*k), part(*v)),
        Kind::Tuple(tuple) => format!(
            "tuple<{}>",
            tuple
                .types
                .iter()
                .copied()
                .map(part)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Kind::Option(t) => format!("option<{}>", part(*t)),
        Kind::Result(r) => format!("result<{},{}>", opt(r.ok), opt(r.err)),
        Kind::Future(t) => format!("future<{}>", opt(*t)),
        Kind::Stream(t) => format!("stream<{}>", opt(*t)),
        Kind::Handle(wit_parser::Handle::Own(id)) => format!("own<{}>", part(Type::Id(*id))),
        _ => {
            let name = def.name.as_deref().expect("WIT named payload");
            if let TypeOwner::Interface(i) = def.owner {
                if let Some(interface) = resolve.id_of(i) {
                    return format!("{interface}#{name}");
                }
                for (_, world) in resolve.worlds.iter() {
                    for (key, item) in world.imports.iter().chain(&world.exports) {
                        if matches!(item,wit_parser::WorldItem::Interface{id,..} if *id==i) {
                            return format!("{}#{name}", resolve.name_world_key(key));
                        }
                    }
                }
            }
            name.into()
        }
    }
}

const MEM: MemArg = MemArg {
    offset: 0,
    align: 2,
    memory_index: 0,
};

impl Plan<'_> {
    pub(super) fn writer(&self) -> bool {
        self.transfer.is_some_and(|op| op.writer)
    }
    pub(super) fn writer_source(&self, records: super::super::RecordNames<'_>) -> Result<String, Diagnostic> {
        let op = self.transfer.unwrap();
        let schemas = &self.resources.as_ref().unwrap().endpoints;
        let resolve = self.registry.resolve;
        let matches = schemas
            .equivalent(op.id)
            .map(|id| {
                let key = selector(
                    resolve,
                    super::super::endpoints::Transfer { id, ..op }.payload(resolve),
                );
                format!("(eq schema \"{key}\")")
            })
            .collect::<std::collections::BTreeSet<_>>();
        let condition = matches
            .into_iter()
            .rev()
            .fold("false".to_owned(), |other, name| {
                format!("(if {name} true {other})")
            });
        let mismatch = if op.previous {
            "nil"
        } else if op.stream {
            "(throw \"Unknown WIT stream payload schema\")"
        } else {
            "(throw \"Unknown WIT future payload schema\")"
        };
        let source = if op.stream {
            self.stream_writer_source()
        } else {
            include_str!("future_writer.sus").to_owned()
        };
        let hooks = source
            .replace("__MATCH__", &condition)
            .replace("__MISS__", mismatch);
        self.registry.source_with(records, &hooks)
    }

    pub(super) fn project_writer(&self, f: &mut Function, index: usize, local: u32) -> bool {
        let hook = self.registry.nodes.len();
        if index == 0 {
            composite::schema_call(f, ROOT, hook, false, local);
            emit(
                f,
                &[
                    LocalTee(local),
                    RefIsNull,
                    If(BlockType::Empty),
                    runtime_abi::sentinel_value(runtime_abi::NIL),
                    Return,
                    End,
                    LocalGet(local),
                ],
            );
        } else if self.writing_stream() {
            composite::schema_call(f, ROOT, hook, true, local);
        } else if self
            .transfer
            .unwrap()
            .payload(self.registry.resolve)
            .is_none()
        {
            composite::schema_call(f, ROOT, hook, true, local);
        } else {
            return false;
        }
        true
    }

    pub(super) fn start_write(&self, code: &mut CodeSection, new: u32) {
        let frame = self.import_frame.as_ref().unwrap();
        let mut f = Function::new([(1, ValType::I64)]);
        pointer(&mut f, 0, frame.result_offset);
        emit(
            &mut f,
            &[
                Call(new),
                LocalTee(1),
                I32WrapI64,
                I32Store(MEM),
                LocalGet(0),
                LocalGet(1),
                I64Const(32),
                I64ShrU,
                I32WrapI64,
                I32Store(MEM),
                LocalGet(0),
                I32Load(MEM),
            ],
        );
        if self.writing_stream() {
            self.first_chunk(&mut f);
        } else {
            pointer(&mut f, 0, frame.parameters.offset(1));
            emit(&mut f, &[Call(HOST), End]);
        }
        code.function(&f);
    }

    pub(super) fn release_write(&self, f: &mut Function, cleanup: u32) {
        let frame = self.import_frame.as_ref().unwrap();
        for index in [1, 2] {
            let node = self.import_params[index];
            if self.registry.contains_owned(node) {
                // A successful transfer consumes only the selected payload.
                // With a dropped reader neither payload has left this instance.
                emit(f, &[LocalGet(1), I32Const(2), I32Ne]);
                pointer(f, 0, frame.copied_offset.unwrap());
                emit(
                    f,
                    &[
                        I32Load(MEM),
                        I32Const((index - 1) as i32),
                        I32Ne,
                        I32Or,
                        If(BlockType::Empty),
                    ],
                );
                pointer(f, 0, frame.parameters.offset(index));
                f.instruction(&Call(cleanup + node as u32));
                f.instruction(&End);
            }
        }
    }

    pub(super) fn visit_arguments(&self, f: &mut Function, args: u32, action: u32) {
        for i in 1..self.import_params.len() {
            emit(
                f,
                &[
                    LocalGet(args),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(i as i32),
                    ArrayGet(runtime_abi::ARGS),
                    Call(action + self.import_params[i] as u32),
                ],
            );
        }
    }

    pub(super) fn writer_exports(
        &self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        exports: &mut ExportSection,
        first: u32,
        shared: &resources::Shared,
        unpin: Option<u32>,
    ) {
        let frame = self.import_frame.as_ref().unwrap();
        let mut declare = |name: &str, params, results| {
            exports.export(name, ExportKind::Func, first + functions.len());
            functions.function(signature(types, params, results));
        };
        declare(
            "writer-pair",
            vec![ValType::I32, VALUE, VALUE],
            vec![VALUE, VALUE],
        );
        let mut f = Function::new([(1, VALUE)]);
        // Retain the exact reader and its state until ownership is transferred
        // or the invocation exits. The public pair contains no raw handles.
        emit(
            &mut f,
            &[
                LocalGet(0),
                Call(first + 4),
                LocalTee(3),
                LocalGet(3),
                I32Const(-1),
                I32Const(1),
                Call(shared.check),
                LocalGet(2),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 3,
                },
                GlobalGet(ROOT),
                I32Const((self.registry.nodes.len() * 2 + 2) as i32),
                RefI31,
                Call(super::super::HELPERS + 6),
                LocalGet(3),
                LocalGet(1),
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 2,
                },
                Call(2),
                End,
            ],
        );
        code.function(&f);
        declare("release-arguments", vec![VALUE], vec![]);
        let mut f = Function::new([(1, VALUE)]);
        if let Some(unpin) = unpin {
            emit(
                &mut f,
                &[
                    LocalGet(0),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(2),
                    ArrayGet(runtime_abi::ARGS),
                    LocalSet(1),
                ],
            );
            self.visit_arguments(&mut f, 1, unpin);
        }
        f.instruction(&End);
        code.function(&f);
        declare("retire-local-reader", vec![VALUE], vec![]);
        let mut f = Function::new([]);
        emit(
            &mut f,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(1),
                ArrayGet(runtime_abi::ARGS),
                RefCastNonNull(HeapType::Concrete(shared.types.state)),
                StructGet {
                    struct_type_index: shared.types.state,
                    field_index: resources::STATUS,
                },
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                I32Const(0),
                ArrayGet(runtime_abi::ARGS),
                Call(shared.close),
                End,
                End,
            ],
        );
        code.function(&f);
        if self.writing_stream() {
            self.write_receipt(types, functions, code, exports, first);
            return;
        }
        declare("write-terminal", vec![ValType::I32], vec![ValType::I32]);
        let mut f = Function::new([]);
        pointer(&mut f, 0, frame.copied_offset.unwrap());
        emit(
            &mut f,
            &[I32Const(1), I32Store(MEM), LocalGet(0), I32Load(MEM)],
        );
        pointer(&mut f, 0, frame.parameters.offset(2));
        emit(&mut f, &[Call(HOST), End]);
        code.function(&f);
        declare("write-outcome", vec![ValType::I32], vec![VALUE]);
        let mut f = Function::new([]);
        // Translate from journal status back to the canonical write code.
        emit(
            &mut f,
            &[
                GlobalGet(ROOT),
                I32Const((self.registry.nodes.len() * 2 + 3) as i32),
                RefI31,
                Call(super::super::HELPERS + 6),
                LocalGet(0),
                I32Const(2),
                I32Sub,
                RefI31,
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 1,
                },
                Call(2),
                End,
            ],
        );
        code.function(&f);
    }
}
