//! Where a `^:once` fn clears its captured locals (#660). JVM Clojure clears
//! a once fn's closed-over object local at its last use on each path, outside
//! any loop: a path that never uses it leaves it, and a use inside a loop
//! body is never cleared. The local already holds the value, so a clear only
//! changes what a later call of the closure sees.
use super::super::hir::{BindingId, Expression, Hir, LoopId};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use super::super::AnalysisContext;

#[derive(Default)]
pub(super) struct Plan {
    pub after: HashMap<usize, Vec<usize>>,
    pub before: HashMap<usize, Vec<usize>>,
    // Compiler-created closures implementing a return-position try or
    // binding share the once fn's ownership of the underlying capture.
    pub regions: BTreeSet<usize>,
    pub shared: BTreeMap<usize, BindingId>,
}

fn region(hir: &Hir, captures: &HashMap<BindingId, usize>, later: &mut BTreeSet<BindingId>, plan: &mut Plan) {
    if let Expression::Function { body, captures: free, .. } = &*hir.kind {
        plan.regions.insert(hir as *const Hir as usize);
        for id in free {
            if let Some(index) = captures.get(id) {
                plan.shared.insert(*index, *id);
            }
        }
        walk(body, captures, false, later, plan);
    }
}

fn context(hir: &Hir) -> Option<AnalysisContext> {
    hir.source.as_ref().map(|source| source.context)
}


/// The capture indices to clear after each HIR node is evaluated, keyed by
/// the node's address in `body`.
pub(super) fn clear_sites(body: &Hir, captures: &HashMap<BindingId, usize>, sites: &mut Plan) {
    let mut later = BTreeSet::new();
    // A fn body is its own recur target. It only repeats, as a loop does,
    // when the body recurs to it.
    match &*body.kind {
        Expression::Loop { target, bindings, body: inner } => {
            walk(inner, captures, recurs(inner, *target), &mut later, sites);
            for binding in bindings.iter().rev() { walk(&binding.value, captures, false, &mut later, sites); }
        }
        _ => walk(body, captures, false, &mut later, sites),
    }
}

/// Whether `hir` recurs to `target`, outside any nested fn.
fn recurs(hir: &Hir, target: LoopId) -> bool {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || match &*hir.kind {
        Expression::Recur { target: to, arguments } => *to == target || arguments.iter().any(|item| recurs(item, target)),
        Expression::If { condition, consequent, alternative } =>
            [condition, consequent, alternative].iter().any(|item| recurs(item, target)),
        Expression::Loop { bindings, body, .. } | Expression::Let { bindings, body } =>
            bindings.iter().any(|binding| recurs(&binding.value, target)) || recurs(body, target),
        Expression::LetFn { body, .. } => recurs(body, target),
        Expression::Do(items)
        | Expression::Arithmetic { arguments: items, .. }
        | Expression::Bitwise { arguments: items, .. }
        | Expression::Comparison { arguments: items, .. }
        | Expression::Array { arguments: items, .. }
        | Expression::Nominal { arguments: items, .. } => items.iter().any(|item| recurs(item, target)),
        Expression::Call { callee, arguments } => recurs(callee, target) || arguments.iter().any(|item| recurs(item, target)),
        Expression::Throw(value) | Expression::NilTest(value) | Expression::Await { value } => recurs(value, target),
        _ => false,
    })
}

