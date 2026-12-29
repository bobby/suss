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
}
#[derive(Clone)]
struct Extension {
    namespace: String,
    names: Vec<String>,
    /// It changes the hierarchy, which any multimethod can use.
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
    /// Why the newest version of a ready name can't be used.
    broken: BTreeMap<Key, String>,
    /// The form being evaluated.
    limit: Option<Unit>,
    revision: u64,
    /// The newest text of each file, and of the REPL.
    origins: BTreeMap<Option<std::path::PathBuf>, Arc<SourceOrigin>>,
    parsed: Option<(Arc<SourceOrigin>, Arc<Vec<Form>>)>,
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
            if matches!(name, "quote" | "syntax-quote" | "fn" | "fn*") { continue; }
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
    fn record(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin, journal: Option<&mut Journal>) {
        let mut extended = std::mem::take(&mut self.expanded);
        let head = head(form);
        // The form itself follows what its expansion defined.
        if head == "defmulti" { self.multimethod = None; }
        extended.add(form, namespace);
        if defined.is_empty() && extended.is_empty() { return; }
        let mut journal = journal;
        self.revision += 1;
        let multimethod = head == "defmulti" || self.multimethod.as_ref()
            .is_some_and(|span| span.start <= form.span.start && form.span.end <= span.end);
        let definition = Definition {
            revision: self.revision, origin: self.shared_origin(origin, journal.as_deref_mut()), span: form.span.clone(), multimethod,
        };
        for global in defined {
            if global.namespace() != namespace { continue; }
            let key = (namespace.to_owned(), global.name().to_owned());
            // These leave an existing value as it is.
            if (multimethod || head == "defonce") && self.definitions.contains_key(&key) { continue; }
            let versions = self.definitions.entry(key.clone()).or_default();
            if let Some(journal) = &mut journal { journal.definitions.push((key.clone(), versions.clone())); }
            // A file read again defines everything again.
            versions.retain(|version| version.origin.path().is_none() || version.origin.path() != definition.origin.path()
                || Arc::ptr_eq(&version.origin, &definition.origin));
            versions.push(definition.clone());
            self.first.entry(key.clone()).or_insert(self.revision);
            self.changed |= self.ready.contains_key(&key);
        }
        if !extended.is_empty() {
            let extension = Extension { namespace: namespace.to_owned(), names: extended.names, hierarchy: extended.hierarchy, definition };
            self.changed |= self.ready.iter().any(|(key, ready)| extension.concerns(key, ready.multimethod));
            if let Some(journal) = journal { journal.extensions.push(self.revision); }
            self.extensions.push(extension);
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
        if let (Some(ready), Some(last)) = (self.ready.get_mut(&key), previous.last())
            && ready.revision > last.revision
        {
            // The Macro session evaluated the version that is gone.
            ready.revision = last.revision - 1;
            self.changed = true;
        }
        self.broken.remove(&key);
        if previous.is_empty() { self.definitions.remove(&key); } else { self.definitions.insert(key, previous); }
    }
    /// What an input redefined before it failed keeps its earlier value.
    pub(super) fn withdraw(&mut self, revision: u64) {
        let failed: Vec<_> = self.definitions.iter()
            .filter(|(_, versions)| versions.last().is_some_and(|last| last.revision > revision) && versions[0].revision <= revision)
            .map(|(key, versions)| (key.clone(), versions.iter().filter(|version| version.revision <= revision).cloned().collect()))
            .collect();
        for (key, previous) in failed { self.restore(key, previous); }
    }
    pub(super) fn need_update(&self) -> bool { self.changed || !self.broken.is_empty() }
    pub(super) fn revision(&self) -> u64 { self.revision }
    pub(super) fn sources(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.ready.iter().map(|((namespace, name), ready)| (format!("helper:{namespace}/{name}"), ready.source.clone()))
    }
    fn limits(&self) -> Unit { self.limit.unwrap_or(Unit { first: u64::MAX, last: u64::MAX }) }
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
            else if *first < limit.first && !self.ready.contains_key(key) && self.definitions.contains_key(key) { missing.insert(key.1.clone()); }
        }
        (missing, later)
    }
    /// The oldest change to something the Macro session has.
    fn next_change(&self) -> Option<(Key, Definition, bool)> {
        let definitions = self.ready.iter().filter_map(|(key, ready)| {
            let version = self.definitions.get(key)?.iter().find(|version| version.revision > ready.revision)?;
            Some((key.clone(), version.clone(), false))
        });
        let extensions = self.extensions.iter().filter(|extension| !self.applied.contains(&extension.definition.revision))
            .filter_map(|extension| {
                let (key, _) = self.ready.iter().find(|(key, ready)| extension.concerns(key, ready.multimethod)
                    && (ready.multimethod || extension.definition.revision > ready.revision))?;
                Some((key.clone(), extension.definition.clone(), true))
            });
        definitions.chain(extensions).min_by_key(|(_, definition, _)| definition.revision)
    }
}
impl Extension {
    fn concerns(&self, key: &Key, multimethod: bool) -> bool {
        self.namespace == key.0 && self.names.contains(&key.1) || self.hierarchy && multimethod
    }
}
impl Journal {
    pub(super) fn append(&mut self, later: Journal) {
        self.definitions.extend(later.definitions);
        self.extensions.extend(later.extensions);
        self.replaced.extend(later.replaced);
    }
}

