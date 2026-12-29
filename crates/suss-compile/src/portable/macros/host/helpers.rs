//! Definitions of a macro's own namespace, compiled again for the macro.
//!
//! Macros run in their own session, which has their namespace's imports but
//! not its definitions. Analysis reports each Runtime definition here. When a
//! macro names one, its top-level form is read again from the source and
//! evaluated in the Macro session, with the definitions it needs in turn.
//!
//! Every form has a revision, in the order that Runtime analyzed them. A form
//! sees only definitions with a lower one, as it did in Runtime. Afterwards,
//! what was redefined or extended since then follows in the same order.
//! This module has the record. `replay` evaluates what it says.
mod replay;
use super::*;
use crate::portable::{SourceOrigin, resolve::{Environment, Global, Phase}};
use suss_reader::Symbol;

type Key = (String, String);
/// Forms that change what an earlier definition of the namespace does.
const EXTENSIONS: [&str; 6] = ["defmethod", "extend-type", "extend-protocol", "extend", "prefer-method", "remove-method"];

#[derive(Clone)]
struct Definition {
    revision: u64,
    origin: Arc<SourceOrigin>,
    span: std::ops::Range<usize>,
    /// A multimethod keeps the methods it has when it is defined again.
    multimethod: bool,
    /// It has no value yet, as after `declare`.
    declared: bool,
}
#[derive(Clone)]
struct Extension {
    namespace: String,
    names: Vec<String>,
    /// It changes the global hierarchy.
    hierarchy: bool,
    definition: Definition,
}
struct Ready {
    revision: u64,
    multimethod: bool,
    source: String,
}
/// The revisions that one form gave. It can define several names.
#[derive(Clone, Copy)]
struct Unit {
    first: u64,
    last: u64,
}
/// The form being evaluated.
#[derive(Clone, Copy)]
struct Scope {
    unit: Unit,
    /// It only defines functions, which use most names later.
    deferred: bool,
}
/// Undoes what one rejected input recorded.
#[derive(Default)]
pub(super) struct Journal {
    definitions: Vec<(Key, Vec<Definition>)>,
    extensions: Vec<u64>,
    replaced: Vec<Extension>,
}
#[derive(Default)]
pub(super) struct Helpers {
    /// The versions of each definition, oldest first. Those that no form can
    /// ask for any more are left out.
    definitions: BTreeMap<Key, Vec<Definition>>,
    /// The revision at which a namespace first had a name.
    first: BTreeMap<Key, u64>,
    extensions: Vec<Extension>,
    /// Names the Macro session has, by the revision it evaluated.
    ready: BTreeMap<Key, Ready>,
    /// Extensions the Macro session has.
    applied: BTreeSet<u64>,
    /// Whether something that is ready has changed since.
    changed: bool,
    /// The version of a ready name that can't be used, and why.
    broken: BTreeMap<Key, (u64, String)>,
    /// The extensions that can't be used, and why.
    failed: BTreeMap<u64, String>,
    /// Whether macros use the global hierarchy.
    hierarchy: bool,
    /// The form being evaluated.
    limit: Option<Scope>,
    revision: u64,
    /// The newest text of each file, and of the REPL.
    origins: BTreeMap<Option<std::path::PathBuf>, Arc<SourceOrigin>>,
    parsed: Option<(Arc<SourceOrigin>, Arc<Vec<Form>>)>,
    /// Namespaces that the Macro session loaded whole, by the hash of their text.
    loaded: BTreeMap<String, String>,
    /// Whether that is the text of this origin.
    adopted: Option<(Arc<SourceOrigin>, bool)>,
    /// Names in the source of each macro.
    macros: BTreeMap<Key, std::collections::HashSet<Symbol>>,
    /// What the expansions of the form under analysis extended.
    expanded: Extended,
    /// The last `defmulti` that Runtime expanded.
    multimethod: Option<std::ops::Range<usize>>,
}
#[derive(Default)]
struct Extended {
    names: Vec<String>,
    hierarchy: bool,
}
impl Extended {
    fn is_empty(&self) -> bool { self.names.is_empty() && !self.hierarchy }
    /// Add what a form extends when it runs at the top level.
    fn add(&mut self, form: &Form, namespace: &str) {
        let mut pending = vec![form];
        while let Some(form) = pending.pop() {
            let Kind::List(items) = &form.kind else {
                if let Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) = &form.kind { pending.extend(items); }
                continue;
            };
            let Some(Kind::Symbol(head)) = items.first().map(|head| &head.kind) else { pending.extend(items); continue };
            let name = head.name.as_str();
            if matches!(name, "quote" | "syntax-quote") { continue; }
            if matches!(name, "derive" | "underive") { self.hierarchy = true; continue; }
            if !EXTENSIONS.contains(&name) {
                // A definition's own body runs later, if at all.
                if !name.starts_with("def") { pending.extend(&items[1..]); }
                continue;
            }
            let targets = if name.starts_with("extend") { &items[1..] } else { &items[1..items.len().min(2)] };
            self.names.extend(targets.iter().filter_map(|item| match &item.kind {
                Kind::Symbol(symbol) if symbol.namespace.as_deref().is_none_or(|owner| owner == namespace) => Some(symbol.name.clone()),
                _ => None,
            }));
        }
    }
}
fn head(form: &Form) -> &str {
    let Kind::List(items) = &form.kind else { return "" };
    match items.first().map(|head| &head.kind) { Some(Kind::Symbol(head)) => &head.name, _ => "" }
}
/// Whether a form reads the global hierarchy.
fn uses_hierarchy(names: &std::collections::HashSet<Symbol>) -> bool {
    ["isa?", "parents", "ancestors", "descendants"].iter().any(|name| names.iter().any(|used| used.name == *name))
}
/// Whether an expansion changes how later definitions are recorded: a call of
/// `defmulti`, or a macro that expands to an extension, which its source hides.
pub(super) fn is_extending(form: &Form, expanded: Option<&Form>) -> bool {
    match expanded {
        Some(expanded) => EXTENSIONS.contains(&head(expanded)) || matches!(head(expanded), "derive" | "underive"),
        None => head(form) == "defmulti",
    }
}
/// Names that the evaluation of a form can use. A template's names belong to
/// the code it produces.
fn used_names(form: &Form) -> std::collections::HashSet<Symbol> {
    let mut names = std::collections::HashSet::new();
    let mut pending = vec![(form, false)];
    while let Some((form, quoted)) = pending.pop() {
        match &form.kind {
            Kind::Symbol(symbol) if !quoted => { names.insert(symbol.clone()); }
            Kind::List(items) => {
                let quoted = match head(form) {
                    "quote" if !quoted => continue,
                    "syntax-quote" => true,
                    "unquote" | "unquote-splicing" => false,
                    _ => quoted,
                };
                pending.extend(items.iter().map(|item| (item, quoted)));
            }
            Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => pending.extend(items.iter().map(|item| (item, quoted))),
            _ => {}
        }
    }
    names
}
impl Helpers {
    fn shared_origin(&mut self, origin: &SourceOrigin, journal: Option<&mut Journal>) -> Arc<SourceOrigin> {
        let path = origin.path().map(std::path::Path::to_owned);
        if let Some(shared) = self.origins.get(&path).filter(|shared| shared.same_input(origin)) {
            return shared.clone();
        }
        // A file read again replaces what its earlier text extended.
        if path.is_some() {
            let (replaced, kept) = std::mem::take(&mut self.extensions).into_iter()
                .partition(|extension| extension.definition.origin.path() == origin.path());
            self.extensions = kept;
            if let Some(journal) = journal { journal.replaced.extend::<Vec<_>>(replaced); }
        }
        let shared = Arc::new(origin.clone());
        self.origins.insert(path, shared.clone());
        shared
    }
    fn is_adopted(&mut self, namespace: &str, origin: &Arc<SourceOrigin>) -> bool {
        let Some(hash) = self.loaded.get(namespace).filter(|_| origin.path().is_some()) else { return false };
        if let Some((known, adopted)) = &self.adopted && Arc::ptr_eq(known, origin) { return *adopted; }
        let adopted = *hash == crate::portable::bootstrap::sha256(origin.text().as_bytes());
        self.adopted = Some((origin.clone(), adopted));
        adopted
    }
    fn record(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin, mut journal: Option<&mut Journal>) {
        let mut extended = std::mem::take(&mut self.expanded);
        let head = head(form);
        // The form itself follows what its expansion defined.
        if head == "defmulti" { self.multimethod = None; }
        extended.add(form, namespace);
        if defined.is_empty() && extended.is_empty() { return; }
        self.revision += 1;
        let multimethod = head == "defmulti" || self.multimethod.as_ref()
            .is_some_and(|span| span.start <= form.span.start && form.span.end <= span.end);
        let declared = matches!(&form.kind, Kind::List(items) if head == "declare" || head == "def" && items.len() == 2);
        let definition = Definition {
            revision: self.revision, origin: self.shared_origin(origin, journal.as_deref_mut()), span: form.span.clone(), multimethod, declared,
        };
        let adopted = self.is_adopted(namespace, &definition.origin);
        for global in defined {
            if global.namespace() != namespace { continue; }
            let key = (namespace.to_owned(), global.name().to_owned());
            // These leave an existing value as it is.
            if (multimethod || head == "defonce") && self.definitions.get(&key).is_some_and(|versions| versions.iter()
                .any(|version| if multimethod { version.multimethod } else { !version.declared })) { continue; }
            let versions = self.definitions.entry(key.clone()).or_default();
            if let Some(journal) = &mut journal { journal.definitions.push((key.clone(), versions.clone())); }
            // What failed can work with the new definition.
            if !versions.is_empty() && !self.failed.is_empty() {
                for revision in std::mem::take(&mut self.failed).into_keys() { self.applied.remove(&revision); }
                self.changed = true;
            }
            // A file read again defines everything again.
            versions.retain(|version| version.origin.path().is_none() || version.origin.path() != definition.origin.path()
                || Arc::ptr_eq(&version.origin, &definition.origin));
            versions.push(definition.clone());
            self.first.entry(key.clone()).or_insert(self.revision);
            if self.ready.contains_key(&key) { self.changed = true; }
            else if adopted { self.ready.insert(key, Ready { revision: self.revision, multimethod, source: String::new() }); }
        }
        if !extended.is_empty() {
            let extension = Extension { namespace: namespace.to_owned(), names: extended.names, hierarchy: extended.hierarchy, definition };
            if adopted { self.applied.insert(self.revision); }
            self.changed |= !adopted && self.uses(&extension).is_some();
            if let Some(journal) = journal { journal.extensions.push(self.revision); }
            self.extensions.push(extension);
        }
    }
    /// The Macro session loaded the whole file of `namespace`. Everything in it
    /// is ready, so that later changes follow.
    fn adopt(&mut self, namespace: &str, text: &str) {
        self.loaded.insert(namespace.to_owned(), crate::portable::bootstrap::sha256(text.as_bytes()));
        self.adopted = None;
        self.changed = true;
        let mut found: Option<Arc<SourceOrigin>> = None;
        let mut matches = |origin: &Arc<SourceOrigin>| match &found {
            Some(found) => Arc::ptr_eq(found, origin),
            None if origin.path().is_some() && origin.text() == text => { found = Some(origin.clone()); true }
            None => false,
        };
        for (key, versions) in self.definitions.range((namespace.to_owned(), String::new())..).take_while(|(key, _)| key.0 == namespace) {
            let Some(version) = versions.iter().rev().find(|version| matches(&version.origin)) else { continue };
            self.ready.insert(key.clone(), Ready { revision: version.revision, multimethod: version.multimethod, source: String::new() });
            self.broken.remove(key);
        }
        for extension in self.extensions.iter().filter(|extension| extension.namespace == namespace) {
            if matches(&extension.definition.origin) { self.applied.insert(extension.definition.revision); }
        }
    }
    pub(super) fn undo(&mut self, journal: Journal) {
        self.multimethod = None;
        self.expanded = Extended::default();
        for (key, previous) in journal.definitions.into_iter().rev() { self.restore(key, previous); }
        self.extensions.retain(|extension| !journal.extensions.contains(&extension.definition.revision));
        self.extensions.extend(journal.replaced);
        self.extensions.sort_by_key(|extension| extension.definition.revision);
    }
    fn restore(&mut self, key: Key, previous: Vec<Definition>) {
        let last = previous.last().map_or(0, |last| last.revision);
        if let Some(ready) = self.ready.get_mut(&key) && last != 0 && ready.revision > last {
            // The Macro session evaluated the version that is gone.
            ready.revision = last - 1;
            self.changed = true;
        }
        if self.broken.get(&key).is_some_and(|(revision, _)| *revision > last) { self.broken.remove(&key); }
        if previous.is_empty() {
            self.definitions.remove(&key);
            self.first.remove(&key);
        } else { self.definitions.insert(key, previous); }
    }
    /// What inputs after `revision` redefined.
    pub(super) fn redefined(&self, revision: u64) -> Vec<Key> {
        self.definitions.iter()
            .filter(|(_, versions)| versions.last().is_some_and(|last| last.revision > revision) && versions[0].revision <= revision)
            .map(|(key, _)| key.clone()).collect()
    }
    /// An input failed before it redefined these. They keep their values.
    pub(super) fn withdraw(&mut self, revision: u64, keys: &[Key]) {
        for key in keys {
            let Some(versions) = self.definitions.get(key) else { continue };
            let previous = versions.iter().filter(|version| version.revision <= revision).cloned().collect();
            self.restore(key.clone(), previous);
        }
    }
    pub(super) fn need_update(&self) -> bool { self.changed || !self.broken.is_empty() }
    pub(super) fn revision(&self) -> u64 { self.revision }
    pub(super) fn sources(&self) -> impl Iterator<Item = (String, String)> + '_ {
        // A whole module is its own dependency.
        self.ready.iter().filter(|(_, ready)| !ready.source.is_empty())
            .map(|((namespace, name), ready)| (format!("helper:{namespace}/{name}"), ready.source.clone()))
    }
    fn limits(&self) -> Unit { self.limit.map_or(Unit { first: u64::MAX, last: u64::MAX }, |scope| scope.unit) }
    /// The version of a definition that the form being evaluated sees.
    fn visible(&self, key: &Key) -> Option<Definition> {
        let limit = self.limits().first;
        self.definitions.get(key)?.iter().rev().find(|version| version.revision < limit).cloned()
    }
    /// What the source at `span` defined and extended.
    fn unit(&self, definition: &Definition, span: &std::ops::Range<usize>) -> Unit {
        let mut unit = Unit { first: definition.revision, last: definition.revision };
        for other in self.definitions.values().flatten().chain(self.extensions.iter().map(|extension| &extension.definition)) {
            if Arc::ptr_eq(&other.origin, &definition.origin) && span.start <= other.span.start && other.span.end <= span.end {
                unit.first = unit.first.min(other.revision);
                unit.last = unit.last.max(other.revision);
            }
        }
        unit
    }
    /// Which of the namespace's own names the form being evaluated has not got
    /// yet, and which it must not see because they are defined after it.
    fn own_names(&self, namespace: &str) -> (BTreeSet<String>, BTreeSet<String>) {
        let limit = self.limits();
        let (mut missing, mut later) = (BTreeSet::new(), BTreeSet::new());
        for (key, first) in self.first.range((namespace.to_owned(), String::new())..).take_while(|(key, _)| key.0 == namespace) {
            if *first > limit.last { later.insert(key.1.clone()); }
            else if *first < limit.first && !self.ready.contains_key(key) && self.definitions.get(key).is_some_and(|versions| !versions.iter()
                .any(|version| (limit.first..=limit.last).contains(&version.revision))) { missing.insert(key.1.clone()); }
        }
        (missing, later)
    }
    /// Something the Macro session has that `extension` changes.
    fn uses(&self, extension: &Extension) -> Option<Key> {
        if extension.hierarchy && self.hierarchy { return Some((extension.namespace.clone(), String::new())); }
        self.ready.iter().find(|(key, ready)| ready.multimethod && extension.hierarchy
            || extension.concerns(key) && (ready.multimethod || extension.definition.revision > ready.revision))
            .map(|(key, _)| if extension.hierarchy { (extension.namespace.clone(), String::new()) } else { key.clone() })
    }
    /// The oldest change to something the Macro session has.
    fn next_change(&self) -> Option<(Key, Definition, bool)> {
        let definitions = self.ready.iter().filter_map(|(key, ready)| {
            let version = self.definitions.get(key)?.iter().find(|version| version.revision > ready.revision)?;
            Some((key.clone(), version.clone(), false))
        });
        let extensions = self.extensions.iter().filter(|extension| !self.applied.contains(&extension.definition.revision))
            .filter_map(|extension| Some((self.uses(extension)?, extension.definition.clone(), true)));
        definitions.chain(extensions).min_by_key(|(_, definition, _)| definition.revision)
    }
}
impl Extension {
    fn concerns(&self, key: &Key) -> bool { self.namespace == key.0 && self.names.contains(&key.1) }
}
impl Journal {
    pub(super) fn append(&mut self, later: Journal) {
        self.definitions.extend(later.definitions);
        self.extensions.extend(later.extensions);
        self.replaced.extend(later.replaced);
    }
}

