//! Where a `^:once` fn clears its captured locals (#660). JVM Clojure clears
//! a once fn's closed-over object local at its last use on each path, outside
//! any loop: a path that never uses it leaves it, and a use inside a loop
//! body is never cleared. The local already holds the value, so a clear only
//! changes what a later call of the closure sees.
use super::super::hir::{BindingId, Expression, Hir, LoopId};
use std::collections::{BTreeSet, HashMap};

/// The capture indices to clear after each HIR node is evaluated, keyed by
/// the node's address in `body`.
pub(super) fn clear_sites(body: &Hir, captures: &HashMap<BindingId, usize>) -> HashMap<usize, Vec<usize>> {
    let mut sites = HashMap::new();
    let mut later = BTreeSet::new();
    // A fn body is its own recur target. It only repeats, as a loop does,
    // when the body recurs to it.
    match &*body.kind {
        Expression::Loop { target, bindings, body: inner } => {
            walk(inner, captures, recurs(inner, *target), &mut later, &mut sites);
            for binding in bindings.iter().rev() { walk(&binding.value, captures, false, &mut later, &mut sites); }
        }
        _ => walk(body, captures, false, &mut later, &mut sites),
    }
    sites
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
    later: &mut BTreeSet<BindingId>, sites: &mut HashMap<usize, Vec<usize>>,
) {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
        let mut used = |id: &BindingId, later: &mut BTreeSet<BindingId>| {
            let Some(&index) = captures.get(id) else { return };
            if !in_loop && !later.contains(id) {
                sites.entry(hir as *const Hir as usize).or_default().push(index);
            }
            later.insert(*id);
        };
        match &*hir.kind {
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
            Expression::DynamicScope { bindings, body, .. }
            | Expression::AsyncDynamicScope { bindings, body, .. } => {
                walk(body, captures, in_loop, later, sites);
                for (_, value) in bindings.iter().rev() { walk(value, captures, in_loop, later, sites); }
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
