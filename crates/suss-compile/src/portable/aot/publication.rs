//! A discarded top-level def still constructs a Var, including a hidden
//! defonce guard and metadata calls. Decide whether the compiler-owned
//! publication is observable *before* those operations become effect roots.
//! Never revisit the reader, analyzer, or macro expander.
use super::{Diagnostic, PreparedFragment};
use crate::portable::{
    hir::{self, Expression, Hir},
    ir,
    resolve::Environment,
};
use std::collections::BTreeSet;
use suss_reader::forms::{Form, Kind};

fn data(form: &Form) -> bool {
    match &form.kind {
        Kind::Nil
        | Kind::Bool(_)
        | Kind::Number(_)
        | Kind::Long(_)
        | Kind::String(_)
        | Kind::Keyword(_) => true,
        Kind::List(items) if items.len() == 2 => matches!(&items[0].kind,
            Kind::Symbol(s) if s.namespace.is_none() && s.name=="quote"),
        _ => false,
    }
}

// Only descend through top-level sequences. Results in let bindings,
// nested defs, conditionals and user function bodies can escape.
fn discard(hir: &mut Hir, required: &BTreeSet<String>) -> Result<bool, Diagnostic> {
    match hir.kind_mut() {
        Expression::Do(items) => {
            let mut changed = false;
            for item in items {
                changed |=
                    stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || discard(item, required))?;
            }
            Ok(changed)
        }
        // A protocol publishes its wrapper Vars in the discarded body.
        // Always keep the key and dispatcher initializers for IR analysis.
        Expression::Let { bindings, body }
            if bindings.iter().any(|binding| {
                matches!(
                    &*binding.value.kind,
                    Expression::Nominal {
                        operation: hir::Nominal::Protocol,
                        ..
                    }
                )
            }) =>
        {
            stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || discard(body, required))
        }
        // A type declaration evaluates its class in a local, publishes
        // the class and constructor, then returns that local. Its method
        // bodies and the binding initializer are never discarded here.
        Expression::Let { bindings, body }
            if bindings.len() == 1
                && matches!(
                    &*body.kind, Expression::Do(items) if matches!(
                        items.last().map(|item| &*item.kind),
                        Some(Expression::Local(id)) if *id==bindings[0].id
                    )
                ) =>
        {
            stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || discard(body, required))
        }
        Expression::Definition {
            result,
            global,
            once: false,
            initializer: Some(_),
            name_metadata,
            name_span,
            ..
        } if result.is_some() && !required.contains(&global.import_name()) => {
            // Extra retention modules deliberately expose the entry's
            // export catalog. Derive their private identity directly.
            let hidden = Environment::var_identity(global);
            if required.contains(&hidden.import_name()) {
                return Ok(false);
            }
            let name = Form {
                kind: Kind::Nil,
                span: name_span.clone(),
                metadata: name_metadata.clone(),
            };
            if !hir::reader_metadata_pairs(&name)?.iter().all(data) {
                return Ok(false);
            }
            *result = None;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn select(
    sources: &mut [PreparedFragment],
    roots: &ir::world::Roots,
) -> Result<(), Diagnostic> {
    let mut candidates = Vec::new();
    for (index, source) in sources.iter_mut().enumerate() {
        let Some(unit) = &mut source.pending else {
            continue;
        };
        let mut hir = unit.hir.clone();
        if discard(&mut hir, &roots.cells)? {
            candidates.push((index, unit.lower_again(&hir)?));
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    // Resolve reachability without the candidate publication groups. Any
    // surviving reference to a cell (including an explicit #'var) restores
    // all its ordered publications. Removed groups contain only literal
    // metadata and the compiler's private Var machinery.
    let mut saved = Vec::new();
    for (i, trial) in candidates {
        let unit = sources[i].pending.as_mut().unwrap();
        saved.push((i, std::mem::replace(&mut unit.function, trial)));
    }
    let mut trial = sources
        .iter()
        .filter_map(|s| s.pending.as_ref().map(|u| u.function.clone()))
        .collect::<Vec<_>>();
    let mut functions = trial.iter_mut().collect::<Vec<_>>();
    ir::world::retain_sources(&mut functions, roots, None)?;
    let mut required = roots.cells.clone();
    for f in &trial {
        ir::world::referenced_cells(f, &mut required);
    }
    for (i, original) in saved {
        let source = &mut sources[i];
        let unit = source.pending.as_mut().unwrap();
        let mut hir = unit.hir.clone();
        unit.function = if discard(&mut hir, &required)? {
            unit.lower_again(&hir)?
        } else {
            original
        };
    }
    Ok(())
}
