//! Definitions of a macro's own namespace, compiled again for the macro.
//!
//! Macros run in their own session, which has their namespace's imports but
//! not its definitions. Analysis reports each Runtime definition here. When a
//! macro names one, its top-level form is read again from the source and
//! evaluated in the Macro session, with the definitions it needs in turn.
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
}
struct Extension {
    namespace: String,
    names: Vec<String>,
    definition: Definition,
}
struct Ready {
    revision: u64,
    source: String,
}
/// Undoes what one rejected input recorded.
#[derive(Default)]
pub(super) struct Journal {
    definitions: Vec<(Key, Option<Definition>)>,
    extensions: Vec<u64>,
}
#[derive(Default)]
pub(super) struct Helpers {
    definitions: BTreeMap<Key, Definition>,
    extensions: Vec<Extension>,
    /// Names the Macro session has, by the revision it evaluated.
    ready: BTreeMap<Key, Ready>,
    stale: BTreeSet<Key>,
    /// Extensions of names that were ready, by revision.
    pending: BTreeSet<u64>,
    active: Vec<Key>,
    revision: u64,
    origin: Option<Arc<SourceOrigin>>,
    parsed: Option<(Arc<SourceOrigin>, Arc<Vec<Form>>)>,
}
impl Helpers {
    fn shared_origin(&mut self, origin: &SourceOrigin) -> Arc<SourceOrigin> {
        if let Some(shared) = self.origin.as_ref().filter(|shared| shared.same_input(origin)) {
            return shared.clone();
        }
        // A file read again replaces what its earlier text extended.
        if origin.path().is_some() {
            self.extensions.retain(|extension| extension.definition.origin.path() != origin.path());
        }
        let shared = Arc::new(origin.clone());
        self.origin = Some(shared.clone());
        shared
    }
    fn record(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin, journal: Option<&mut Journal>) {
        let extended = extended_names(form, namespace);
        if defined.is_empty() && extended.is_empty() { return; }
        self.revision += 1;
        let definition = Definition { revision: self.revision, origin: self.shared_origin(origin), span: form.span.clone() };
        let mut journal = journal;
        for global in defined {
            if global.namespace() != namespace { continue; }
            let key = (namespace.to_owned(), global.name().to_owned());
            let previous = self.definitions.insert(key.clone(), definition.clone());
            if let Some(journal) = &mut journal { journal.definitions.push((key.clone(), previous)); }
            if self.ready.contains_key(&key) { self.stale.insert(key); }
        }
        if !extended.is_empty() {
            if extended.iter().any(|name| self.ready.contains_key(&(namespace.to_owned(), name.clone()))) {
                self.pending.insert(self.revision);
            }
            if let Some(journal) = journal { journal.extensions.push(self.revision); }
            self.extensions.push(Extension { namespace: namespace.to_owned(), names: extended, definition });
        }
    }
    pub(super) fn undo(&mut self, journal: Journal) {
        for (key, previous) in journal.definitions.into_iter().rev() {
            if self.ready.contains_key(&key) { self.stale.insert(key.clone()); }
            match previous {
                Some(previous) => { self.definitions.insert(key, previous); }
                None => { self.definitions.remove(&key); }
            }
        }
        self.extensions.retain(|extension| !journal.extensions.contains(&extension.definition.revision));
    }
    /// Names that Runtime code sees as its own but the Macro session would
    /// take from core.
    fn unavailable(&self, namespace: &str) -> BTreeSet<String> {
        self.definitions.range((namespace.to_owned(), String::new())..)
            .take_while(|((owner, _), _)| owner == namespace)
            .filter(|(key, _)| !self.ready.contains_key(*key))
            .map(|((_, name), _)| name.clone()).collect()
    }
    pub(super) fn sources(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.ready.iter().map(|((namespace, name), ready)| (format!("helper:{namespace}/{name}"), ready.source.clone()))
    }
}
impl Journal {
    pub(super) fn append(&mut self, later: Journal) {
        self.definitions.extend(later.definitions);
        self.extensions.extend(later.extensions);
    }
}

fn extended_names(form: &Form, namespace: &str) -> Vec<String> {
    let Kind::List(items) = &form.kind else { return Vec::new() };
    let Some(Kind::Symbol(head)) = items.first().map(|head| &head.kind) else { return Vec::new() };
    if !EXTENSIONS.contains(&head.name.as_str()) { return Vec::new(); }
    let targets = if head.name.starts_with("extend") { &items[1..] } else { &items[1..items.len().min(2)] };
    targets.iter().filter_map(|item| match &item.kind {
        Kind::Symbol(symbol) if symbol.namespace.as_deref().is_none_or(|owner| owner == namespace) => Some(symbol.name.clone()),
        _ => None,
    }).collect()
}

