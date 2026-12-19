//! Closure capture and once-function ownership across compiler regions.
use super::*;
use std::rc::Rc;

pub(super) fn plan<'a>(
    bodies: impl IntoIterator<Item = &'a Hir>, captures: &[BindingId],
    once: Option<&super::super::hir::Once>,
) -> Rc<once::Plan> {
    let mut plan = once::Plan::default();
    if let Some(once) = once {
        let clearable = captures.iter().enumerate()
            .filter(|(_, id)| !once.kept.contains(id))
            .map(|(index, id)| (*id, index)).collect();
        for body in bodies {
            once::clear_sites(body, &clearable, &mut plan);
        }
    }
    Rc::new(plan)
}

impl Lowerer<'_> {
    // Each region runs via a separate Wasm closure. Share a single
    // private slot only for captures that cross that boundary. Ordinary
    // nested functions still receive the value at creation time.
    pub(super) fn capture_value(&mut self, hir: &Hir, id: BindingId, value: ValueId, plan: &Rc<once::Plan>) -> Result<ValueId, Diagnostic> {
        if Rc::ptr_eq(&self.clear_sites, plan) {
            return Ok(self.shared_cells.get(&id).copied().unwrap_or(value));
        }
        if plan.shared.values().any(|shared| *shared == id) {
            self.emit(Operation::Array { operation: ArrayOperation::Objects, arguments: vec![value] },
                Type::Value, hir.span.clone())
        } else {
            Ok(value)
        }
    }

    pub(super) fn read_shared(&mut self, hir: &Hir) -> Result<(), Diagnostic> {
        let plan = self.clear_sites.clone();
        for &id in plan.shared.values() {
            let Some(&cell) = self.bindings.get(&id) else { continue };
            let zero = self.literal(Literal::Long(0), hir.span.clone())?;
            let value = self.emit(Operation::Array { operation: ArrayOperation::Get, arguments: vec![cell, zero] },
                Type::Value, hir.span.clone())?;
            self.shared_cells.insert(id, cell);
            self.bindings.insert(id, value);
        }
        Ok(())
    }

    pub(super) fn clear_captures(&mut self, hir: &Hir, indices: Vec<usize>) -> Result<(), Diagnostic> {
        for index in indices {
            if let Some(id) = self.clear_sites.shared.get(&index) {
                let cell = self.shared_cells[id];
                let zero = self.literal(Literal::Long(0), hir.span.clone())?;
                let nil = self.literal(Literal::Nil, hir.span.clone())?;
                self.emit(Operation::Array { operation: ArrayOperation::Set, arguments: vec![cell, zero, nil] },
                    Type::Value, hir.span.clone())?;
            } else {
                self.emit(Operation::ClearCapture { index }, Type::Nil, hir.span.clone())?;
            }
        }
        Ok(())
    }

    pub(super) fn closure(
        &mut self, hir: &Hir, parameters: &[super::super::hir::Parameter],
        captures: &[BindingId], body: &Hir, once: Option<&super::super::hir::Once>, pool: LiteralPool,
    ) -> Result<ValueId, Diagnostic> {
        self.charge(captures.len().saturating_mul(2), &hir.span)?;
        let plan = if self.clear_sites.regions.contains(&(hir as *const Hir as usize)) {
            self.clear_sites.clone()
        } else {
            plan([body], captures, once)
        };
        let mut captured = Vec::new();
        let mut capture_types = Vec::new();
        let mut inner_parameters = Vec::with_capacity(captures.len() + parameters.len());
        for id in captures {
            let value = self.recursive.get(id).map(|(group, _)| *group).or_else(|| self.bindings.get(id).copied()).ok_or_else(|| Diagnostic {
                span: hir.span.clone(),
                message: "Undefined HIR capture".into(),
            })?;
            // A capture a once fn clears may later be nil (#660).
            let ty = if once.is_some_and(|once| !once.kept.contains(id)) { Type::Value }
                else { self.function.values[value.0].ty };
            captured.push(self.capture_value(hir, *id, value, &plan)?);
            capture_types.push(ty);
            inner_parameters.push((*id, ty, hir.span.clone()));
        }
        for parameter in parameters {
            inner_parameters.push((parameter.id, Type::Value, parameter.span.clone()));
        }
        let inherited = matches!(pool, LiteralPool::EnclosingFunction)
            .then(|| std::mem::take(&mut self.symbolic_number_sites));
        let mut inner = Lowerer::new(body.span.clone(), &mut *self.meter)?;
        if let Some(sites) = inherited { inner.symbolic_number_sites = sites; }
        inner.clear_sites = plan;
        for (id, ty, span) in inner_parameters {
            inner.parameter(id, ty, span)?;
            if let Some((_, slot)) = self.recursive.get(&id) {
                inner.recursive.insert(id, (inner.bindings[&id], *slot));
            }
        }
        inner.read_shared(hir)?;
        let (function, sites) = inner.finish_with_sites(body)?;
        if matches!(pool, LiteralPool::EnclosingFunction) {
            self.symbolic_number_sites = sites;
        }
        let display_name = self.display_name(hir)?;
        let primitive = super::super::primitive::signature(parameters, body, &mut *self.meter)?;
        self.emit(
            Operation::MakeClosure {
                body: Box::new(ClosureBody {
                    display_name,
                    arity_name: super::super::function_names::arity_name(hir),
                    variadic: false,
                    capture_types,
                    arity: parameters.len(),
                    primitive,
                    function,
                    once: once.is_some(),
                }),
                captures: captured,
            },
            Type::Closure(parameters.len()),
            hir.span.clone(),
        )
    }
}
