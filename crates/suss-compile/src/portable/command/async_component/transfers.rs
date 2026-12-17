//! Internal signatures let typed endpoint operations share the argument and
//! result journals. They do not introduce component imports.
use super::*;
use crate::portable::{
    aot::future_values::{self, Transfer},
    resolve::Environment,
};
use wit_parser::{Param, TypeId};

pub(super) struct Transfers {
    pub bindings: Vec<Global>,
    functions: Vec<(Transfer, wit_parser::Function)>,
    first: u32,
}

impl Transfers {
    pub fn new(
        resolve: &Resolve,
        environment: &Environment,
        ids: &[TypeId],
        export: &wit_parser::Function,
        first: u32,
    ) -> Result<Self, Diagnostic> {
        let mut bindings = vec![];
        let mut functions = vec![];
        if !ids.is_empty() {
            for symbol in [future_values::read_symbol(), future_values::write_symbol()] {
                let cell = environment.resolve(Phase::Runtime, &symbol, 0..0)?;
                bindings.push(cell.global().clone());
            }
        }
        let param = |name: &str, ty| Param {
            name: name.into(),
            ty,
            span: export.span,
        };
        for writer in [false, true] {
            for (i, &id) in ids.iter().enumerate() {
                let op = Transfer {
                    id,
                    writer,
                    previous: i > 0,
                    install: i + 1 == ids.len(),
                };
                let payload = op.payload(resolve);
                let (name, params, result) = if writer {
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
                global: &self.bindings[usize::from(op.writer)],
            })
            .collect()
    }
    pub fn configure(&self, data: &mut [async_data::Plan<'_>]) {
        for (slot, (op, _)) in data[self.first as usize..].iter_mut().zip(&self.functions) {
            slot.transfer = Some(*op);
        }
        // Extra export codecs reuse the first import signature without a journal.
        if self.first == 0 && !self.functions.is_empty() {
            let op = data[0].transfer;
            for slot in &mut data[self.functions.len()..] {
                slot.transfer = op;
            }
        }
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
                if op.writer {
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
