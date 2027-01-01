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
    fn is_type(&self, global: &Global) -> bool {
        self.definition_info(global).is_some_and(|info| info.type_fields.is_some())
    }
    /// The type that a class name stands for, as `my_app.shapes.Point` does for
    /// `Point` in `my-app.shapes`.
    pub(crate) fn type_of_class(&self, phase: Phase, class: &str) -> Option<&Global> {
        let (package, name) = class.rsplit_once('.').filter(|(package, name)| !package.is_empty() && !name.is_empty())?;
        // A printed name has its special characters replaced, so several names
        // can match. One that is the same comes first.
        self.definitions.iter()
            .filter(|((found, namespace), _)| *found == phase && super::super::hir::class_package(namespace) == package)
            .flat_map(|((_, namespace), definitions)| definitions.keys().map(move |global| (**namespace == *package, global)))
            .filter(|(_, global)| (global.name() == name || name.contains('_')
                && super::super::hir::munge_class_part(global.name()) == name) && self.is_type(global))
            .max_by_key(|(same, global)| (*same, global.name() == name))
            .map(|(_, global)| global)
    }
    /// The class name that syntax quote gives a type of this name, as in
    /// Clojure. Code in any namespace can use it.
    pub(crate) fn quoted_class(&self, phase: Phase, namespace: &str, symbol: &Symbol) -> Option<String> {
        let (owner, name) = if let Some((owner, name)) = self.runtime_meaning(namespace, &symbol.name) {
            self.meanings(namespace)?.types.contains(&symbol.name).then_some((owner, name))?
        } else {
            let binding = self.resolve(phase, symbol, 0..0).ok()?;
            self.is_type(binding.global()).then(|| (binding.global().namespace().to_owned(), binding.global().name().to_owned()))?
        };
        (owner != "suss.core").then(|| format!("{}.{name}", super::super::hir::class_package(&owner)))
    }
    pub(crate) fn track_definitions(&mut self) { self.defined = Some(Vec::new()); }
    pub(crate) fn take_definitions(&mut self) -> Option<Vec<Global>> { self.defined.as_mut().map(std::mem::take) }
    pub(crate) fn untrack_definitions(&mut self) { self.defined = None; }
    /// Give names in `namespace` the meaning that Runtime code gives them,
    /// for source that this environment compiles for a macro. `missing` are its
    /// own definitions that this phase hasn't got, and `later` those that
    /// follow the source. Returns the work that this took.
    pub(crate) fn follow_runtime(&mut self, phase: Phase, namespace: &str, runtime: &Self,
        missing: BTreeSet<String>, later: BTreeSet<String>) -> u64 {
        let mut changed = false;
        let mut meanings = Meanings { namespace: namespace.to_owned(), missing, later, ..Default::default() };
        if let (Some(source), Some(scope)) = (runtime.scopes.get(&(Phase::Runtime, namespace.to_owned())), self.scopes.get_mut(&(phase, namespace.to_owned()))) {
            // A definition or another import replaced what this phase imported.
            let same = |global: &Global, target: &(String, String)| *global.namespace == *target.0 && *global.name == *target.1;
            let replaced: Vec<_> = scope.refers.iter().map(|(name, global)| (name, (global.namespace().to_owned(), global.name().to_owned())))
                .chain(scope.macro_refers.iter().map(|(name, target)| (name, target.clone())))
                .filter(|(name, target)| match (source.refers.get(*name), source.macro_refers.get(*name)) {
                    (None, None) => !meanings.later.contains(*name)
                        && runtime.has_binding(Phase::Runtime, namespace, name),
                    (global, other) => !global.is_some_and(|global| same(global, target)) && other != Some(target),
                }).map(|(name, _)| name.clone()).collect();
            for name in &replaced { scope.unrefer(name); }
            changed = !replaced.is_empty();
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
        let is_type = |owner: &str, name: &str| runtime.is_type(&Global { phase: Phase::Runtime, namespace: owner.into(), name: name.into() });
        meanings.types = meanings.missing.iter().filter(|name| is_type(namespace, name))
            .chain(meanings.refers.iter().filter(|(_, (owner, name))| is_type(owner, name)).map(|(name, _)| name)).cloned().collect();
        let work = [meanings.missing.len(), meanings.later.len(), meanings.refers.len(), meanings.aliases.len(), 1].iter().sum::<usize>() as u64;
        if changed { self.source_changed(); }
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
    /// A definition that failed can have left it without a value.
    pub(super) fn owns(&self, own: &Global) -> bool {
        self.bindings.contains_key(own) && !self.meanings(&own.namespace)
            .is_some_and(|meanings| meanings.later.contains(&*own.name) || meanings.missing.contains(&*own.name))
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
                _ => match self.type_of_class(phase, &symbol.name) {
                    Some(class) => (class.namespace().to_owned(), class.name().to_owned()),
                    None => (namespace.to_owned(), symbol.name.clone()),
                },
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
    /// Which of these names are types.
    types: BTreeSet<String>,
}
