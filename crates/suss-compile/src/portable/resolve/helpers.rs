//! What compiling a macro's helpers needs to know of its namespace.
use super::*;

pub(super) fn unresolved_prefix(phase: Phase) -> String { format!("Unresolved {phase:?} name ") }
/// The name in an error that `Environment::resolve` reported.
pub(crate) fn unresolved_name(phase: Phase, message: &str) -> Option<Symbol> {
    let name = message.strip_prefix(&unresolved_prefix(phase))?;
    let name = name.split(". ").next()?;
    Some(match name.split_once('/').filter(|(namespace, _)| !namespace.is_empty()) {
        Some((namespace, name)) => Symbol::namespaced(namespace, name),
        None => Symbol::new(name),
    })
}
impl Environment {
    pub(crate) fn track_definitions(&mut self) { self.defined = Some(Vec::new()); }
    pub(crate) fn take_definitions(&mut self) -> Option<Vec<Global>> { self.defined.as_mut().map(std::mem::take) }
    pub(crate) fn untrack_definitions(&mut self) { self.defined = None; }
    /// Report these names as unresolved in `namespace` instead of finding
    /// core's, unless the namespace has them itself.
    pub(crate) fn reserve_names(&mut self, namespace: &str, names: BTreeSet<String>) {
        self.reserved = (!names.is_empty()).then(|| std::sync::Arc::new((namespace.to_owned(), names)));
    }
    pub(crate) fn release_names(&mut self) { self.reserved = None; }
    pub(super) fn is_reserved(&self, own: &Global) -> bool {
        self.reserved.as_ref().is_some_and(|reserved| *reserved.0 == *own.namespace && reserved.1.contains(&*own.name))
    }
    pub(crate) fn referred_names(&self, phase: Phase, namespace: &str) -> impl Iterator<Item = &str> {
        self.scopes.get(&(phase, namespace.to_owned())).into_iter().flat_map(|scope| scope.refers.keys().map(String::as_str))
    }
    pub(crate) fn refers_to(&self, phase: Phase, namespace: &str, name: &str) -> bool {
        self.scopes.get(&(phase, namespace.to_owned())).is_some_and(|scope| scope.refers.contains_key(name))
    }
    /// The namespace and name that `symbol` has in the code of `namespace`.
    pub(crate) fn meaning(&self, phase: Phase, namespace: &str, symbol: &Symbol) -> Option<(String, String)> {
        let scope = self.scopes.get(&(phase, namespace.to_owned()))?;
        Some(match &symbol.namespace {
            Some(owner) => (symbol_namespace(scope.aliases.get(owner).or_else(|| scope.macro_aliases.get(owner)), owner).to_owned(), symbol.name.clone()),
            None => match (scope.refers.get(&symbol.name), scope.macro_refers.get(&symbol.name)) {
                (Some(global), _) => (global.namespace().to_owned(), global.name().to_owned()),
                (None, Some((owner, name))) => (owner.clone(), name.clone()),
                _ => (namespace.to_owned(), symbol.name.clone()),
            },
        })
    }
}