impl MacroHost<'_> {
    pub(super) fn record_helpers(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin) {
        let mut state = catalog(&self.catalog);
        let state = &mut *state;
        let journal = state.declaration_transactions.last_mut().map(|transaction| &mut transaction.helpers);
        state.helpers.record(form, defined, namespace, origin, journal);
    }
    pub(super) fn record_expansion(&mut self, form: &Form, expanded: Option<&Form>, namespace: &str) {
        let mut state = catalog(&self.catalog);
        match expanded {
            Some(expanded) => state.helpers.expanded.add(expanded, namespace),
            None => state.helpers.multimethod = Some(form.span.clone()),
        }
    }
    pub(super) fn record_macro_names(&mut self, form: &Form, name: Key) {
        catalog(&self.catalog).helpers.macros.insert(name, used_names(form));
    }

    /// Prepare source that a macro consists of. A name that only Runtime code
    /// has so far is supplied, and the source prepared again.
    pub(super) fn prepare_with_helpers<T>(
        &mut self, runtime: Option<&Environment>,
        mut prepare: impl FnMut(&mut Self, &crate::portable_session::CompilationSnapshot) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let Some(runtime) = runtime else {
            let snapshot = self.session.compilation_snapshot();
            return prepare(self, &snapshot);
        };
        let namespace = self.session.current_namespace().to_owned();
        let mut supplied = BTreeSet::new();
        loop {
            let mut snapshot = self.session.compilation_snapshot();
            let phase = snapshot.phase();
            let (missing, later) = catalog(&self.catalog).helpers.own_names(&namespace);
            let work = snapshot.environment.follow_runtime(phase, &namespace, runtime, missing, later);
            self.session.charge_host_work(work)?;
            let error = match prepare(self, &snapshot) {
                Ok(prepared) => return Ok(prepared),
                Err(error) => error,
            };
            let SessionError::Compile(diagnostic) = &error else { return Err(error) };
            let Some(name) = crate::portable::resolve::unresolved_name(phase, &diagnostic.message) else { return Err(error) };
            if !supplied.insert(name.to_string()) || !self.supply(&name, &namespace, runtime)? { return Err(error); }
            if catalog(&self.catalog).helpers.limit.is_none() { self.follow_changes(runtime)?; }
        }
    }

    /// Give the Macro session what `name` means to the namespace's Runtime code.
    fn supply(&mut self, name: &Symbol, namespace: &str, runtime: &Environment) -> Result<bool, SessionError> {
        let Some((owner, target)) = runtime.meaning(Phase::Runtime, namespace, name) else { return Ok(false) };
        if owner == "suss.core" { return Ok(false); }
        let key = (owner.clone(), target.clone());
        if owner == namespace {
            return self.define_helper(&key, runtime);
        }
        // An import the Macro session has not seen, as in a namespace entered
        // at the REPL. What was entered there too, or is part of another
        // namespace's file, has no file to load.
        let phase = self.session.phase();
        let known = self.session.compilation_snapshot().environment.has_binding(phase, &owner, &target);
        let entered = known || catalog(&self.catalog).helpers.definitions.get(&key).and_then(|versions| versions.last())
            .is_some_and(|definition| !definition.origin.path().is_some_and(|path| is_module_file(path, &owner)));
        if entered {
            if !known && !self.define_helper(&key, runtime)? { return Ok(false); }
            let mut snapshot = self.session.compilation_snapshot();
            match &name.namespace {
                Some(alias) if *alias != owner => snapshot.environment.alias(phase, alias, &owner),
                Some(_) => Ok(()),
                None => snapshot.environment.refer(phase, &name.name, &owner, &target),
            }.map_err(SessionError::Compile)?;
            let nothing = Form { span: 0..0, metadata: vec![], kind: Kind::Nil };
            let prepared = snapshot.prepare_with_origin(vec![nothing], 0..0, self, None)?;
            self.session.eval_prepared(prepared)?;
            return Ok(true);
        }
        let list = |kind: fn(Vec<Form>) -> Kind, items: Vec<Form>| Form { span: 0..0, metadata: vec![], kind: kind(items) };
        let word = |name: &str| Form { span: 0..0, metadata: vec![], kind: Kind::Symbol(Symbol::new(name)) };
        let keyword = |name: &str| Form { span: 0..0, metadata: vec![], kind: Kind::Keyword(suss_reader::Keyword::new(name)) };
        let mut import = vec![word(&owner)];
        match &name.namespace {
            Some(alias) if *alias != owner => import.extend([keyword("as"), word(alias)]),
            Some(_) => {}
            None => {
                import.extend([keyword("refer"), list(Kind::Vector, vec![word(&target)])]);
                if name.name != target {
                    import.extend([keyword("rename"), list(Kind::Map, vec![word(&target), word(&name.name)])]);
                }
            }
        }
        let quoted = Form { span: 0..0, metadata: vec![], kind: Kind::List(vec![word("quote"), list(Kind::Vector, import)]) };
        let require = Form { span: 0..0, metadata: vec![], kind: Kind::List(vec![
            Form { span: 0..0, metadata: vec![], kind: Kind::Symbol(Symbol::namespaced("suss.core", "require")) }, quoted,
        ]) };
        self.evaluate_helper(vec![require], None, None)?;
        Ok(true)
    }

    /// Evaluate the form that gave `key` its value for the form being
    /// evaluated, and what extended it until then.
    fn define_helper(&mut self, key: &Key, runtime: &Environment) -> Result<bool, SessionError> {
        let definition = {
            let state = catalog(&self.catalog);
            if state.helpers.ready.contains_key(key) { return Ok(false); }
            let Some(definition) = state.helpers.visible(key) else { return Ok(false) };
            definition
        };
        self.evaluate_change(key, &definition, runtime)?;
        let limit = catalog(&self.catalog).helpers.limits().first;
        loop {
            let next = {
                let mut state = catalog(&self.catalog);
                // The caller follows later changes once it is evaluated.
                state.helpers.changed = true;
                state.helpers.extensions.iter().find(|extension| extension.concerns(key, definition.multimethod)
                    && extension.definition.revision < limit
                    && (definition.multimethod || extension.definition.revision > definition.revision)
                    && !state.helpers.applied.contains(&extension.definition.revision))
                    .map(|extension| extension.definition.clone())
            };
            let Some(extension) = next else { return Ok(true) };
            self.evaluate_change(key, &extension, runtime)?;
        }
    }

    /// Evaluate again what changed since a macro used it. A change that can't
    /// be used concerns only the macros that use it.
    pub(super) fn follow_changes(&mut self, runtime: &Environment) -> Result<(), SessionError> {
        loop {
            let next = {
                let mut state = catalog(&self.catalog);
                if !state.helpers.changed || state.helpers.limit.is_some() { return Ok(()); }
                let next = state.helpers.next_change();
                state.helpers.changed = next.is_some();
                next
            };
            let Some((key, definition, extension)) = next else { return Ok(()) };
            let Err(error) = self.evaluate_change(&key, &definition, runtime) else { continue };
            if matches!(&error, SessionError::Trap(_)) { return Err(error); }
            let reason = transformer::reason(&error);
            let mut state = catalog(&self.catalog);
            if !extension && let Some(ready) = state.helpers.ready.get_mut(&key) { ready.revision = definition.revision; }
            state.helpers.broken.insert(key, reason);
        }
    }

    /// Why the macro `target` can't run, if something that it uses changed to
    /// what no macro can use.
    pub(super) fn unusable_helper(&mut self, target: &Key, runtime: &Environment) -> Result<Option<String>, SessionError> {
        if catalog(&self.catalog).helpers.broken.is_empty() { return Ok(None); }
        let mut seen = BTreeSet::from([target.clone()]);
        let mut pending = vec![target.clone()];
        while let Some(key) = pending.pop() {
            let (reason, names, definition) = {
                let state = catalog(&self.catalog);
                (state.helpers.broken.get(&key).cloned(), state.helpers.macros.get(&key).cloned(),
                    state.helpers.definitions.get(&key).and_then(|versions| versions.last()).cloned())
            };
            if reason.is_some() { return Ok(reason); }
            let names = match (names, definition) {
                (Some(names), _) => names,
                (None, Some(definition)) => {
                    let forms = self.source_forms(&definition.origin)?;
                    self.session.charge_host_work(definition.span.len() as u64 + 1)?;
                    enclosing(&forms, &definition.span).map(used_names).unwrap_or_default()
                }
                (None, None) => continue,
            };
            self.session.charge_host_work(names.len() as u64 + 1)?;
            for name in names {
                let Some(used) = runtime.meaning(Phase::Runtime, &key.0, &name) else { continue };
                if seen.insert(used.clone()) { pending.push(used); }
            }
        }
        Ok(None)
    }

    /// Evaluate one top-level form as Runtime did, before anything later.
    fn evaluate_change(&mut self, key: &Key, definition: &Definition, runtime: &Environment) -> Result<(), SessionError> {
        let caller = self.session.current_namespace().to_owned();
        let limit = {
            let mut state = catalog(&self.catalog);
            // An extension that fails is not tried again.
            state.helpers.applied.insert(definition.revision);
            state.helpers.limit
        };
        let result = self.enter_namespace(&key.0).and_then(|()| self.evaluate_source(key, definition, runtime));
        catalog(&self.catalog).helpers.limit = limit;
        self.enter_namespace(&caller)?;
        result
    }
    fn evaluate_source(&mut self, key: &Key, definition: &Definition, runtime: &Environment) -> Result<(), SessionError> {
        let forms = self.source_forms(&definition.origin)?;
        let Some(form) = enclosing(&forms, &definition.span) else {
            return Err(wasmtime::Error::msg(format!("The source of {}/{} is not available", key.0, key.1)).into());
        };
        let form = self.copy(form)?;
        let span = form.span.clone();
        let unit = {
            let mut state = catalog(&self.catalog);
            let unit = state.helpers.unit(definition, &span);
            state.helpers.limit = Some(unit);
            unit
        };
        // A record's macro reads the facts of its protocols.
        if head(&form) == "defrecord" && let Kind::List(items) = &form.kind {
            for item in items.iter().skip(3) {
                let Kind::Symbol(protocol) = &item.kind else { continue };
                self.supply(protocol, &key.0, runtime)?;
            }
        }
        self.supply_earlier(&form, &key.0, unit, runtime)?;
        if let Err(error) = self.evaluate_helper(vec![form], Some(&definition.origin), Some(runtime)) {
            return Err(self.unusable(key, definition, error));
        }
        let text = definition.origin.text().get(span.clone()).unwrap_or_default();
        self.session.charge_host_work(text.len() as u64 + 1)?;
        let source = crate::portable::bootstrap::sha256(text.as_bytes());
        let mut state = catalog(&self.catalog);
        let helpers = &mut state.helpers;
        // One form can define several names, as defrecord does.
        for (name, versions) in &mut helpers.definitions {
            let Some(version) = versions.iter().rev().find(|version| (unit.first..=unit.last).contains(&version.revision)) else { continue };
            helpers.ready.insert(name.clone(), Ready { revision: version.revision, multimethod: version.multimethod, source: source.clone() });
            helpers.broken.remove(name);
        }
        for extension in &helpers.extensions {
            let revision = extension.definition.revision;
            if (unit.first..=unit.last).contains(&revision) { helpers.applied.insert(revision); }
        }
        Ok(())
    }

    /// Give a form the values that names had before it. `(def x (f x))` reads
    /// the earlier `x`, and what the Macro session has can be newer.
    fn supply_earlier(&mut self, form: &Form, namespace: &str, unit: Unit, runtime: &Environment) -> Result<(), SessionError> {
        let mut earlier: BTreeMap<_, _> = {
            let state = catalog(&self.catalog);
            state.helpers.definitions.iter().filter(|(key, versions)| versions[0].revision < unit.first
                    && match state.helpers.ready.get(*key) {
                        Some(ready) => ready.revision > unit.last,
                        None => versions.iter().any(|version| (unit.first..=unit.last).contains(&version.revision)),
                    })
                .filter_map(|(key, _)| Some((key.clone(), state.helpers.visible(key)?))).collect()
        };
        // A function that names itself is recursive, and most forms name what
        // they define once, to define it.
        earlier.retain(|key, _| {
            let state = catalog(&self.catalog);
            let defines = state.helpers.definitions[key].iter().any(|version| (unit.first..=unit.last).contains(&version.revision));
            !defines || !matches!(head(form), "defn" | "defn-") && occurrences(form, &key.1) > 1
        });
        if earlier.is_empty() { return Ok(()); }
        let mut needed = Vec::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<(String, std::collections::HashSet<Symbol>)> = vec![(namespace.to_owned(), used_names(form))];
        while let Some((namespace, names)) = pending.pop() {
            self.session.charge_host_work(names.len() as u64 + 1)?;
            for name in names {
                let Some(key) = runtime.meaning(Phase::Runtime, &namespace, &name) else { continue };
                if !seen.insert(key.clone()) { continue; }
                let Some(definition) = catalog(&self.catalog).helpers.visible(&key) else { continue };
                let forms = self.source_forms(&definition.origin)?;
                self.session.charge_host_work(definition.span.len() as u64 + 1)?;
                if let Some(form) = enclosing(&forms, &definition.span) { pending.push((key.0.clone(), used_names(form))); }
                if earlier.contains_key(&key) { needed.push((definition, key)); }
            }
        }
        needed.sort_by_key(|(definition, _)| definition.revision);
        for (definition, key) in needed {
            self.evaluate_change(&key, &definition, runtime)?;
            let mut state = catalog(&self.catalog);
            let helpers = &mut *state;
            let helpers = &mut helpers.helpers;
            for extension in &helpers.extensions {
                let revision = extension.definition.revision;
                if revision > definition.revision && extension.concerns(&key, definition.multimethod) { helpers.applied.remove(&revision); }
            }
            helpers.changed = true;
        }
        Ok(())
    }

    fn evaluate_helper(&mut self, forms: Vec<Form>, origin: Option<&SourceOrigin>, runtime: Option<&Environment>) -> Result<(), SessionError> {
        // As for a module's imports, what a definition does stays done when
        // the macro's own preparation fails.
        let transactions = std::mem::take(&mut catalog(&self.catalog).declaration_transactions);
        let result = crate::portable::analysis_record::internal_setup(|| {
            let mut prepared = self.prepare_with_helpers(runtime, |host, snapshot| {
                let forms = forms.iter().map(|form| host.copy(form)).collect::<Result<Vec<_>, _>>()?;
                let span = forms[0].span.clone();
                snapshot.prepare_with_origin(forms, span, host, origin)
            })?;
            prepared.fragment.environment.release_names();
            self.session.eval_prepared(prepared).map(|_| ())
        });
        catalog(&self.catalog).declaration_transactions = transactions;
        result
    }

    fn unusable(&mut self, key: &Key, definition: &Definition, error: SessionError) -> SessionError {
        // Name the innermost definition only; it is the one to change.
        if let SessionError::Compile(diagnostic) = &error
            && diagnostic.message.contains(UNUSABLE) { return error; }
        if matches!(&error, SessionError::Trap(_)) { return error; }
        let reason = match &error {
            SessionError::Compile(diagnostic) => diagnostic.message.clone(),
            _ => crate::portable_repl::error_display(&mut self.session, &error),
        };
        SessionError::Compile(Diagnostic {
            span: definition.span.clone(),
            message: format!("{}/{}{UNUSABLE}: {reason}", key.0, key.1),
        })
    }

    pub(super) fn copy(&mut self, form: &Form) -> Result<Form, SessionError> {
        crate::portable::clone_form_metered(form, &mut |work| {
            self.session.charge_host_work(work).map_err(|error| Diagnostic { span: form.span.clone(), message: error.to_string() })
        }).map_err(SessionError::Compile)
    }

    fn source_forms(&mut self, origin: &Arc<SourceOrigin>) -> Result<Arc<Vec<Form>>, SessionError> {
        if let Some((parsed, forms)) = &catalog(&self.catalog).helpers.parsed
            && Arc::ptr_eq(parsed, origin) { return Ok(forms.clone()); }
        self.session.charge_host_work(origin.text().len() as u64 + 1)?;
        let forms = Arc::new(crate::portable::modules::parse_source(origin.text(), &mut |work| {
            self.session.charge_host_work(work).map_err(|error| Diagnostic { span: 0..0, message: error.to_string() })
        }).map_err(SessionError::Compile)?);
        catalog(&self.catalog).helpers.parsed = Some((origin.clone(), forms.clone()));
        Ok(forms)
    }
}
const UNUSABLE: &str = " can't be used by a macro";
fn occurrences(form: &Form, name: &str) -> usize {
    let mut count = 0;
    let mut pending = vec![form];
    while let Some(form) = pending.pop() {
        match &form.kind {
            Kind::Symbol(symbol) => count += usize::from(symbol.namespace.is_none() && symbol.name == name),
            Kind::List(items) | Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => pending.extend(items),
            _ => {}
        }
    }
    count
}
/// The top-level form around `span`. Each form of a `do` is one.
fn enclosing<'a>(forms: &'a [Form], span: &std::ops::Range<usize>) -> Option<&'a Form> {
    let around = |form: &&Form| form.span.start <= span.start && span.end <= form.span.end;
    let mut found = forms.iter().find(around)?;
    while head(found) == "do" && let Kind::List(items) = &found.kind && let Some(inner) = items[1..].iter().find(around) { found = inner; }
    Some(found)
}
/// Whether `path` is where `namespace` is loaded from.
fn is_module_file(path: &std::path::Path, namespace: &str) -> bool {
    path.with_extension("").ends_with(namespace.replace('-', "_").replace('.', "/"))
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
