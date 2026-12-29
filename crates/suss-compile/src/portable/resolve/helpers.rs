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
    /// Give names in `namespace` the meaning that Runtime code gives them,
    /// for source that this environment compiles for a macro. `missing` are its
    /// own definitions that this phase hasn't got, and `later` those that
    /// follow the source. Returns the work that this took.
    pub(crate) fn follow_runtime(&mut self, phase: Phase, namespace: &str, runtime: &Self,
        missing: BTreeSet<String>, later: BTreeSet<String>) -> u64 {
        let mut meanings = Meanings { namespace: namespace.to_owned(), missing, later, ..Default::default() };
        if let (Some(source), Some(scope)) = (runtime.scopes.get(&(Phase::Runtime, namespace.to_owned())), self.scopes.get(&(phase, namespace.to_owned()))) {
            let targets = source.refers.iter().map(|(name, global)| (name, (global.namespace().to_owned(), global.name().to_owned())))
                .chain(source.macro_refers.iter().map(|(name, target)| (name, target.clone())));
            for (name, target) in targets {
                if scope.refers.contains_key(name) || scope.macro_refers.contains_key(name) { continue; }
                meanings.refers.insert(name.clone(), target);
            }
            for (alias, target) in source.aliases.iter().chain(&source.macro_aliases) {
                if !scope.aliases.contains_key(alias) { meanings.aliases.insert(alias.clone(), target.clone()); }
            }
        }
        let work = [meanings.missing.len(), meanings.later.len(), meanings.refers.len(), meanings.aliases.len(), 1].iter().sum::<usize>() as u64;
        self.meanings = Some(std::sync::Arc::new(meanings));
        work
    }
    pub(crate) fn release_names(&mut self) { self.meanings = None; }
    fn meanings(&self, namespace: &str) -> Option<&Meanings> {
        self.meanings.as_deref().filter(|meanings| meanings.namespace == namespace)
    }
    /// Whether `own` is something else than core's, but not here yet. It is
    /// then unresolved, and the macro's helpers supply it.
    pub(super) fn is_missing(&self, own: &Global) -> bool {
        self.meanings(&own.namespace).is_some_and(|meanings| meanings.missing.contains(&*own.name) || meanings.refers.contains_key(&*own.name))
    }
    /// Whether the namespace has the name where this source is.
    pub(super) fn owns(&self, own: &Global) -> bool {
        self.bindings.contains_key(own) && !self.meanings(&own.namespace).is_some_and(|meanings| meanings.later.contains(&*own.name))
    }
    /// What syntax quote makes of a name that this phase hasn't got.
    pub(crate) fn runtime_meaning(&self, namespace: &str, name: &str) -> Option<(String, String)> {
        let meanings = self.meanings(namespace)?;
        meanings.refers.get(name).cloned()
            .or_else(|| meanings.missing.contains(name).then(|| (namespace.to_owned(), name.to_owned())))
    }
    pub(crate) fn runtime_alias(&self, namespace: &str, alias: &str) -> Option<&str> {
        self.meanings(namespace)?.aliases.get(alias).map(String::as_str)
    }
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
/// See [`Environment::follow_runtime`].
#[derive(Debug, Default)]
pub(super) struct Meanings {
    namespace: String,
    missing: BTreeSet<String>,
    later: BTreeSet<String>,
    refers: BTreeMap<String, (String, String)>,
    aliases: BTreeMap<String, String>,
}
