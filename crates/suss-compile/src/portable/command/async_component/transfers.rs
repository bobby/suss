//! Internal signatures let typed endpoint operations share the argument and
//! result journals. They do not introduce component imports.
use super::*;
use crate::portable::{
    aot::endpoints::{self, Transfer},
    resolve::Environment,
};
use wit_parser::{Param, TypeDefKind, TypeId};

pub(super) struct Transfers {
    pub bindings: Vec<Global>,
    functions: Vec<(Transfer, wit_parser::Function)>,
    first: u32,
}

impl Transfers {
    pub fn new(
        types: &mut std::borrow::Cow<'_, Resolve>,
        environment: &Environment,
        schemas: Option<&endpoints::Schemas>,
        export: &wit_parser::Function,
        first: u32,
    ) -> Result<Self, Diagnostic> {
        let mut bindings = vec![];
        let mut functions = vec![];
        let futures = schemas.map_or(&[][..], |s| s.futures());
        let streams = schemas.map_or(&[][..], |s| s.streams());
        let param = |name: &str, ty| Param {
            name: name.into(),
            ty,
            span: export.span,
        };
        // Writer journals form the suffix that can drain after task.return.
        for (symbol, ids, stream, writer) in [
            (endpoints::read_symbol(), futures, false, false),
            (endpoints::stream_read_symbol(), streams, true, false),
            (endpoints::write_symbol(), futures, false, true),
            (endpoints::stream_write_symbol(), streams, true, true),
        ] {
            if ids.is_empty() {
                continue;
            }
            let binding = bindings.len();
            bindings.push(
                environment
                    .resolve(Phase::Runtime, &symbol, 0..0)?
                    .global()
                    .clone(),
            );
            for (i, &id) in ids.iter().enumerate() {
                let op = Transfer {
                    id,
                    writer,
                    binding,
                    stream,
                    previous: i > 0,
                    install: i + 1 == ids.len(),
                };
                let payload = op.payload(types);
                let (name, params, result) = if stream && writer {
                    let items = chunk(types.to_mut(), id, payload);
                    (
                        "write",
                        vec![param("selector", Type::U32), param("items", items)],
                        Some(Type::Id(id)),
                    )
                } else if stream {
                    let result = read_result(types.to_mut(), id, payload);
                    (
                        "read",
                        vec![param("reader", Type::Id(id)), param("limit", Type::U32)],
                        Some(result),
                    )
                } else if writer {
                    // The selector projects to a private word reserved for the
                    // writable handle. Unit has no canonical payload bytes.
                    let ty = payload.unwrap_or(Type::U32);
                    (
                        "write",
                        vec![
                            param("selector", Type::U32),
                            param("value", ty),
                            param("fallback", ty),
                        ],
                        Some(Type::Id(id)),
                    )
                } else {
                    ("read", vec![param("reader", Type::Id(id))], payload)
                };
                functions.push((
                    op,
                    wit_parser::Function {
                        name: name.into(),
                        kind: FunctionKind::AsyncFreestanding,
                        params,
                        result,
                        external_id: None,
                        ..export.clone()
                    },
                ));
            }
        }
        Ok(Self {
            bindings,
            functions,
            first,
        })
    }
    pub fn mappings(&self) -> Vec<ImportMapping<'_>> {
        self.functions
            .iter()
            .map(|(op, function)| ImportMapping {
                function,
                global: &self.bindings[op.binding],
            })
            .collect()
    }
    pub fn configure(&self, data: &mut [async_data::Plan<'_>]) -> Result<(), Diagnostic> {
        for (slot, (op, _)) in data[self.first as usize..].iter_mut().zip(&self.functions) {
            slot.configure_transfer(*op)?;
        }
        // Extra export codecs reuse the first import signature without a journal.
        if self.first == 0 && !self.functions.is_empty() {
            let op = data[0].transfer;
            for slot in &mut data[self.functions.len()..] {
                slot.configure_transfer(op.unwrap())?;
            }
        }
        Ok(())
    }
    pub fn canonical(
        &self,
        types: &mut super::super::shape::Types<'_>,
        functions: &mut CanonicalFunctionSection,
        base: u32,
        realloc: u32,
    ) -> Result<Vec<Intrinsics>, Diagnostic> {
        self.functions
            .iter()
            .map(|(op, _)| {
                let ty = types.named(op.id)?;
                let start = base + functions.len();
                if op.stream && op.writer {
                    functions
                        .stream_write(
                            ty,
                            [
                                CanonicalOption::Async,
                                CanonicalOption::Memory(0),
                                CanonicalOption::UTF16,
                            ],
                        )
                        .stream_drop_writable(ty)
                        .stream_cancel_write(ty, true)
                        .stream_new(ty);
                } else if op.stream {
                    functions
                        .stream_read(
                            ty,
                            [
                                CanonicalOption::Async,
                                CanonicalOption::Memory(0),
                                CanonicalOption::Realloc(realloc),
                                CanonicalOption::UTF16,
                            ],
                        )
                        .stream_drop_readable(ty)
                        .stream_cancel_read(ty, true);
                } else if op.writer {
                    functions
                        .future_write(
                            ty,
                            [
                                CanonicalOption::Async,
                                CanonicalOption::Memory(0),
                                CanonicalOption::UTF16,
                            ],
                        )
                        .future_drop_writable(ty)
                        .future_cancel_write(ty, true)
                        .future_new(ty);
                } else {
                    functions
                        .future_read(
                            ty,
                            [
                                CanonicalOption::Async,
                                CanonicalOption::Memory(0),
                                CanonicalOption::Realloc(realloc),
                                CanonicalOption::UTF16,
                            ],
                        )
                        .future_drop_readable(ty)
                        .future_cancel_read(ty, true);
                }
                Ok(Intrinsics {
                    start,
                    writer: op.writer,
                })
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Intrinsics {
    start: u32,
    writer: bool,
}

/// The generated bridges expect a single set of canonical import names.
pub(super) fn aliases(
    index: u32,
    count: u32,
    imported: u32,
    base: u32,
    total: u32,
    transfers: &[Intrinsics],
) -> Vec<(&'static str, ExportKind, u32)> {
    let mut items = Vec::new();
    let journal = if index < count { index } else { 0 };
    let op = journal
        .checked_sub(imported)
        .and_then(|i| transfers.get(i as usize).copied());
    if count != 0 {
        items.push((
            "call",
            ExportKind::Func,
            op.map_or(base + journal, |v| v.start),
        ));
    }
    if let Some(v) = op.filter(|v| v.writer) {
        items.push(("new", ExportKind::Func, v.start + 3));
    }
    for (offset, name) in [
        "context",
        "join",
        "subtask-drop",
        "cancel",
        "set-new",
        "set-drop",
        "context-set",
    ]
    .into_iter()
    .enumerate()
    {
        let function = match (op, name) {
            (Some(v), "subtask-drop") => v.start + 1,
            (Some(v), "cancel") => v.start + 2,
            _ => base + total + offset as u32,
        };
        items.push((name, ExportKind::Func, function));
    }
    items
}

// Only the private codec sees this result. Its list and optional continuation
// use the same recursive cleanup as data returned by an ordinary async import.
fn private_type(resolve: &mut Resolve, id: TypeId, kind: TypeDefKind) -> Type {
    let mut ty = resolve.types[id].clone();
    ty.kind = kind;
    ty.name = None;
    ty.owner = wit_parser::TypeOwner::None;
    Type::Id(resolve.types.alloc(ty))
}

fn chunk(resolve: &mut Resolve, id: TypeId, payload: Option<Type>) -> Type {
    payload.map_or(Type::U32, |ty| {
        private_type(resolve, id, TypeDefKind::List(ty))
    })
}

fn read_result(resolve: &mut Resolve, id: TypeId, payload: Option<Type>) -> Type {
    let values = chunk(resolve, id, payload);
    let next = private_type(resolve, id, TypeDefKind::Option(Type::Id(id)));
    private_type(
        resolve,
        id,
        TypeDefKind::Tuple(wit_parser::Tuple {
            types: vec![values, next],
        }),
    )
}
