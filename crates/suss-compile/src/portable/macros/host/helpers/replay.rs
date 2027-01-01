//! Evaluates the recorded definitions in the Macro session.
use super::*;
use crate::portable::modules::PreparedModule;

impl MacroHost<'_> {
    pub(in crate::portable::macros::host) fn record_helpers(&mut self, form: &Form, defined: &[Global], namespace: &str, origin: &SourceOrigin, call: Option<std::ops::Range<usize>>) {
        let mut state = catalog(&self.catalog);
        let state = &mut *state;
        let journal = state.declaration_transactions.last_mut().map(|transaction| &mut transaction.helpers);
        state.helpers.record(form, defined, namespace, origin, call, journal);
    }
    pub(in crate::portable::macros::host) fn record_expansion(&mut self, form: &Form, expanded: Option<&Form>, namespace: &str) {
        let mut state = catalog(&self.catalog);
        match expanded {
            Some(expanded) => state.helpers.expanded.add(expanded, namespace),
            None => state.helpers.multimethod = Some(form.span.clone()),
        }
    }
    pub(in crate::portable::macros::host) fn record_macro_names(&mut self, form: &Form, name: Key) {
        let names = used_names(form);
        self.note_reads(reads(&names));
        catalog(&self.catalog).helpers.macros.insert(name, names);
    }
    fn note_reads(&mut self, shared: u8) {
        let mut state = catalog(&self.catalog);
        let shared = state.helpers.shared | shared;
        if std::mem::replace(&mut state.helpers.shared, shared) != shared { state.helpers.changed = true; }
    }

    /// Whether a recorded form is being evaluated again, and not a library that it requires.
    pub(in crate::portable::macros::host) fn is_replaying(&self) -> bool {
        let state = catalog(&self.catalog);
        state.helpers.limit.is_some_and(|scope| scope.modules == state.inline_modules.len())
    }
    /// Prepare source that a macro consists of. A name that only Runtime code
    /// has so far is supplied, and the source prepared again.
    pub(in crate::portable::macros::host) fn prepare_with_helpers<T>(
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
            if catalog(&self.catalog).helpers.limit.is_none() { self.follow_changes(None, runtime)?; }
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
        if crate::portable::stdlib::FUNCTIONS_ON_DEMAND.contains(&owner.as_str()) { self.load_functions(&owner)?; }
        // An import the Macro session has not seen, as in a namespace entered
        // at the REPL. What was entered there too, or is part of another
        // namespace's file, has no file to load.
        let phase = self.session.phase();
        let known = self.session.compilation_snapshot().environment.has_binding(phase, &owner, &target);
        let entered = known || catalog(&self.catalog).helpers.definitions.get(&key).and_then(|versions| versions.last())
            .is_some_and(|definition| !is_module_file(&definition.origin, &owner));
        if entered {
            if !known && !self.define_helper(&key, runtime)? { return Ok(false); }
            return self.link(name, &key).map(|()| true);
        }
        let list = |kind: fn(Vec<Form>) -> Kind, items: Vec<Form>| Form { span: 0..0, metadata: vec![], kind: kind(items) };
        let word = |name: &str| Form { span: 0..0, metadata: vec![], kind: Kind::Symbol(Symbol::new(name)) };
        let keyword = |name: &str| Form { span: 0..0, metadata: vec![], kind: Kind::Keyword(suss_reader::Keyword::new(name)) };
        let mut import = vec![word(&owner)];
        match &name.namespace {
            Some(alias) if *alias != owner => import.extend([keyword("as"), word(alias)]),
            Some(_) => {}
            // A class name needs no import.
            None if name.name.contains('.') => {}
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
        match self.evaluate_helper(vec![require], None, runtime, false) {
            Err(SessionError::Module(error)) if error.message.starts_with(&format!("No source for namespace {owner}")) => return Ok(false),
            result => result?,
        }
        if self.session.compilation_snapshot().environment.has_binding(phase, &owner, &target) { return Ok(true); }
        // The rest of the module is there, so say why this is not.
        self.define_helper(&key, runtime)
    }
    /// Let the current namespace use `key` as `name`.
    fn link(&mut self, name: &Symbol, key: &Key) -> Result<(), SessionError> {
        let (owner, target) = key;
        let phase = self.session.phase();
        let mut snapshot = self.session.compilation_snapshot();
        match &name.namespace {
            Some(alias) if alias != owner => snapshot.environment.alias(phase, alias, owner),
            Some(_) => Ok(()),
            None if name.name.contains('.') => return Ok(()),
            None => snapshot.environment.refer(phase, &name.name, owner, target),
        }.map_err(SessionError::Compile)?;
        let nothing = Form { span: 0..0, metadata: vec![], kind: Kind::Nil };
        let prepared = snapshot.prepare_with_origin(vec![nothing], 0..0, self, None)?;
        self.session.eval_prepared(prepared).map(|_| ())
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
        if let Err(error) = self.evaluate_with_call(key, &definition, runtime) {
            // A function uses the name when it is called. The newest value is
            // then the right one, also if the first can't be used.
            let newest = {
                let state = catalog(&self.catalog);
                state.helpers.limit.is_some_and(|scope| scope.deferred)
                    .then(|| state.helpers.definitions[key].last().filter(|last| last.revision > definition.revision).cloned()).flatten()
            };
            let Some(newest) = newest.filter(|_| !self.interrupts(&error)) else { return Err(error) };
            return self.evaluate_change(key, &newest, None, runtime).map(|()| true);
        }
        let limit = catalog(&self.catalog).helpers.limits().first;
        self.extend_until(limit, runtime, |helpers, extension| (extension.concerns(key) || extension.shared & HIERARCHY != 0 && definition.multimethod)
            && (extension.shared != 0 || extension.definition.revision > definition.revision)
            && helpers.ready.contains_key(key)).map(|()| true)
    }
    /// Apply the extensions before `limit` that `concerns` picks.
    fn extend_until(&mut self, limit: u64, runtime: &Environment, concerns: impl Fn(&Helpers, &Extension) -> bool) -> Result<(), SessionError> {
        loop {
            let next = {
                let mut state = catalog(&self.catalog);
                // The caller follows later changes once it is evaluated.
                state.helpers.changed = true;
                state.helpers.extensions.iter().find(|extension| extension.definition.revision < limit
                    && !state.helpers.has(&Key::default(), &extension.definition, true) && concerns(&state.helpers, extension))
                    .map(|extension| ((extension.namespace.clone(), extension.names.first().cloned().unwrap_or_default()), extension.definition.clone()))
            };
            let Some((key, extension)) = next else { return Ok(()) };
            if let Err(error) = self.evaluate_with_call(&key, &extension, runtime) { self.set_aside(key, &extension, true, error)?; }
        }
    }

    /// Evaluate again what changed since a macro used it. A change that can't
    /// be used concerns only the macros that use it.
    pub(in crate::portable::macros::host) fn follow_changes(&mut self, target: Option<&Key>, runtime: &Environment) -> Result<(), SessionError> {
        let mut reached = None;
        loop {
            let reread = {
                let state = catalog(&self.catalog);
                if !state.helpers.changed || state.helpers.limit.is_some() { return Ok(()); }
                state.helpers.rereads.first().map(|reread| (reread.namespace.clone(), reread.origin.clone(), reread.complete, reread.until, reread.since))
            };
            // The whole file runs again once Runtime has it. Until then only
            // what `target` needs of it follows.
            if let Some((namespace, origin, complete, until, since)) = reread {
                if complete {
                    self.run_module(&namespace, &origin, until, Some(since), runtime)?;
                    catalog(&self.catalog).helpers.rereads.remove(0);
                    continue;
                }
                if reached.is_none() {
                    let keys = std::cell::RefCell::new(BTreeSet::new());
                    if let Some(target) = target {
                        self.explain(target, runtime, |_, key| { keys.borrow_mut().insert(key.clone()); None::<()> })?;
                    }
                    reached = Some(keys.into_inner());
                }
            }
            let next = {
                let mut state = catalog(&self.catalog);
                if !state.helpers.changed || state.helpers.limit.is_some() { return Ok(()); }
                let next = state.helpers.next_change(reached.as_ref());
                state.helpers.changed = next.is_some() || reached.is_some();
                next
            };
            let Some((key, definition, extension)) = next else { return Ok(()) };
            if let Err(error) = self.evaluate_with_call(&key, &definition, runtime) { self.set_aside(key, &definition, extension, error)?; }
        }
    }
    /// Evaluate a change, and if it is a part of a `do` or a macro call that
    /// also has effects, the other parts around it in their order.
    fn evaluate_with_call(&mut self, key: &Key, definition: &Definition, runtime: &Environment) -> Result<(), SessionError> {
        let parts = if definition.call == 0 { Vec::new() } else { catalog(&self.catalog).helpers.call_parts(definition) };
        self.session.charge_host_work(parts.len() as u64 + 1)?;
        let later = parts.partition_point(|(_, part, _)| part.revision < definition.revision);
        self.evaluate_parts(&parts[..later], runtime)?;
        if catalog(&self.catalog).helpers.stopped.contains(&definition.revision) { return Ok(()); }
        self.evaluate_change(key, definition, None, runtime)?;
        self.evaluate_parts(&parts[later..], runtime)
    }
    fn evaluate_parts(&mut self, parts: &[(Key, Definition, bool)], runtime: &Environment) -> Result<(), SessionError> {
        for (key, definition, extension) in parts {
            // One part can need another.
            if catalog(&self.catalog).helpers.has(key, definition, *extension) { continue; }
            if let Err(error) = self.evaluate_change(key, definition, None, runtime) { self.set_aside(key.clone(), definition, *extension, error)?; }
        }
        Ok(())
    }
    /// Remember why a change can't be used. When the work was cut short, only a
    /// macro that needs the change tries again.
    fn set_aside(&mut self, key: Key, definition: &Definition, extension: bool, error: SessionError) -> Result<(), SessionError> {
        let interrupted = self.interrupts(&error);
        let reason = (!interrupted).then(|| transformer::reason(&error));
        let mut state = catalog(&self.catalog);
        if definition.effect {
            // It isn't tried again: a part of it can have happened.
            if !interrupted { state.helpers.stop_at(definition); }
        } else if extension {
            state.helpers.applied.insert(definition.revision);
            state.helpers.failed.insert(definition.revision, reason);
        } else {
            if let Some(ready) = state.helpers.ready.get_mut(&key) { ready.revision = definition.revision; }
            state.helpers.broken.insert(key, (definition.revision, reason));
        }
        state.helpers.changed = true;
        if interrupted { Err(error) } else { Ok(()) }
    }
    /// Whether the work ran out of fuel or was cancelled.
    fn interrupts(&self, error: &SessionError) -> bool {
        if error.is_interrupt() || out_of_fuel(error) || self.session.operation_fuel_remaining().is_ok_and(|fuel| fuel == 0) { return true; }
        // Analysis keeps only the text of either.
        matches!(error, SessionError::Compile(diagnostic) if !diagnostic.message.contains(UNUSABLE)
            && (diagnostic.message.ends_with("fuel consumed by WebAssembly") || diagnostic.message.ends_with("Interrupted")))
    }

    /// Bring a namespace to the state it has in Runtime when a macro has used
    /// only parts of it. Loading its file would evaluate those parts again.
    fn complete_modules(&mut self, modules: &[PreparedModule], runtime: &Environment) -> Result<bool, SessionError> {
        let partial: Vec<_> = {
            let state = catalog(&self.catalog);
            modules.iter().filter_map(|module| {
                let namespace = module.identity.namespace();
                let origin = state.helpers.origins.values().find(|origin| origin.path().is_some() && origin.text() == module.source)?;
                let used = state.helpers.ready.range((namespace.to_owned(), String::new())..).take_while(|(key, _)| key.0 == namespace)
                    .any(|(key, _)| state.helpers.definitions.get(key).is_some_and(|versions| versions.iter()
                        .any(|version| Arc::ptr_eq(&version.origin, origin))));
                used.then(|| (namespace.to_owned(), origin.clone(), format!("{:?}:{}", module.dependencies, module.source)))
            }).collect()
        };
        for (namespace, origin, identity) in &partial {
            self.run_module(namespace, origin, None, None, runtime)?;
            self.session.charge_host_work(identity.len() as u64 + 1)?;
            catalog(&self.catalog).loaded_sources.insert(namespace.clone(), crate::portable::bootstrap::sha256(identity.as_bytes()));
            self.session.initialized_source_namespace(namespace)?;
        }
        Ok(!partial.is_empty())
    }
    /// Run the top-level forms of a file that the Macro session has not run, in
    /// order. Its macros are defined as Runtime reads them. When Runtime failed,
    /// only forms before `until` count. If that is not known, the first effect that
    /// fails here too ends it. Names from before `since` are there from the start.
    fn run_module(&mut self, namespace: &str, origin: &Arc<SourceOrigin>, until: Option<usize>, since: Option<u64>, runtime: &Environment) -> Result<(), SessionError> {
        let forms = self.source_forms(origin)?;
        // What each part of the file defined or extended, by where it starts.
        let (mut recorded, unchanged, newest) = {
            let mut state = catalog(&self.catalog);
            let helpers = &mut state.helpers;
            let effects = helpers.effects.entry(namespace.to_owned()).or_insert_with(|| (origin.clone(), BTreeSet::new()));
            if !Arc::ptr_eq(&effects.0, origin) { *effects = (origin.clone(), BTreeSet::new()); }
            let within = |definition: &Definition| Arc::ptr_eq(&definition.origin, origin);
            let mut recorded = Vec::new();
            let mut unchanged = true;
            for (key, versions) in &helpers.definitions {
                let before = recorded.len();
                recorded.extend(versions.iter().filter(|version| within(version)).map(|version| (version.clone(), Some(key.clone()))));
                unchanged &= recorded.len() == before || within(&versions[versions.len() - 1]);
            }
            recorded.extend(helpers.extensions.iter().filter(|extension| within(&extension.definition))
                .map(|extension| (extension.definition.clone(), None)));
            (recorded, unchanged, helpers.revision)
        };
        self.session.charge_host_work((forms.len() + recorded.len()) as u64 + 1)?;
        recorded.sort_by_key(|(definition, _): &(Definition, Option<Key>)| (definition.span.start, definition.revision));
        let mut before = since.unwrap_or_else(|| recorded.iter().map(|(definition, _)| definition.revision - 1).min().unwrap_or(newest));
        let mut recorded = recorded.into_iter().peekable();
        let mut pending: Vec<(Arc<Form>, _, _)> = Vec::new();
        for form in top_level_forms(&forms).into_iter().take_while(|form| until.is_none_or(|until| form.span.start < until)) {
            let mut found: Option<(Definition, Option<Key>)> = None;
            let revision = before;
            let mut parts: Vec<(Definition, Option<Key>)> = Vec::new();
            while let Some((definition, key)) = recorded.next_if(|(definition, _)| definition.span.start < form.span.end) {
                before = before.max(definition.revision);
                if definition.form.is_some() {
                    match parts.last_mut().filter(|(last, _)| last.revision == definition.revision) {
                        Some(last) => if key.is_some() { *last = (definition, key); },
                        None => parts.push((definition, key)),
                    }
                    continue;
                }
                if key.is_some() || found.is_none() { found = Some((definition, key)); }
            }
            // An expansion that defines macros was recorded in parts.
            if !parts.is_empty() {
                for part in parts {
                    if has_part(&catalog(&self.catalog).helpers, &part) { continue; }
                    let unit = Unit { first: part.0.revision, last: part.0.revision };
                    pending.push((part.0.form.clone().expect("exact form"), Some(part), unit));
                }
                continue;
            }
            let done = {
                let state = catalog(&self.catalog);
                match &found {
                    Some(found) => has_part(&state.helpers, found),
                    None => matches!(head(form), "" | "ns" | "defmacro" | "comment")
                        || state.helpers.effects[namespace].1.contains(&form.span.start),
                }
            };
            if done { continue; }
            pending.push((Arc::new(self.copy(form)?), found, Unit { first: revision + 1, last: before }));
        }
        let ran = |host: &mut Self, form: &Form| {
            catalog(&host.catalog).helpers.effects.get_mut(namespace).expect("effects of the module").1.insert(form.span.start);
        };
        while !pending.is_empty() {
            // Many at once if macros can use all of them. One very long
            // initializer would take much longer to compile. If one fails, each
            // runs again by itself, so an effect is never part of a batch.
            let count = pending.iter().take(32).take_while(|(form, ..)| only_defines(form)).count().max(1);
            let batch: Vec<_> = pending.drain(..count).collect();
            if unchanged && batch.len() > 1 {
                let unit = Unit { first: batch[0].2.first, last: batch[batch.len() - 1].2.last };
                match self.run_forms(namespace, origin, batch.iter().map(|(form, ..)| &**form), unit, runtime) {
                    Ok(()) => {
                        for (form, ..) in &batch { ran(self, form); }
                        catalog(&self.catalog).helpers.have(unit, "");
                        continue;
                    }
                    Err(error) if self.interrupts(&error) => return Err(error),
                    Err(_) => {}
                }
            }
            for (form, found, unit) in batch {
                // An earlier part of the file can have needed it.
                if found.as_ref().is_some_and(|part| part.0.form.is_some() && has_part(&catalog(&self.catalog).helpers, part)) { continue; }
                let ends = until == Some(usize::MAX) && !matches!(found, Some((_, Some(_))));
                let result = match found {
                    Some((definition, Some(key))) => self.evaluate_change(&key, &definition, None, runtime),
                    Some((definition, None)) => {
                        let key = (namespace.to_owned(), String::new());
                        match self.evaluate_change(&key, &definition, None, runtime) {
                            Err(error) => self.set_aside(key, &definition, true, error),
                            result => result,
                        }
                    }
                    None => {
                        let effect = Definition { revision: unit.last, origin: origin.clone(), span: form.span.clone(), form: None, call: 0, effect: false, multimethod: false, declared: false };
                        let result = self.evaluate_change(&(namespace.to_owned(), String::new()), &effect, Some(unit), runtime);
                        if !result.as_ref().is_err_and(|error| self.interrupts(error)) { ran(self, &form); }
                        result
                    }
                };
                // A name that has no value now is supplied, or explained, when a macro uses it.
                if let Err(error) = result {
                    if self.interrupts(&error) { return Err(error); }
                    if ends { return Ok(()); }
                }
            }
        }
        if until.is_some() { return Ok(()); }
        let text = crate::portable::bootstrap::sha256(origin.text().as_bytes());
        catalog(&self.catalog).helpers.loaded.insert(namespace.to_owned(), text);
        Ok(())
    }
    /// Evaluate forms of a file together.
    fn run_forms<'a>(
        &mut self, namespace: &str, origin: &Arc<SourceOrigin>, forms: impl Iterator<Item = &'a Form>, unit: Unit, runtime: &Environment,
    ) -> Result<(), SessionError> {
        let forms = forms.map(|form| self.copy(form)).collect::<Result<Vec<_>, _>>()?;
        let shared = forms.iter().fold(0, |shared, form| shared | reads(&used_names(form)));
        let caller = self.session.current_namespace().to_owned();
        let limit = {
            let mut state = catalog(&self.catalog);
            let modules = state.inline_modules.len();
            state.helpers.limit.replace(Scope { unit, deferred: false, modules })
        };
        let result = self.enter_namespace(namespace).and_then(|()| self.evaluate_helper(forms, Some(origin), runtime, true));
        let mut state = catalog(&self.catalog);
        state.helpers.limit = limit;
        state.helpers.shared |= shared;
        drop(state);
        self.enter_namespace(&caller)?;
        result
    }
    /// Prepare source whose imports may be namespaces that macros used parts of.
    pub(in crate::portable::macros::host) fn prepare_imports(
        &mut self, runtime: &Environment,
        mut prepare: impl FnMut(&mut Self) -> Result<crate::portable::modules::PreparedInput, SessionError>,
    ) -> Result<crate::portable::modules::PreparedInput, SessionError> {
        loop {
            let prepared = match prepare(self) {
                // A library can need these functions. Nothing was evaluated yet.
                Err(error @ (SessionError::Module(_) | SessionError::Compile(_))) if !self.interrupts(&error) => {
                    let mut loaded = false;
                    for library in crate::portable::stdlib::FUNCTIONS_ON_DEMAND {
                        if runtime.has_namespace(Phase::Runtime, library) { loaded |= self.load_functions(library)?; }
                    }
                    if loaded { continue; }
                    return Err(error);
                }
                prepared => prepared?,
            };
            if !self.complete_modules(&prepared.modules, runtime)? { return Ok(prepared); }
        }
    }
    /// The Macro session loaded these files.
    pub(in crate::portable::macros::host) fn adopt_module(&mut self, namespace: &str, source: &str) -> Result<(), SessionError> {
        self.session.charge_host_work(source.len() as u64 + 1)?;
        catalog(&self.catalog).helpers.adopt(namespace, source);
        Ok(())
    }

    /// Try again what `target` needs and was cut short before.
    pub(in crate::portable::macros::host) fn retry_helpers(&mut self, target: &Key, runtime: &Environment) -> Result<(), SessionError> {
        loop {
            {
                let state = catalog(&self.catalog);
                if !state.helpers.broken.values().any(|(_, reason)| reason.is_none()) && !state.helpers.failed.values().any(Option::is_none) { return Ok(()); }
            }
            let again = self.explain(target, runtime, |helpers, key| match helpers.broken.get(key) {
                Some((_, None)) => Some(Err(key.clone())),
                _ => helpers.extensions.iter().filter(|extension| extension.concerns(key)).map(|extension| extension.definition.revision)
                    .find(|revision| matches!(helpers.failed.get(revision), Some(None))).map(Ok),
            })?;
            let Some(again) = again else { return Ok(()) };
            {
                let mut state = catalog(&self.catalog);
                let helpers = &mut state.helpers;
                match again {
                    Ok(revision) => { helpers.failed.remove(&revision); helpers.applied.remove(&revision); }
                    Err(key) => if let Some((revision, _)) = helpers.broken.remove(&key) && let Some(ready) = helpers.ready.get_mut(&key) {
                        ready.revision = ready.revision.min(revision - 1);
                    },
                }
                helpers.changed = true;
            }
            self.follow_changes(Some(target), runtime)?;
        }
    }
    /// Why the macro `target` can't run, if something that it uses changed to
    /// what no macro can use.
    pub(in crate::portable::macros::host) fn unusable_helper(&mut self, target: &Key, runtime: &Environment) -> Result<Option<String>, SessionError> {
        if catalog(&self.catalog).helpers.broken.is_empty() { return Ok(None); }
        self.explain(target, runtime, |helpers, key| helpers.broken.get(key).and_then(|(_, reason)| reason.clone()))
    }
    /// Why a method or an extension of something that `target` uses is missing.
    pub(in crate::portable::macros::host) fn missing_extension(&mut self, target: &Key, runtime: &Environment) -> Result<Option<String>, SessionError> {
        if catalog(&self.catalog).helpers.failed.is_empty() { return Ok(None); }
        self.explain(target, runtime, |helpers, key| helpers.extensions.iter().filter(|extension| extension.concerns(key))
            .find_map(|extension| helpers.failed.get(&extension.definition.revision).cloned().flatten()))
    }
    fn explain<T>(&mut self, target: &Key, runtime: &Environment, reason: impl Fn(&Helpers, &Key) -> Option<T>) -> Result<Option<T>, SessionError> {
        let mut seen = BTreeSet::from([target.clone()]);
        let mut pending = vec![target.clone()];
        while let Some(key) = pending.pop() {
            let (reason, names, definition) = {
                let state = catalog(&self.catalog);
                (reason(&state.helpers, &key), state.helpers.macros.get(&key).cloned(),
                    state.helpers.definitions.get(&key).and_then(|versions| versions.last()).cloned())
            };
            if reason.is_some() { return Ok(reason); }
            let names = match (names, definition) {
                (Some(names), _) => names,
                (None, Some(definition)) => {
                    self.definition_form(&definition)?.map(|form| used_names(&form)).unwrap_or_default()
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
    fn evaluate_change(&mut self, key: &Key, definition: &Definition, unit: Option<Unit>, runtime: &Environment) -> Result<(), SessionError> {
        // Definitions need others in turn.
        stacker::maybe_grow(1024 * 1024, 8 * 1024 * 1024, || {
            let caller = self.session.current_namespace().to_owned();
            let limit = catalog(&self.catalog).helpers.limit;
            // An extension that fails is not tried again until something changes.
            if unit.is_none() { catalog(&self.catalog).helpers.applied.insert(definition.revision); }
            let result = self.enter_namespace(&key.0).and_then(|()| self.evaluate_source(key, definition, unit, runtime));
            if let Err(error) = &result && unit.is_none() && self.interrupts(error) {
                catalog(&self.catalog).helpers.applied.remove(&definition.revision);
            }
            catalog(&self.catalog).helpers.limit = limit;
            self.enter_namespace(&caller)?;
            result
        })
    }
    fn evaluate_source(&mut self, key: &Key, definition: &Definition, unit: Option<Unit>, runtime: &Environment) -> Result<(), SessionError> {
        let Some(mut form) = self.definition_form(definition)? else {
            return Err(wasmtime::Error::msg(format!("The source of {}/{} is not available", key.0, key.1)).into());
        };
        let span = form.span.clone();
        let unit = {
            let mut state = catalog(&self.catalog);
            let unit = unit.unwrap_or_else(|| state.helpers.unit(definition, &span));
            let modules = state.inline_modules.len();
            state.helpers.limit = Some(Scope { unit, deferred: is_deferred(&form), modules });
            unit
        };
        let names = used_names(&form);
        let uses_specs = names.iter().any(|name| runtime.meaning(Phase::Runtime, &key.0, name).is_some_and(|(owner, _)| owner == SPEC));
        let shared = reads(&names) | if uses_specs { SPECS } else { 0 };
        if shared != 0 {
            self.note_reads(shared);
            self.extend_until(unit.first, runtime, |_, extension| extension.shared & shared != 0)?;
        }
        // A record's macro reads the facts of its protocols.
        if head(&form) == "defrecord" && let Kind::List(items) = &form.kind {
            for item in items.iter().skip(3) {
                let Kind::Symbol(protocol) = &item.kind else { continue };
                self.supply(protocol, &key.0, runtime)?;
            }
        }
        // A function's body runs later, with the values of that time.
        if !matches!(head(&form), "defn" | "defn-" | "defmethod") { self.supply_earlier(&form, &key.0, unit, runtime)?; }
        // As at the top level, each form of a `do` is evaluated by itself. What
        // Runtime defined before one of them failed is defined here too.
        let forms = match &mut form.kind {
            Kind::List(items) if items.len() > 1 && matches!(&items[0].kind, Kind::Symbol(head) if head.name == "do") => items.split_off(1),
            _ => vec![form],
        };
        let mut defined = false;
        for form in forms {
            if let Some(scope) = &mut catalog(&self.catalog).helpers.limit { scope.deferred = is_deferred(&form); }
            let defines = match head(&form) {
                "defrecord" | "deftype" => occurrences(&form, key.1.strip_prefix("map->").or(key.1.strip_prefix("->")).unwrap_or(&key.1)) > 0,
                "defprotocol" => occurrences(&form, &key.1) > 0,
                head => head.starts_with("def") && head != "defmethod" && matches!(&form.kind, Kind::List(items)
                    if matches!(items.get(1).map(|name| &name.kind), Some(Kind::Symbol(name)) if name.name == key.1)),
            };
            if let Err(error) = self.evaluate_helper(vec![form], Some(&definition.origin), runtime, true) {
                if defined && !self.interrupts(&error) { break; }
                return Err(self.unusable(key, definition, error));
            }
            defined |= defines;
        }
        let text = match &definition.form {
            Some(form) => std::borrow::Cow::Owned(format!("{form:?}")),
            None => definition.origin.text().get(span.clone()).unwrap_or_default().into(),
        };
        self.session.charge_host_work(text.len() as u64 + 1)?;
        let source = crate::portable::bootstrap::sha256(text.as_bytes());
        let mut state = catalog(&self.catalog);
        let helpers = &mut state.helpers;
        helpers.have(unit, &source);
        helpers.failed.remove(&definition.revision);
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
                if let Some(form) = self.definition_form(&definition)? { pending.push((key.0.clone(), used_names(&form))); }
                if earlier.contains_key(&key) { needed.push((definition, key)); }
            }
        }
        needed.sort_by_key(|(definition, _)| definition.revision);
        for (definition, key) in needed {
            if let Err(error) = self.evaluate_change(&key, &definition, None, runtime) {
                // A function can do with the newer value.
                let deferred = catalog(&self.catalog).helpers.limit.is_some_and(|scope| scope.deferred);
                if deferred && !self.interrupts(&error) { continue; }
                return Err(error);
            }
            let mut state = catalog(&self.catalog);
            let helpers = &mut *state;
            let helpers = &mut helpers.helpers;
            for extension in &helpers.extensions {
                let revision = extension.definition.revision;
                if revision > definition.revision && extension.concerns(&key) { helpers.applied.remove(&revision); }
            }
            helpers.changed = true;
        }
        Ok(())
    }

    /// Give macros the functions of a bundled library besides its macros.
    /// Returns whether they were missing.
    pub(in crate::portable::macros::host) fn load_functions(&mut self, library: &str) -> Result<bool, SessionError> {
        let phase = self.session.phase();
        let environment = self.session.compilation_snapshot().environment;
        let functions = crate::portable::stdlib::paired_exports(library).unwrap_or_default();
        if functions.iter().all(|name| environment.has_binding(phase, library, name)) { return Ok(false); }
        let Some((path, source)) = crate::portable::stdlib::source(library, Phase::Runtime, &environment) else { return Ok(false) };
        self.load_source_namespace(library, crate::portable::MacroReload::Once, None)?;
        self.session.charge_host_work(source.len() as u64)?;
        let forms = crate::portable::memory::read_forms(source, None)
            .map_err(|error| SessionError::Compile(Diagnostic { span: error.span, message: error.message }))?;
        let origin = SourceOrigin::new(source, Some(path.into())).located(library);
        let caller = self.session.current_namespace().to_owned();
        if library == SPEC { self.note_reads(SPECS); }
        let result = forms.into_iter().try_for_each(|form| {
            let span = form.span.clone();
            let prepared = self.session.compilation_snapshot().prepare_with_origin(vec![form], span, self, Some(&origin))?;
            self.session.eval_prepared(prepared).map(|_| ())
        });
        self.enter_namespace(&caller)?;
        result.map(|()| true)
    }
    fn evaluate_helper(&mut self, forms: Vec<Form>, origin: Option<&SourceOrigin>, runtime: &Environment, supply: bool) -> Result<(), SessionError> {
        // As for a module's imports, what a definition does stays done when
        // the macro's own preparation fails.
        let transactions = std::mem::take(&mut catalog(&self.catalog).declaration_transactions);
        let _muted = self.session.mute();
        let result = crate::portable::analysis_record::internal_setup(|| {
            let mut prepared = self.prepare_imports(runtime, |host| host.prepare_with_helpers(supply.then_some(runtime), |host, snapshot| {
                let forms = forms.iter().map(|form| host.copy(form)).collect::<Result<Vec<_>, _>>()?;
                let span = forms[0].span.clone();
                snapshot.prepare_with_origin(forms, span, host, origin)
            }))?;
            prepared.fragment.environment.release_names();
            let modules: Vec<_> = prepared.modules.iter().map(|module| (module.identity.namespace().to_owned(), module.source.clone())).collect();
            self.session.eval_prepared(prepared)?;
            for (namespace, source) in modules { self.adopt_module(&namespace, &source)?; }
            Ok(())
        });
        catalog(&self.catalog).declaration_transactions = transactions;
        result
    }

    fn unusable(&mut self, key: &Key, definition: &Definition, error: SessionError) -> SessionError {
        // Name the innermost definition only; it is the one to change.
        if let SessionError::Compile(diagnostic) = &error
            && diagnostic.message.contains(UNUSABLE) { return error; }
        if self.interrupts(&error) || matches!(&error, SessionError::Trap(_)) { return error; }
        let reason = match &error {
            SessionError::Compile(diagnostic) => diagnostic.message.clone(),
            _ => crate::portable_repl::error_display(&mut self.session, &error),
        };
        let defined = catalog(&self.catalog).helpers.definitions.get(key).is_some_and(|versions| versions.iter()
            .any(|version| version.revision == definition.revision));
        let what = match (defined, key.1.as_str()) {
            (true, name) => format!("{}/{name}", key.0),
            (false, "") => format!("A form of {}", key.0),
            (false, name) => format!("An extension of {}/{name}", key.0),
        };
        SessionError::Compile(Diagnostic {
            span: definition.span.clone(),
            message: format!("{what}{UNUSABLE}: {reason}"),
        })
    }

    pub(in crate::portable::macros::host) fn copy(&mut self, form: &Form) -> Result<Form, SessionError> {
        crate::portable::clone_form_metered(form, &mut |work| {
            self.session.charge_host_work(work).map_err(|error| Diagnostic { span: form.span.clone(), message: error.to_string() })
        }).map_err(SessionError::Compile)
    }

    /// The form that gave a definition, as it was analyzed.
    fn definition_form(&mut self, definition: &Definition) -> Result<Option<Form>, SessionError> {
        if let Some(form) = &definition.form { return self.copy(form).map(Some); }
        let forms = self.source_forms(&definition.origin)?;
        enclosing(&forms, &definition.span).map(|form| self.copy(form)).transpose()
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
fn has_part(helpers: &Helpers, (definition, key): &(Definition, Option<Key>)) -> bool {
    match key {
        Some(key) => helpers.has(key, definition, false),
        None => helpers.has(&Key::default(), definition, true),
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
/// The forms that are evaluated one by one. Each form of a `do` is one.
fn top_level_forms(forms: &[Form]) -> Vec<&Form> {
    let mut found = Vec::with_capacity(forms.len());
    let mut pending: Vec<&Form> = forms.iter().rev().collect();
    while let Some(form) = pending.pop() {
        match &form.kind {
            Kind::List(items) if head(form) == "do" => pending.extend(items[1..].iter().rev()),
            _ => found.push(form),
        }
    }
    found
}
/// The top-level form around `span`. Each form of a `do` is one.
fn enclosing<'a>(forms: &'a [Form], span: &std::ops::Range<usize>) -> Option<&'a Form> {
    let around = |form: &&Form| form.span.start <= span.start && span.end <= form.span.end;
    let mut found = forms.iter().find(around)?;
    while head(found) == "do" && let Kind::List(items) = &found.kind && let Some(inner) = items[1..].iter().find(around) { found = inner; }
    Some(found)
}
/// Whether a form can run twice without a difference.
fn only_defines(form: &Form) -> bool {
    if matches!(&form.kind, Kind::List(items) if matches!(items.first().map(|head| &head.kind), Some(Kind::Symbol(head)) if head.namespace.is_some())) { return false; }
    match head(form) {
        "defn" | "defn-" | "defmethod" | "extend-type" | "extend-protocol" | "deftype" | "defrecord" | "defprotocol" | "declare" => true,
        "def" => matches!(&form.kind, Kind::List(items) if !matches!(items[items.len() - 1].kind,
            Kind::List(_) | Kind::Vector(_) | Kind::Map(_) | Kind::Set(_))),
        _ => false,
    }
}
/// Whether a form only defines functions, which use most names later.
fn is_deferred(form: &Form) -> bool {
    matches!(head(form), "defn" | "defn-" | "defmethod" | "extend-type" | "extend-protocol" | "deftype" | "defrecord")
}