/// Visit `hir` backwards in evaluation order. `later` holds the captures used
/// after it on some path; a use not in `later` is a last use.
fn walk(
    hir: &Hir, captures: &HashMap<BindingId, usize>, in_loop: bool,
    later: &mut BTreeSet<BindingId>, sites: &mut Plan,
) {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
        let mut used = |id: &BindingId, later: &mut BTreeSet<BindingId>| {
            let Some(&index) = captures.get(id) else { return };
            if !in_loop && !later.contains(id) {
                sites.after.entry(hir as *const Hir as usize).or_default().push(index);
            }
            later.insert(*id);
        };
        match &*hir.kind {
            // The analyzer counts the use, but a discarded bare local
            // emits no JVM load and therefore no field clear.
            Expression::Local(id) if context(hir) == Some(AnalysisContext::Statement) => {
                if captures.contains_key(id) { later.insert(*id); }
            }
            Expression::Local(id) => used(id, later),
            // A nested closure, future or try region reads its captures when made.
            Expression::Function { captures: inner, .. }
            | Expression::GeneralFunction { captures: inner, .. }
            | Expression::Future { captures: inner, .. } => {
                for id in inner.iter().rev() { used(id, later); }
            }
            Expression::If { condition, consequent, alternative } => {
                let mut taken = later.clone();
                walk(consequent, captures, in_loop, &mut taken, sites);
                walk(alternative, captures, in_loop, later, sites);
                later.extend(taken);
                walk(condition, captures, in_loop, later, sites);
            }
            Expression::Loop { bindings, body, .. }
                if !in_loop && context(hir) == Some(AnalysisContext::Expression) => {
                // The JVM lifts this entire expression into a closure. Its
                // captures are read when entering, even if the loop throws.
                let mut free = BTreeSet::new();
                walk(body, captures, true, &mut free, sites);
                for binding in bindings.iter().rev() {
                    walk(&binding.value, captures, true, &mut free, sites);
                }
                for id in free {
                    if later.insert(id) {
                        sites.before.entry(hir as *const Hir as usize).or_default().push(captures[&id]);
                    }
                }
            }
            Expression::Loop { bindings, body, .. } => {
                walk(body, captures, true, later, sites);
                for binding in bindings.iter().rev() { walk(&binding.value, captures, in_loop, later, sites); }
            }
            Expression::Let { bindings, body } => {
                walk(body, captures, in_loop, later, sites);
                for binding in bindings.iter().rev() { walk(&binding.value, captures, in_loop, later, sites); }
            }
            Expression::LetFn { bindings, body } => {
                walk(body, captures, in_loop, later, sites);
                for binding in bindings.iter().rev() { walk(&binding.value, captures, in_loop, later, sites); }
            }
            Expression::AsyncTry { body, handler, cleanup, .. } => {
                if let Some(cleanup) = cleanup { walk(cleanup, captures, in_loop, later, sites); }
                if let Some(handler) = handler {
                    let mut handled = later.clone();
                    walk(handler, captures, in_loop, &mut handled, sites);
                    later.extend(handled);
                }
                walk(body, captures, in_loop, later, sites);
            }
            Expression::DynamicScope { bindings, body, roots: false }
                if !in_loop && context(hir) == Some(AnalysisContext::Return) => {
                region(body, captures, later, sites);
                for (_, value) in bindings.iter().rev() { walk(value, captures, in_loop, later, sites); }
            }
            Expression::DynamicScope { bindings, body, .. }
            | Expression::AsyncDynamicScope { bindings, body, .. } => {
                walk(body, captures, in_loop, later, sites);
                for (_, value) in bindings.iter().rev() { walk(value, captures, in_loop, later, sites); }
            }
            Expression::Try { regions }
                if !in_loop && context(hir) == Some(AnalysisContext::Return) => {
                region(&regions[2], captures, later, sites);
                let mut handled = later.clone();
                region(&regions[1], captures, &mut handled, sites);
                later.extend(handled);
                region(&regions[0], captures, later, sites);
            }
            Expression::Try { regions } => {
                for region in regions.iter().rev() { walk(region, captures, in_loop, later, sites); }
            }
            Expression::Call { callee, arguments } => {
                for argument in arguments.iter().rev() { walk(argument, captures, in_loop, later, sites); }
                walk(callee, captures, in_loop, later, sites);
            }
            Expression::Recur { arguments: items, .. }
            | Expression::Do(items)
            | Expression::Arithmetic { arguments: items, .. }
            | Expression::Bitwise { arguments: items, .. }
            | Expression::Comparison { arguments: items, .. }
            | Expression::Array { arguments: items, .. }
            | Expression::Nominal { arguments: items, .. } => {
                for item in items.iter().rev() { walk(item, captures, in_loop, later, sites); }
            }
            Expression::Throw(value) | Expression::NilTest(value) | Expression::Await { value } =>
                walk(value, captures, in_loop, later, sites),
            Expression::Assign { value, .. } => walk(value, captures, in_loop, later, sites),
            Expression::Definition { initializer: Some(value), .. } => walk(value, captures, in_loop, later, sites),
            _ => {}
        }
    })
}