/// Leave out imports of namespaces that `loaded` has, as they are loaded already.
/// Macros get those names when they use them.
pub(super) fn without_imports(declaration: &mut Form, loaded: &[String]) {
    let Kind::List(items) = &mut declaration.kind else { return };
    for clause in items.iter_mut().skip(2) {
        let Kind::List(specs) = &mut clause.kind else { continue };
        let Some(Kind::Keyword(kind)) = specs.first().map(|kind| &kind.kind) else { continue };
        if !matches!(kind.name.as_str(), "require" | "use" | "require-macros" | "use-macros") { continue; }
        specs.retain(|spec| {
            let name = match &spec.kind { Kind::Vector(items) | Kind::List(items) => items.first(), _ => Some(spec) };
            !matches!(name.map(|name| &name.kind), Some(Kind::Symbol(name)) if loaded.contains(&name.to_string()))
        });
    }
    items.retain(|clause| !matches!(&clause.kind, Kind::List(specs) if specs.len() == 1 && matches!(&specs[0].kind, Kind::Keyword(_))));
}
pub(super) fn declared_namespace(declaration: &Form) -> Option<String> {
    let Kind::List(items) = &declaration.kind else { return None };
    match &items.get(1)?.kind { Kind::Symbol(name) => Some(name.to_string()), _ => None }
}