impl MacroHost<'_> {
    pub(super) fn record_helpers(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin) {
        let mut state = catalog(&self.catalog);
        let state = &mut *state;
        let journal = state.declaration_transactions.last_mut().map(|transaction| &mut transaction.helpers);
        state.helpers.record(form, defined, namespace, origin, journal);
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
            let mut unavailable = catalog(&self.catalog).helpers.unavailable(&namespace);
            unavailable.extend(runtime.referred_names(Phase::Runtime, &namespace)
                .filter(|name| !snapshot.environment.refers_to(phase, &namespace, name)).map(str::to_owned));
            self.session.charge_host_work(unavailable.len() as u64 + 1)?;
            snapshot.environment.reserve_names(&namespace, unavailable);
            let error = match prepare(self, &snapshot) {
                Ok(prepared) => return Ok(prepared),
                Err(error) => error,
            };
            let SessionError::Compile(diagnostic) = &error else { return Err(error) };
            let Some(name) = crate::portable::resolve::unresolved_name(phase, &diagnostic.message) else { return Err(error) };
            if !supplied.insert(name.to_string()) || !self.supply(&name, &namespace, runtime)? { return Err(error); }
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
        // at the REPL. What was entered there too may have no file to load.
        let entered = catalog(&self.catalog).helpers.definitions.get(&key).is_some_and(|definition| definition.origin.path().is_none());
        if entered {
            let phase = self.session.phase();
            let known = self.session.compilation_snapshot().environment.has_binding(phase, &owner, &target);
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

    /// Evaluate the top-level form that defines `key`, and what extends it.
    fn define_helper(&mut self, key: &Key, runtime: &Environment) -> Result<bool, SessionError> {
        let Some(definition) = catalog(&self.catalog).helpers.definitions.get(key).cloned() else { return Ok(false) };
        if catalog(&self.catalog).helpers.active.contains(key) {
            // Definitions that use each other: declare the one being defined.
            let symbol = |symbol| Form { span: 0..0, metadata: vec![], kind: Kind::Symbol(symbol) };
            let declare = vec![symbol(Symbol::namespaced("suss.core", "declare")), symbol(Symbol::new(&key.1))];
            self.evaluate_helper(vec![Form { span: 0..0, metadata: vec![], kind: Kind::List(declare) }], None, None)?;
            return Ok(true);
        }
        catalog(&self.catalog).helpers.active.push(key.clone());
        let caller = self.session.current_namespace().to_owned();
        let result = (|| {
            self.enter_namespace(&key.0)?;
            // One form can define several names, as defrecord does.
            let names = self.evaluate_source(key, &definition, runtime)?;
            let extensions: Vec<_> = catalog(&self.catalog).helpers.extensions.iter()
                .filter(|extension| extension.namespace == key.0 && extension.names.iter().any(|name| names.contains(name)))
                .map(|extension| extension.definition.clone()).collect();
            for extension in extensions { self.extend_helper(key, &extension, runtime)?; }
            Ok(true)
        })();
        catalog(&self.catalog).helpers.active.pop();
        self.enter_namespace(&caller)?;
        result
    }

    fn extend_helper(&mut self, key: &Key, extension: &Definition, runtime: &Environment) -> Result<(), SessionError> {
        self.evaluate_source(key, extension, runtime)?;
        catalog(&self.catalog).helpers.pending.remove(&extension.revision);
        Ok(())
    }

    /// Evaluate one top-level form. Returns the names it defined.
    fn evaluate_source(&mut self, key: &Key, definition: &Definition, runtime: &Environment) -> Result<BTreeSet<String>, SessionError> {
        let forms = self.source_forms(&definition.origin)?;
        let Some(form) = forms.iter().find(|form| form.span.start <= definition.span.start && definition.span.end <= form.span.end) else {
            return Err(wasmtime::Error::msg(format!("The source of {}/{} is not available", key.0, key.1)).into());
        };
        let form = self.copy(form)?;
        let span = form.span.clone();
        if let Err(error) = self.evaluate_helper(vec![form], Some(&definition.origin), Some(runtime)) {
            return Err(self.unusable(key, definition, error));
        }
        let text = definition.origin.text().get(span.clone()).unwrap_or_default();
        self.session.charge_host_work(text.len() as u64 + 1)?;
        let source = crate::portable::bootstrap::sha256(text.as_bytes());
        let mut state = catalog(&self.catalog);
        let helpers = &mut state.helpers;
        let names: Vec<_> = helpers.definitions.iter()
            .filter(|(_, other)| Arc::ptr_eq(&other.origin, &definition.origin) && span.start <= other.span.start && other.span.end <= span.end)
            .map(|(name, other)| (name.clone(), other.revision)).collect();
        let mut defined = BTreeSet::new();
        for (name, revision) in names {
            helpers.stale.remove(&name);
            if name.0 == key.0 { defined.insert(name.1.clone()); }
            helpers.ready.insert(name, Ready { revision, source: source.clone() });
        }
        Ok(defined)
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

    /// Evaluate again what changed since a macro used it.
    pub(super) fn refresh_helpers(&mut self, namespace: &str, runtime: &Environment) -> Result<(), SessionError> {
        let mut stale: Vec<_> = {
            let state = catalog(&self.catalog);
            if (state.helpers.stale.is_empty() && state.helpers.pending.is_empty()) || !state.helpers.active.is_empty() { return Ok(()); }
            state.helpers.stale.iter()
                .filter_map(|key| Some((state.helpers.definitions.get(key)?.revision, key.clone()))).collect()
        };
        stale.sort();
        for (_, key) in stale {
            // An earlier one's form may have defined this one too.
            if !catalog(&self.catalog).helpers.stale.contains(&key) { continue; }
            if let Err(error) = self.define_helper(&key, runtime) {
                // Another namespace's macros report it when they expand.
                if key.0 == namespace || matches!(&error, SessionError::Trap(_)) { return Err(error); }
            }
        }
        let pending: Vec<_> = {
            let state = catalog(&self.catalog);
            state.helpers.extensions.iter().filter(|extension| state.helpers.pending.contains(&extension.definition.revision))
                .map(|extension| ((extension.namespace.clone(), extension.names[0].clone()), extension.definition.clone())).collect()
        };
        let caller = self.session.current_namespace().to_owned();
        for (key, extension) in pending {
            catalog(&self.catalog).helpers.active.push(key.clone());
            let result = self.enter_namespace(&key.0).and_then(|()| self.extend_helper(&key, &extension, runtime));
            catalog(&self.catalog).helpers.active.pop();
            self.enter_namespace(&caller)?;
            if let Err(error) = result
                && (key.0 == namespace || matches!(&error, SessionError::Trap(_))) { return Err(error); }
        }
        Ok(())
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
