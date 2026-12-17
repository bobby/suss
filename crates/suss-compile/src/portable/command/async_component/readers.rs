//! Adapt a canonical future.read to the existing argument and result journal.
//! These signatures describe internal transfers only. No component imports are added.
use super::*;
use crate::portable::{aot::future_values, resolve::Environment};
use wit_parser::{Param, TypeId};

pub(super) struct Readers {
    pub binding: Option<Global>,
    functions: Vec<wit_parser::Function>,
    pub first: u32,
    types: Vec<TypeId>,
}

impl Readers {
    pub fn new(
        resolve: &Resolve,
        environment: &Environment,
        ids: &[TypeId],
        export: &wit_parser::Function,
        first: u32,
    ) -> Result<Self, Diagnostic> {
        let binding = if ids.is_empty() {
            None
        } else {
            let cell = environment.resolve(Phase::Runtime, &future_values::read_symbol(), 0..0)?;
            Some(cell.global().clone())
        };
        let functions = ids
            .iter()
            .map(|&id| {
                let TypeDefKind::Future(payload) = resolve.types[id].kind else {
                    unreachable!()
                };
                wit_parser::Function {
                    name: "read".into(),
                    kind: FunctionKind::AsyncFreestanding,
                    params: vec![Param {
                        name: "reader".into(),
                        ty: Type::Id(id),
                        span: export.span,
                    }],
                    result: payload,
                    external_id: None,
                    ..export.clone()
                }
            })
            .collect();
        Ok(Self {
            binding,
            functions,
            first,
            types: ids.to_vec(),
        })
    }

    pub fn mappings(&self) -> Vec<ImportMapping<'_>> {
        self.functions
            .iter()
            .map(|function| ImportMapping {
                function,
                global: self.binding.as_ref().unwrap(),
            })
            .collect()
    }

    pub fn configure(&self, data: &mut [async_data::Plan<'_>]) {
        for (index, &id) in self.types.iter().enumerate() {
            data[self.first as usize + index].reader = Some(future_values::Read {
                id,
                previous: index > 0,
                install: index + 1 == self.types.len(),
            });
        }
        // Extra exports reuse the first import frame but create no journal.
        if self.first == 0 && !self.types.is_empty() {
            let reader = data[0].reader;
            for extra in &mut data[self.types.len()..] {
                extra.reader = reader;
            }
        }
    }

    pub fn canonical(
        &self,
        types: &mut super::super::shape::Types<'_>,
        functions: &mut CanonicalFunctionSection,
        base: u32,
        realloc: u32,
    ) -> Result<Vec<u32>, Diagnostic> {
        self.types
            .iter()
            .map(|id| {
                let ty = types.named(*id)?;
                let start = base + functions.len();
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
                Ok(start)
            })
            .collect()
    }
}

// Canonical function aliases expected by the common bridge. Readable handles
// are waitables themselves. The drop and cancel functions are schema-specific.
pub(super) fn aliases(
    index: u32,
    count: u32,
    imported: u32,
    base: u32,
    total: u32,
    read: &[u32],
) -> Vec<(&'static str, ExportKind, u32)> {
    let mut items = Vec::new();
    let journal = if index < count { index } else { 0 };
    let reader = journal
        .checked_sub(imported)
        .and_then(|i| read.get(i as usize).copied());
    if count != 0 {
        items.push(("call", ExportKind::Func, reader.unwrap_or(base + journal)));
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
        let function = match (reader, name) {
            (Some(start), "subtask-drop") => start + 1,
            (Some(start), "cancel") => start + 2,
            _ => base + total + offset as u32,
        };
        items.push((name, ExportKind::Func, function));
    }
    items
}
