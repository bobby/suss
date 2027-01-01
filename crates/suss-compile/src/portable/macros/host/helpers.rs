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
/// What all namespaces share. Macros that read one of these get every change
/// to it: to the global hierarchy, and to the registry of clojure.spec.
const HIERARCHY: u8 = 1;
const SPECS: u8 = 2;

#[derive(Clone)]
struct Definition {
    revision: u64,
    origin: Arc<SourceOrigin>,
    span: std::ops::Range<usize>,
    /// The form itself, if it is a part of a `do` or of an expansion.
    form: Option<Arc<Form>>,
    /// Which `do` or macro call it is a part of, or zero.
    call: u64,
    /// It defines and extends nothing, but can change what the same call defines.
    effect: bool,
    /// A multimethod keeps the methods it has when it is defined again.
    multimethod: bool,
    /// It has no value yet, as after `declare`.
    declared: bool,
}
#[derive(Clone)]
struct Extension {
    namespace: String,
    names: Vec<String>,
    /// What it changes of what namespaces share.
    shared: u8,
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
    /// How many source modules were being read. A library that the form
    /// requires is read for the first time.
    modules: usize,
}
/// A file that is read again after the Macro session loaded it whole.
struct Reread {
    namespace: String,
    origin: Arc<SourceOrigin>,
    /// Whether Runtime has run it.
    complete: bool,
    /// Where Runtime stopped, if it failed.
    until: Option<usize>,
    /// The revision before its first form.
    since: u64,
}
/// What an input recorded, to take back what it did not do.
#[derive(Default)]
pub(super) struct Journal {
    definitions: Vec<(Key, Vec<Definition>)>,
    extensions: Vec<u64>,
    replaced: Vec<Extension>,
    /// Files that were still to be read again when they changed once more.
    rereads: Vec<Reread>,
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
    /// The version of a ready name that can't be used, and why. Without a
    /// reason the work was cut short. A macro that needs it tries again.
    broken: BTreeMap<Key, (u64, Option<String>)>,
    /// The extensions that can't be used, likewise.
    failed: BTreeMap<u64, Option<String>>,
    /// What macros read of what namespaces share.
    shared: u8,
    /// The last `do` or macro call that was recorded in parts.
    last_call: Option<(Arc<SourceOrigin>, std::ops::Range<usize>, u64)>,
    /// The calls that gave something the Macro session has.
    used_calls: BTreeSet<u64>,
    /// Parts of failed inputs that Runtime may not have come to.
    doubtful: BTreeSet<u64>,
    /// Those of them that it did not come to.
    stopped: BTreeSet<u64>,
    /// The form being evaluated.
    limit: Option<Scope>,
    revision: u64,
    /// The newest text of each file, and of the REPL.
    origins: BTreeMap<Option<std::path::PathBuf>, Arc<SourceOrigin>>,
    parsed: Option<(Arc<SourceOrigin>, Arc<Vec<Form>>)>,
    /// Namespaces that the Macro session loaded whole, by the hash of their text.
    loaded: BTreeMap<String, String>,
    /// Files of those that the Macro session has to run again, in order.
    rereads: Vec<Reread>,
    /// The other top-level forms of a file that the Macro session has run.
    effects: BTreeMap<String, (Arc<SourceOrigin>, BTreeSet<usize>)>,
    /// What the input that is running recorded.
    recent: Journal,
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
    shared: u8,
}
impl Extended {
    fn is_empty(&self) -> bool { self.names.is_empty() && self.shared == 0 }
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
            if matches!(name, "derive" | "underive") { self.shared |= HIERARCHY; continue; }
            // What `s/def` and `s/fdef` expand to.
            if name == "def-impl" && head.namespace.as_deref() == Some("clojure.spec.alpha") { self.shared |= SPECS; continue; }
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
/// What a form reads of what namespaces share.
fn reads(names: &std::collections::HashSet<Symbol>) -> u8 {
    names.iter().fold(0, |reads, used| reads | match used.name.as_str() {
        "isa?" | "parents" | "ancestors" | "descendants" => HIERARCHY,
        "conform" | "valid?" | "explain-data" | "explain-str" | "get-spec" => SPECS,
        "assert" | "describe" | "explain" | "form" | "registry" | "spec" | "unform" if used.namespace.is_some() => SPECS,
        _ => 0,
    })
}
/// Whether an expansion changes how later definitions are recorded: a call of
/// `defmulti`, or a macro that expands to an extension, which its source hides.
pub(super) fn is_extending(form: &Form, expanded: Option<&Form>, namespace: &str) -> bool {
    let Some(expanded) = expanded else { return head(form) == "defmulti" };
    let mut extended = Extended::default();
    extended.add(expanded, namespace);
    !extended.is_empty()
}
/// Locals around a form.
struct Locals {
    names: BTreeSet<String>,
    outer: Option<std::rc::Rc<Locals>>,
}
impl Locals {
    fn has(mut self: &std::rc::Rc<Self>, name: &str) -> bool {
        loop {
            if self.names.contains(name) { return true; }
            match &self.outer { Some(outer) => self = outer, None => return false }
        }
    }
}
/// Add the names that a parameter or a destructuring pattern binds.
fn bound_names(pattern: &Form, names: &mut BTreeSet<String>) {
    let mut pending = vec![pattern];
    while let Some(pattern) = pending.pop() {
        match &pattern.kind {
            Kind::Symbol(name) => { names.insert(name.name.clone()); }
            Kind::Vector(items) => pending.extend(items),
            // `{name key}`, `{:keys [name]}` and `{:as name}`.
            Kind::Map(items) => pending.extend(items.chunks_exact(2).map(|pair| match &pair[0].kind {
                Kind::Keyword(_) => &pair[1],
                _ => &pair[0],
            })),
            _ => {}
        }
    }
}
/// Names that the evaluation of a form can use. A template's names belong to
/// the code it produces, and a local isn't the definition of the same name.
fn used_names(form: &Form) -> std::collections::HashSet<Symbol> {
    use std::rc::Rc;
    let mut names = std::collections::HashSet::new();
    let mut pending: Vec<(&Form, bool, Option<Rc<Locals>>)> = vec![(form, false, None)];
    while let Some((form, quoted, locals)) = pending.pop() {
        match &form.kind {
            Kind::Symbol(symbol) if !quoted => {
                let local = symbol.namespace.is_none() && locals.is_some_and(|locals| locals.has(&symbol.name));
                if !local {
                    // `(Point. x)` uses `Point`.
                    let name = symbol.name.strip_suffix('.').filter(|name| !name.is_empty()).unwrap_or(&symbol.name);
                    names.insert(Symbol { namespace: symbol.namespace.clone(), name: name.to_owned() });
                }
            }
            Kind::List(items) => {
                let head = head(form);
                let quoted = match head {
                    "quote" if !quoted => continue,
                    "syntax-quote" => true,
                    "unquote" | "unquote-splicing" => false,
                    _ => quoted,
                };
                let mut bound = BTreeSet::new();
                let mut rest = &items[..];
                if !quoted {
                    // The parameters of a function or of one of its arities.
                    let arity = matches!(items.first().map(|item| &item.kind), Some(Kind::Vector(_)));
                    if arity || matches!(head, "fn" | "fn*" | "defn" | "defn-" | "defmacro" | "defmethod") {
                        let patterns = items.iter().skip(if head == "defmethod" { 3 } else { 0 });
                        if let Some(parameters) = patterns.into_iter().find(|item| matches!(item.kind, Kind::Vector(_))) {
                            bound_names(parameters, &mut bound);
                        }
                    } else if matches!(head, "let" | "let*" | "loop" | "loop*" | "if-let" | "when-let" | "if-some" | "when-some"
                        | "for" | "doseq" | "dotimes" | "with-open")
                        && let Some(Kind::Vector(pairs)) = items.get(1).map(|item| &item.kind) {
                        // Each value sees the names before it.
                        let mut scope = locals.clone();
                        let mut pairs = pairs.chunks_exact(2).collect::<Vec<_>>();
                        pairs.reverse();
                        while let Some(pair) = pairs.pop() {
                            match (&pair[0].kind, &pair[1].kind) {
                                (Kind::Keyword(key), Kind::Vector(inner)) if key.name == "let" => pairs.extend(inner.chunks_exact(2).rev()),
                                (Kind::Keyword(_), _) => pending.push((&pair[1], false, scope.clone())),
                                _ => {
                                    pending.push((&pair[1], false, scope.clone()));
                                    let mut names = BTreeSet::new();
                                    bound_names(&pair[0], &mut names);
                                    scope = Some(Rc::new(Locals { names, outer: scope }));
                                }
                            }
                        }
                        pending.extend(items[2..].iter().map(|item| (item, false, scope.clone())));
                        rest = &items[..1];
                    }
                }
                let locals = if bound.is_empty() { locals } else { Some(Rc::new(Locals { names: bound, outer: locals })) };
                pending.extend(rest.iter().map(|item| (item, quoted, locals.clone())));
            }
            Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => pending.extend(items.iter().map(|item| (item, quoted, locals.clone()))),
            _ => {}
        }
    }
    names
}
impl Helpers {
    fn shared_origin(&mut self, namespace: &str, origin: &SourceOrigin, mut journal: Option<&mut Journal>) -> Arc<SourceOrigin> {
        let path = origin.path().map(std::path::Path::to_owned);
        let known = self.origins.get(&path);
        if let Some(shared) = known.filter(|shared| shared.same_input(origin)) {
            return shared.clone();
        }
        let shared = Arc::new(origin.clone());
        if path.is_some() {
            // Macros that have the whole file get all of it again.
            if known.is_some() && self.loaded.contains_key(namespace) && is_module_file(origin, namespace) {
                let (earlier, others) = std::mem::take(&mut self.rereads).into_iter().partition(|reread| reread.namespace == namespace);
                self.rereads = others;
                if let Some(journal) = &mut journal { journal.rereads.extend::<Vec<_>>(earlier); }
                self.rereads.push(Reread { namespace: namespace.to_owned(), origin: shared.clone(), complete: false, until: None, since: self.revision - 1 });
                self.changed = true;
            }
            // A file read again replaces what its earlier text extended.
            let (replaced, kept) = std::mem::take(&mut self.extensions).into_iter()
                .partition(|extension| extension.definition.origin.path() == origin.path());
            self.extensions = kept;
            if let Some(journal) = journal { journal.replaced.extend::<Vec<_>>(replaced); }
        }
        self.origins.insert(path, shared.clone());
        shared
    }
    fn is_adopted(&mut self, namespace: &str, origin: &Arc<SourceOrigin>) -> bool {
        let Some(hash) = self.loaded.get(namespace).filter(|_| origin.path().is_some()) else { return false };
        if self.rereads.iter().any(|reread| reread.namespace == namespace) { return false; }
        if let Some((known, adopted)) = &self.adopted && Arc::ptr_eq(known, origin) { return *adopted; }
        let adopted = *hash == crate::portable::bootstrap::sha256(origin.text().as_bytes());
        self.adopted = Some((origin.clone(), adopted));
        adopted
    }
    fn record(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin, call: Option<std::ops::Range<usize>>, mut journal: Option<&mut Journal>) {
        let mut extended = std::mem::take(&mut self.expanded);
        let head = head(form);
        let expanded = self.multimethod.take();
        extended.add(form, namespace);
        // The effects in a `do` or an expansion count too. Macros that use what its call
        // defines, or load the whole file, run them.
        let effect = call.is_some() && defined.is_empty() && extended.is_empty() && !matches!(head, "" | "defmacro" | "comment");
        if defined.is_empty() && extended.is_empty() && !effect { return; }
        self.revision += 1;
        let multimethod = head == "defmulti" || expanded.as_ref()
            .is_some_and(|span| span.start <= form.span.start && form.span.end <= span.end);
        let declared = !multimethod && matches!(&form.kind, Kind::List(items) if head == "declare" || head == "def" && items.len() == 2);
        let definition = Definition {
            revision: self.revision, origin: self.shared_origin(namespace, origin, journal.as_deref_mut()), span: form.span.clone(), multimethod, declared,
            form: call.is_some().then(|| Arc::new(form.clone())), call: 0, effect,
        };
        let mut definition = definition;
        if let Some(span) = call {
            let known = self.last_call.as_ref().filter(|(origin, last, _)| Arc::ptr_eq(origin, &definition.origin) && *last == span);
            definition.call = known.map_or(self.revision, |(.., call)| *call);
            self.last_call = Some((definition.origin.clone(), span, definition.call));
        }
        let adopted = self.is_adopted(namespace, &definition.origin);
        for global in defined {
            if global.namespace() != namespace { continue; }
            let key = (namespace.to_owned(), global.name().to_owned());
            // These leave an existing value as it is.
            if (multimethod || declared || head == "defonce") && self.definitions.get(&key).and_then(|versions| versions.last())
                .is_some_and(|version| if multimethod { version.multimethod } else { declared || !version.declared }) { continue; }
            let versions = self.definitions.entry(key.clone()).or_default();
            if let Some(journal) = &mut journal { journal.definitions.push((key.clone(), versions.clone())); }
            // What failed can work with the new definition.
            if !versions.is_empty() && !self.failed.is_empty() {
                self.failed.retain(|revision, reason| reason.is_none() || !self.applied.remove(revision));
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
        if !extended.is_empty() || effect {
            let extension = Extension { namespace: namespace.to_owned(), names: extended.names, shared: extended.shared, definition };
            if adopted { self.applied.insert(self.revision); }
            self.changed |= !adopted && self.uses(&extension).is_some();
            if let Some(journal) = journal { journal.extensions.push(self.revision); }
            self.extensions.push(extension);
        }
    }
    /// The Macro session has what `unit` defined and extended. One form can
    /// define several names, as defrecord does.
    fn have(&mut self, unit: Unit, source: &str) {
        for (name, versions) in &self.definitions {
            let Some(version) = versions.iter().rev().find(|version| (unit.first..=unit.last).contains(&version.revision)) else { continue };
            self.ready.insert(name.clone(), Ready { revision: version.revision, multimethod: version.multimethod, source: source.to_owned() });
            self.broken.remove(name);
            // Later effects of the same call follow.
            if version.call != 0 { self.used_calls.insert(version.call); self.changed = true; }
        }
        for extension in &self.extensions {
            let definition = &extension.definition;
            if !(unit.first..=unit.last).contains(&definition.revision) { continue; }
            self.applied.insert(definition.revision);
            if definition.call != 0 { self.used_calls.insert(definition.call); self.changed = true; }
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
        self.rereads.retain(|reread| reread.complete);
        self.put_back(journal.rereads);
        for (key, previous) in journal.definitions.into_iter().rev() { self.restore(key, previous); }
        self.withdraw(|revision| journal.extensions.contains(&revision), journal.replaced);
    }
    /// Files that a later change replaced have to run after all.
    fn put_back(&mut self, mut earlier: Vec<Reread>) {
        earlier.retain(|reread| reread.complete);
        self.changed |= !earlier.is_empty();
        self.rereads.append(&mut earlier);
        self.rereads.sort_by_key(|reread| reread.since);
    }
    /// Forget extensions that did not run, and remember those they replaced.
    fn withdraw(&mut self, withdrawn: impl Fn(u64) -> bool, replaced: Vec<Extension>) {
        let (gone, kept) = std::mem::take(&mut self.extensions).into_iter().partition::<Vec<_>, _>(|extension| withdrawn(extension.definition.revision));
        self.extensions = kept;
        self.extensions.extend(replaced);
        self.extensions.sort_by_key(|extension| extension.definition.revision);
        for gone in gone {
            if !self.applied.remove(&gone.definition.revision) { continue; }
            // The Macro session has it. What it replaced there applies again.
            for extension in &self.extensions {
                if extension.namespace == gone.namespace && (extension.shared & gone.shared != 0 || extension.names.iter().any(|name| gone.names.contains(name))) {
                    self.applied.remove(&extension.definition.revision);
                    self.changed = true;
                }
            }
        }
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
    /// An input is accepted, and is about to run.
    pub(super) fn accept(&mut self, journal: Journal) { self.recent.append(journal); }
    /// What inputs after `revision` gave a value.
    /// For a multimethod it is true; its name is nil at first.
    pub(super) fn redefined(&self, revision: u64) -> Vec<(Key, bool)> {
        self.definitions.iter()
            .filter(|(_, versions)| versions.last().is_some_and(|last| last.revision > revision && !last.declared))
            .map(|(key, versions)| (key.clone(), versions[versions.len() - 1].multimethod)).collect()
    }
    /// An input finished. Names that a failed one did not define keep the
    /// values they had.
    pub(super) fn settle(&mut self, revision: u64, failed: Option<&crate::portable::FailedInput>) {
        let recent = std::mem::take(&mut self.recent);
        let Some(failed) = failed else {
            for reread in &mut self.rereads { reread.complete = true; self.changed = true; }
            return;
        };
        let kept = &failed.kept[..];
        // Forms run in order, so nothing after the first of them ran either.
        let last = |key: &Key| self.definitions.get(key).and_then(|versions| versions.last()).map(|last| last.revision);
        let reached = self.redefined(revision).iter().map(|(key, _)| key).filter(|key| !kept.contains(key)).filter_map(last).max().unwrap_or(revision);
        let stopped = kept.iter().filter_map(|key| self.definitions.get(key)?.last()).filter(|version| version.revision > reached)
            .min_by_key(|version| version.revision).cloned();
        let modules = &failed.modules;
        // Runtime did not come to the other files.
        self.rereads.retain(|reread| reread.complete || modules.finished.contains(&reread.namespace) || modules.running.as_ref() == Some(&reread.namespace));
        for reread in self.rereads.iter_mut().filter(|reread| !reread.complete) {
            // Runtime ran the file until it failed.
            if !modules.finished.contains(&reread.namespace) {
                reread.until = Some(stopped.as_ref().filter(|stopped| Arc::ptr_eq(&stopped.origin, &reread.origin))
                    .map_or(usize::MAX, |stopped| stopped.span.start));
            }
            reread.complete = true;
            self.changed = true;
        }
        // Of a name that the input defines twice, only the first is sure.
        let sure = self.redefined(revision).iter().map(|(key, _)| key).filter(|key| !kept.contains(key))
            .filter_map(|key| self.definitions.get(key)?.iter().map(|version| version.revision).find(|version| *version > revision))
            .max().unwrap_or(revision);
        let doubtful: Vec<_> = self.extensions.iter().map(|extension| &extension.definition).chain(self.definitions.values().flatten())
            .filter(|definition| definition.call != 0 && definition.revision > sure).map(|definition| definition.revision).collect();
        self.doubtful.extend(doubtful);
        self.put_back(recent.rereads.into_iter().filter(|reread| !modules.finished.contains(&reread.namespace)).collect());
        // The methods of a file's earlier text stay until it replaces them.
        self.withdraw(|version| stopped.as_ref().is_some_and(|stopped| version >= stopped.revision), recent.replaced);
        for key in kept {
            let previous = match recent.definitions.iter().find(|(changed, _)| changed == key) {
                Some((_, previous)) => previous.clone(),
                None => self.definitions.get(key).into_iter().flatten().filter(|version| version.revision <= revision).cloned().collect(),
            };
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
        if definition.form.is_some() { return unit; }
        for other in self.definitions.values().flatten().chain(self.extensions.iter().map(|extension| &extension.definition)) {
            if other.form.is_none() && Arc::ptr_eq(&other.origin, &definition.origin) && span.start <= other.span.start && other.span.end <= span.end {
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
    /// Whether the Macro session has what a form gave.
    fn has(&self, key: &Key, definition: &Definition, extension: bool) -> bool {
        if self.stopped.contains(&definition.revision) { return true; }
        if extension { self.applied.contains(&definition.revision) }
        else { self.ready.get(key).is_some_and(|ready| ready.revision >= definition.revision) }
    }
    /// An effect failed. If its input failed too, that is where it stopped, and
    /// Runtime did not come to what follows.
    fn stop_at(&mut self, effect: &Definition) {
        if !self.doubtful.contains(&effect.revision) { return; }
        let later = |other: &Definition, doubtful: &BTreeSet<u64>| other.revision > effect.revision
            && doubtful.contains(&other.revision) && Arc::ptr_eq(&other.origin, &effect.origin);
        self.stopped.extend(self.extensions.iter().map(|extension| &extension.definition)
            .filter(|definition| later(definition, &self.doubtful)).map(|definition| definition.revision));
        let changed: Vec<_> = self.definitions.iter().filter(|(_, versions)| versions.iter().any(|version| later(version, &self.doubtful)))
            .map(|(key, versions)| (key.clone(), versions.clone())).collect();
        for (key, versions) in changed {
            let (gone, kept): (Vec<_>, Vec<_>) = versions.into_iter().partition(|version| later(version, &self.doubtful));
            self.stopped.extend(gone.iter().map(|version| version.revision));
            self.restore(key, kept);
        }
    }
    /// The other parts of a `do` or a macro call that come with `definition`, in order,
    /// if the call has effects that the Macro session has not seen.
    fn call_parts(&self, definition: &Definition) -> Vec<(Key, Definition, bool)> {
        let limit = self.limits().first;
        let part = |other: &Definition| other.call == definition.call && other.revision < limit && other.revision != definition.revision;
        let mut parts: Vec<_> = self.extensions.iter().filter(|extension| part(&extension.definition))
            .map(|extension| ((extension.namespace.clone(), extension.names.first().cloned().unwrap_or_default()), extension.definition.clone(), true))
            .filter(|(key, definition, extension)| !self.has(key, definition, *extension)).collect();
        if !definition.effect && !parts.iter().any(|(_, definition, _)| definition.effect) { return Vec::new(); }
        for (key, versions) in &self.definitions {
            parts.extend(versions.iter().filter(|version| part(version) && !self.has(key, version, false))
                .map(|version| (key.clone(), version.clone(), false)));
        }
        parts.sort_by_key(|(_, definition, _)| definition.revision);
        parts.dedup_by_key(|(_, definition, _)| definition.revision);
        parts
    }
    /// Something the Macro session has that `extension` changes.
    fn uses(&self, extension: &Extension) -> Option<Key> {
        if extension.definition.effect {
            return self.used_calls.contains(&extension.definition.call).then(|| (extension.namespace.clone(), String::new()));
        }
        if extension.shared & self.shared != 0 { return Some((extension.namespace.clone(), String::new())); }
        self.ready.iter().find(|(key, ready)| ready.multimethod && extension.shared & HIERARCHY != 0
            || extension.concerns(key) && extension.definition.revision > ready.revision)
            .map(|(key, _)| if extension.shared != 0 { (extension.namespace.clone(), String::new()) } else { key.clone() })
    }
    /// The oldest change to something the Macro session has. Of files that are
    /// being read again, only `reached` counts.
    fn next_change(&self, reached: Option<&BTreeSet<Key>>) -> Option<(Key, Definition, bool)> {
        let counts = |definition: &Definition, uses: &dyn Fn(&BTreeSet<Key>) -> bool| reached.is_none_or(|reached|
            uses(reached) || !self.rereads.iter().any(|reread| Arc::ptr_eq(&reread.origin, &definition.origin)));
        let definitions = self.ready.iter().filter_map(|(key, ready)| {
            let version = self.definitions.get(key)?.iter().find(|version| version.revision > ready.revision)?;
            if !counts(version, &|reached| reached.contains(key)) { return None; }
            Some((key.clone(), version.clone(), false))
        });
        let extensions = self.extensions.iter().filter(|extension| !self.has(&Key::default(), &extension.definition, true)
                && counts(&extension.definition, &|reached| extension.shared != 0 || reached.iter().any(|key| extension.concerns(key))))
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
        self.rereads.extend(later.rereads);
    }
}

/// Whether `origin` is the file that `namespace` is loaded from.
fn is_module_file(origin: &SourceOrigin, namespace: &str) -> bool {
    origin.path().is_some_and(|path| path.with_extension("").ends_with(namespace.replace('-', "_").replace('.', "/")))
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
