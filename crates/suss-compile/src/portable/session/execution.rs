use crate::portable_session::gc::*;
use super::*;

impl SessionHost<'_> {
    /// Validate all artifacts before allocating bindings. Stage cell imports and
    /// instantiate all fragments before publishing declarations or executing eval.
    pub(super) fn install(
        &mut self,
        bytes: &[&[u8]],
        environment: Environment,
        cells: &[CellIdentity],
    ) -> Result<Vec<Instance>, SessionError> {
        compiler_state::install(
            &self.compiler, self.store.as_context_mut(), &self.engine,
            self.runtime, self.phase, bytes, environment, cells, &self.interrupt, self.evaluation.as_ref(),
        )
    }
    pub(super) fn eval_instance(&mut self, instance: Instance, input: bool) -> Result<SessionValue, SessionError> {
        let _namespace = self.evaluation_input_scope(input)?;
        let mut scope = RootScope::new(&mut self.store);
        let function = instance
            .get_func(&mut scope, "eval")
            .ok_or_else(|| wasmtime::Error::msg("Missing fragment eval"))?;
        call(
            &mut scope,
            self.runtime,
            function,
            &[],
            self.identity,
            &self.handles,
        )
    }
    /// Read an already-published root through its real live binding cell.
    /// Macro catalogs store the function root, separately from def's Var result.
    pub(crate) fn binding_value(&mut self, identity: &CellIdentity) -> Result<SessionValue, SessionError> {
        let cell = registry_lock(&self.compiler).cells.get(identity).copied()
            .ok_or_else(|| wasmtime::Error::msg("Missing published binding cell"))?;
        let mut roots = RootScope::new(&mut self.store);
        let get = self.runtime.get_func(&mut roots, "binding-get")
            .ok_or_else(|| wasmtime::Error::msg("Missing binding reader"))?;
        let value = cell.get(&mut roots).to_rooted(&mut roots)?;
        call(&mut roots, self.runtime, get, &[value], self.identity, &self.handles)
    }
    pub(crate) fn binding_root_value(&mut self, identity: &CellIdentity) -> Result<SessionValue, SessionError> {
        let cell = registry_lock(&self.compiler).cells.get(identity).copied()
            .ok_or_else(|| wasmtime::Error::msg("Missing published binding cell"))?;
        let mut roots = RootScope::new(&mut self.store);
        let cell_value = cell.get(&mut roots).to_rooted(&mut roots)?;
        let reference = cell_value.unwrap_anyref()
            .ok_or_else(|| wasmtime::Error::msg("Missing binding cell storage"))?;
        let structure = reference.rooted_struct(&mut roots)?
            .ok_or_else(|| wasmtime::Error::msg("Invalid binding cell storage"))?;
        let value = structure.rooted_field(&mut roots, 0)?;
        own(&mut roots, value, self.identity, &self.handles)
    }
    pub(crate) fn identical_rooted_value(&mut self, root: &OwnedRooted<AnyRef>, value: &SessionValue)
        -> Result<bool, SessionError> {
        self.check(value)?;
        let Some(value) = &value.value else { return Ok(false); };
        let mut roots = RootScope::new(&mut self.store);
        let root = root.to_rooted(&mut roots);
        let value = value.to_rooted(&mut roots);
        Ok(wasmtime::Rooted::ref_eq(&roots, &root, &value)?)
    }
    pub(crate) fn identical_values(&mut self, left: &SessionValue, right: &SessionValue) -> Result<bool, SessionError> {
        self.check(left)?;
        self.check(right)?;
        match (&left.value, &right.value) {
            (None, None) => Ok(true),
            (Some(left), Some(right)) => {
                let mut roots = RootScope::new(&mut self.store);
                let left = left.to_rooted(&mut roots);
                let right = right.to_rooted(&mut roots);
                Ok(wasmtime::Rooted::ref_eq(&roots, &left, &right)?)
            }
            _ => Ok(false),
        }
    }
    pub fn eval(&mut self, source: &str) -> Result<SessionValue, SessionError> {
        let inputs = self.compilation_snapshot().prepare_source(source, &mut portable::NoExpansion)?;
        self.eval_inputs(inputs, |_| Ok(()))
    }
    /// Evaluate host-authored source with access to built-in type internals,
    /// for core-internal structural tests. User input must use [`Self::eval`].
    #[doc(hidden)]
    pub fn eval_privileged(&mut self, source: &str) -> Result<SessionValue, SessionError> {
        let snapshot = self.compilation_snapshot();
        let prepared = portable::modules::prepare_privileged_input(
            source,
            &self.options.source_paths,
            &snapshot.environment,
            self.phase,
            &snapshot.provided,
        )
        .map_err(input_error)?;
        self.eval_prepared(prepared)
    }
    /// Publish only actual compiled macro roots owned by this phase Store.
    pub(crate) fn declare_macro_exports(
        &mut self,
        namespace: &str,
        names: &[String],
    ) -> Result<(), SessionError> {
        registry_lock(&self.compiler).environment
            .declare_macro_exports(self.phase, namespace, names)
            .map_err(SessionError::Compile)
    }
    /// Add trailing lookup roots without replacing existing compiled modules.
    pub fn append_source_paths(&mut self, paths: &[PathBuf]) {
        self.options.source_paths.extend_from_slice(paths);
    }
    pub(crate) fn take_reload(
        &self, forms: &mut [suss_reader::forms::Form],
    ) -> Result<Option<(Vec<String>, bool)>, SessionError> {
        portable::source::take_reload(forms, &registry_lock(&self.compiler).environment, self.phase)
            .map_err(SessionError::Compile)
    }
    /// Whether a loaded Var has this namespace and name.
    pub fn defines(&self, namespace: &str, name: &str) -> bool {
        let symbol = suss_reader::Symbol { namespace: Some(namespace.into()), name: name.into() };
        registry_lock(&self.compiler).environment.resolve(self.phase, &symbol, 0..0).is_ok()
    }
    /// The namespace and name that `symbol` denotes in the current namespace.
    pub fn qualify(&self, symbol: &suss_reader::Symbol) -> Option<(String, String)> {
        let compiler = registry_lock(&self.compiler);
        let environment = &compiler.environment;
        environment.resolve_source_macro(self.phase, symbol).or_else(|| {
            let binding = environment.resolve(self.phase, symbol, 0..0).ok()?;
            let global = binding.global();
            Some((global.namespace().to_owned(), global.name().to_owned()))
        }).or_else(|| {
            let namespace = symbol.namespace.as_deref()?;
            let target = environment.aliased_namespace(self.phase, namespace).unwrap_or(namespace);
            Some((target.to_owned(), symbol.name.clone()))
        })
    }
    pub(crate) fn set_source_paths(&mut self, paths: &[PathBuf]) {
        self.options.source_paths = paths.to_vec();
    }
    pub(crate) fn invalidate_source_modules(&mut self, identities: &[ModuleIdentity]) {
        for identity in identities {
            registry_lock(&self.compiler).provided.remove(identity);
        }
    }
    pub(crate) fn has_initialized_source_module(&self, identity: &ModuleIdentity) -> bool {
        registry_lock(&self.compiler).provided.contains(identity)
    }
    /// Called only after every form of this phase module has initialized.
    pub(crate) fn initialized_source_namespace(
        &mut self,
        namespace: &str,
    ) -> Result<(), SessionError> {
        registry_lock(&self.compiler).provided
            .insert(ModuleIdentity::new(self.phase, namespace).map_err(SessionError::Compile)?);
        Ok(())
    }
    pub(crate) fn binding_checkpoint(&mut self) -> Result<BindingCheckpoint, SessionError> {
        let code = registry_lock(&self.compiler);
        let mut values = BTreeMap::new();
        let mut scope = RootScope::new(&mut self.store);
        for (identity, global) in code.cells.iter() {
            let cell = global
                .get(&mut scope).to_rooted(&mut scope)?
                .unwrap_anyref()
                .unwrap()
                .rooted_struct(&mut scope)?
                .unwrap();
            let value = cell
                .rooted_field(&mut scope, 0)?
                .unwrap_anyref()
                .map(|value| value.to_owned_rooted(&mut scope))
                .transpose()?;
            let bound = cell.rooted_field(&mut scope, 1)?.unwrap_i32();
            values.insert(identity.clone(), (value, bound));
        }
        Ok(BindingCheckpoint {
            environment: code.environment.clone(),
            values,
        })
    }
    // Native-only checkpoint advancement for a completed source dependency.
    // The caller reserves journal work before invoking the definition. No
    // guest callbacks or source replay occur under the metadata guard here.
    pub(crate) fn advance_binding_checkpoint(&mut self, checkpoint: &mut BindingCheckpoint,
        identity: &CellIdentity) -> Result<(), SessionError> {
        let code = registry_lock(&self.compiler);
        let global = code.cells.get(identity).copied()
            .ok_or_else(|| wasmtime::Error::msg("Completed source binding is missing"))?;
        let mut roots = RootScope::new(&mut self.store);
        let cell = global.get(&mut roots).to_rooted(&mut roots)?.unwrap_anyref().unwrap().rooted_struct(&mut roots)?.unwrap();
        let value = cell.rooted_field(&mut roots, 0)?.unwrap_anyref()
            .map(|value| value.to_owned_rooted(&mut roots)).transpose()?;
        let flags = cell.rooted_field(&mut roots, 1)?.unwrap_i32();
        checkpoint.values.insert(identity.clone(), (value, flags));
        checkpoint.environment.advance_declarations(&code.environment, std::slice::from_ref(identity), self.phase);
        Ok(())
    }
    pub(crate) fn source_root_staged(&mut self, identity: &CellIdentity)
        -> Result<Option<bool>, SessionError> {
        if identity.phase() != self.phase { return Err(SessionError::ForeignValue); }
        let global = registry_lock(&self.compiler).cells.get(identity).copied();
        let Some(global) = global else { return Ok(None); };
        let mut roots = RootScope::new(&mut self.store);
        let cell = global.get(&mut roots).to_rooted(&mut roots)?.unwrap_anyref().unwrap().rooted_struct(&mut roots)?.unwrap();
        Ok(Some(cell.rooted_field(&mut roots, 1)?.unwrap_i32() & runtime_abi::CELL_STAGED_ROOT != 0))
    }
    pub(crate) fn mark_source_root(&mut self, identity: &CellIdentity, staged: bool)
        -> Result<(), SessionError> {
        if identity.phase() != self.phase { return Err(SessionError::ForeignValue); }
        let global = registry_lock(&self.compiler).cells.get(identity).copied()
            .ok_or_else(|| wasmtime::Error::msg("Missing staged source binding"))?;
        let mut roots = RootScope::new(&mut self.store);
        let cell = global.get(&mut roots).to_rooted(&mut roots)?.unwrap_anyref().unwrap().rooted_struct(&mut roots)?.unwrap();
        let flags = cell.rooted_field(&mut roots, 1)?.unwrap_i32();
        let flags = if staged { flags | runtime_abi::CELL_STAGED_ROOT } else { flags & !runtime_abi::CELL_STAGED_ROOT };
        cell.set_field(&mut roots, 1, Val::I32(flags))?;
        Ok(())
    }
    // A prior language write becomes the rollback baseline before another
    // compiler declaration can overwrite it. Existing declaration facts remain
    // the checkpoint's facts; a newly exposed binding adopts its actual facts.
    pub(crate) fn advance_runtime_root_checkpoint(&mut self, checkpoint: &mut BindingCheckpoint,
        identity: &CellIdentity) -> Result<bool, SessionError> {
        let code = registry_lock(&self.compiler);
        let Some(global) = code.cells.get(identity).copied() else { return Ok(false); };
        let introduced = !checkpoint.environment.has_binding(self.phase, identity.namespace(), identity.name());
        let mut roots = RootScope::new(&mut self.store);
        let cell = global.get(&mut roots).to_rooted(&mut roots)?.unwrap_anyref().unwrap().rooted_struct(&mut roots)?.unwrap();
        let value = cell.rooted_field(&mut roots, 0)?.unwrap_anyref()
            .map(|value| value.to_owned_rooted(&mut roots)).transpose()?;
        let flags = cell.rooted_field(&mut roots, 1)?.unwrap_i32();
        checkpoint.values.insert(identity.clone(), (value, flags));
        if introduced {
            checkpoint.environment.advance_declarations(&code.environment, std::slice::from_ref(identity), self.phase);
        }
        Ok(introduced)
    }
    pub(crate) fn restore_bindings(
        &mut self,
        checkpoint: BindingCheckpoint,
        globals: &[CellIdentity],
    ) -> Result<(), SessionError> {
        let mut scope = RootScope::new(&mut self.store);
        for identity in globals {
            if let Some(global) = registry_lock(&self.compiler).cells.get(identity).copied() {
                let cell = global
                    .get(&mut scope).to_rooted(&mut scope)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut scope)?
                    .unwrap();
                // A frame that held the cell since the checkpoint may still be
                // reachable from a saved context, so the cell stays dynamic.
                let current = cell.rooted_field(&mut scope, 1)?.unwrap_i32();
                let dynamic = current & crate::runtime_abi::CELL_DYNAMIC;
                let metadata = current & crate::runtime_abi::CELL_STAGED_METADATA;
                if let Some((value, bound)) = checkpoint.values.get(identity) {
                    let value = Val::from(value.as_ref().map(|value| value.to_rooted(&mut scope)));
                    cell.set_field(&mut scope, 0, value)?;
                    cell.set_field(&mut scope, 1, Val::I32((*bound & !crate::runtime_abi::CELL_STAGED_METADATA) | dynamic | metadata))?;
                } else {
                    cell.set_field(&mut scope, 0, Val::AnyRef(None))?;
                    cell.set_field(&mut scope, 1, Val::I32(dynamic | metadata))?;
                }
            }
        }
        registry_lock(&self.compiler).environment
            .restore_declarations(&checkpoint.environment, globals, self.phase);
        // Keep initialized dependency cells/modules and resident code. Unpublished
        // fresh cells remain unbound and reusable under their stable identity.
        Ok(())
    }
    pub(crate) fn compilation_snapshot(&self) -> CompilationSnapshot {
        let code = registry_lock(&self.compiler);
        let mut environment = code.environment.clone();
        environment.native_compilation_owner = Some(self.identity);
        CompilationSnapshot {
            environment,
            native_owner: Some(self.identity),
            phase: self.phase,
            source_paths: self.options.source_paths.clone(),
            provided: code.available_namespaces(),
        }
    }
    pub(crate) fn reserve_source_identities(&mut self, prepared: &Environment) {
        registry_lock(&self.compiler).environment.reserve_prepared_identities(prepared);
    }
    pub(crate) fn publish_source_catalog(&mut self, environment: Environment) {
        registry_lock(&self.compiler).environment = environment;
    }
    pub fn eval_with_macros(
        &mut self,
        source: &str,
        expander: &mut dyn portable::ExpansionHost,
    ) -> Result<SessionValue, SessionError> {
        self.eval_input_with_macros(expander, |snapshot, expander| {
            snapshot.prepare_source(source, expander)
        }).map(|(value, _)| value)
    }
    /// Reader and REPL inputs share the caller's live macro authority while
    /// retaining their own source spans and definition-result presentation.
    pub(crate) fn eval_input_with_macros(
        &mut self,
        expander: &mut dyn portable::ExpansionHost,
        prepare: impl FnOnce(&CompilationSnapshot, &mut dyn portable::ExpansionHost)
            -> Result<Vec<super::inputs::StagedInput>, SessionError>,
    ) -> Result<(SessionValue, Option<portable::hir::ResultDefinition>), SessionError> {
        let recorded = expander.helper_revision();
        let (prepared, preparation) = self.prepare_source_input(expander, prepare)?;
        let mut preparation = Some(preparation);
        let definitions = self.new_definitions(expander, recorded);
        let definition = prepared.last().and_then(|step| step.input.fragment.definition.clone());
        let outcome = self.eval_inputs(prepared, |session| {
            session.finish_source_input(preparation.take().expect("source preparation"), expander, true)
        });
        let cleanup = match preparation {
            Some(preparation) => self.finish_source_input(preparation, expander, false),
            None => Ok(()),
        };
        self.settle_definitions(expander, definitions, outcome.is_err())?;
        match outcome { Err(error) => Err(error), Ok(value) => { cleanup?; Ok((value, definition)) } }
    }
    /// What an accepted input is about to define, for macros that use it.
    pub(crate) fn new_definitions(&mut self, expander: &dyn portable::ExpansionHost, recorded: u64) -> NewDefinitions {
        let names = expander.redefined(recorded).into_iter()
            .map(|(key, multimethod)| (self.await_root(&key, true).unwrap_or(false), key, multimethod)).collect();
        NewDefinitions { recorded, names, outer: std::mem::take(&mut self.module_progress) }
    }
    /// An input finished. Macros keep what a failed one did not get to define.
    pub(crate) fn settle_definitions(&mut self, expander: &mut dyn portable::ExpansionHost, definitions: NewDefinitions, failed: bool)
        -> Result<(), SessionError> {
        let modules = std::mem::replace(&mut self.module_progress, definitions.outer);
        let mut input = portable::FailedInput { modules, kept: Vec::new() };
        for (outer, key, multimethod) in definitions.names {
            // An input around this one may still wait for the same name.
            let awaited = self.await_root(&key, outer);
            if !failed { continue; }
            let value = self.bound_root(&key).filter(|value| !multimethod || value.value.is_some());
            if awaited == Some(true) || value.is_none() { input.kept.push(key); }
        }
        if !failed { expander.settle_helpers(definitions.recorded, None); return Ok(()); }
        expander.settle_helpers(definitions.recorded, Some(&input));
        Ok(())
    }
    /// Set whether an input is about to define a name, and return what it was.
    /// A name without a cell has no value either.
    fn await_root(&mut self, (namespace, name): &(String, String), awaited: bool) -> Option<bool> {
        let global = portable::resolve::Environment::default().declare_cell(self.phase, namespace, name).ok()?;
        let cell = registry_lock(&self.compiler).cells.get(&global).copied()?;
        let mut roots = RootScope::new(&mut self.store);
        let cell = cell.get(&mut roots).to_rooted(&mut roots).ok()?.unwrap_anyref()?.rooted_struct(&mut roots).ok()??;
        let flags = cell.rooted_field(&mut roots, 1).ok()?.unwrap_i32();
        let changed = if awaited { flags | runtime_abi::CELL_AWAITED } else { flags & !runtime_abi::CELL_AWAITED };
        cell.set_field(&mut roots, 1, Val::I32(changed)).ok()?;
        Some(flags & runtime_abi::CELL_AWAITED != 0)
    }
    fn bound_root(&mut self, (namespace, name): &(String, String)) -> Option<SessionValue> {
        let global = portable::resolve::Environment::default().declare_cell(self.phase, namespace, name).ok()?;
        let cell = registry_lock(&self.compiler).cells.get(&global).copied()?;
        let bound = {
            let mut roots = RootScope::new(&mut self.store);
            let cell = cell.get(&mut roots).to_rooted(&mut roots).ok()?.unwrap_anyref()?.rooted_struct(&mut roots).ok()??;
            cell.rooted_field(&mut roots, 1).ok()?.unwrap_i32() & runtime_abi::CELL_BOUND != 0
        };
        if bound { self.binding_root_value(&global).ok() } else { None }
    }
    pub(crate) fn prepare_source_input<T>(
        &mut self,
        expander: &mut dyn portable::ExpansionHost,
        prepare: impl FnOnce(&CompilationSnapshot, &mut dyn portable::ExpansionHost)
            -> Result<T, SessionError>,
    ) -> Result<(T, SourcePreparation), SessionError> {
        let _memory = crate::portable::memory::operation().map_err(SessionError::Compile)?;
        self.attach_expander(expander);
        let operation = expander.persistent_macro_context()
            .and_then(|context| context.downcast_ref::<crate::portable_macros::MacroService>())
            .map(crate::portable_macros::MacroService::operation);
        if operation.is_some() && self.evaluation.is_some() && self.local_macro_authority().is_none() {
            if !self.store.is_borrowed() && self.operation_budget_depth.load(Ordering::SeqCst) == 0 {
                self.budget()?;
                self.store.set_fuel(expander.expansion_work_fuel())?;
            }
            let profile = self.reentry_profile();
            profile.bind(self.store.as_context_mut()).ensure_source_macro_authority()?;
        }
        if let Some(authority) = self.local_macro_authority() {
            // Source input retains separate compile and runtime allowances.
            // A borrowed reentrant entry instead inherits its active budget.
            if !self.store.is_borrowed() && self.operation_budget_depth.load(Ordering::SeqCst) == 0 {
                self.budget()?;
                self.store.set_fuel(expander.expansion_work_fuel())?;
            }
            let profile = self.reentry_profile();
            let prepared = {
                let view = profile.bind(self.store.as_context_mut());
                authority.bind(view).prepare_native_input(prepare)?
            };
            return Ok((prepared, SourcePreparation { authority: Some(authority), _operation: operation }));
        }
        expander.begin_declarations().map_err(SessionError::Compile)?;
        let snapshot = self.compilation_snapshot();
        if !self.store.is_borrowed() && self.operation_budget_depth.load(Ordering::SeqCst) == 0 {
            self.budget()?;
            self.store.set_fuel(expander.expansion_work_fuel())?;
        }
        let profile = self.reentry_profile();
        let mut view = profile.bind(self.store.as_context_mut());
        let prepared = suspended::scope(&mut view, || prepare(&snapshot, expander));
        match prepared {
            Ok(prepared) => Ok((prepared, SourcePreparation { authority: None, _operation: operation })),
            Err(error) => { let _ = expander.end_declarations(false); Err(error) }
        }
    }
    pub(crate) fn finish_source_input(
        &mut self,
        preparation: SourcePreparation,
        expander: &mut dyn portable::ExpansionHost,
        commit: bool,
    ) -> Result<(), SessionError> {
        match &preparation.authority {
            Some(authority) => {
                let profile = self.reentry_profile();
                authority.bind(profile.bind(self.store.as_context_mut())).finish_native_source(commit)
            }
            None => expander.end_declarations(commit).map_err(SessionError::Compile),
        }
    }
    /// Compile reader or expanded forms through the ordinary phase/module pipeline.
    /// No source printing/rereading, initializer replay or host interpretation.
    pub fn eval_forms(
        &mut self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
    ) -> Result<SessionValue, SessionError> {
        let inputs = self.compilation_snapshot().prepare_inputs(forms, span, &mut portable::NoExpansion, None)?;
        self.eval_inputs(inputs, |_| Ok(()))
    }
    pub(crate) fn eval_prepared(
        &mut self,
        prepared: portable::modules::PreparedInput,
    ) -> Result<SessionValue, SessionError> {
        self.eval_prepared_linked(prepared, &mut false)
    }
    pub(crate) fn eval_prepared_linked(
        &mut self, prepared: portable::modules::PreparedInput, linked: &mut bool,
    ) -> Result<SessionValue, SessionError> {
        self.eval_prepared_with_link(prepared, linked, |_| Ok(()))
    }
    /// Finish source declaration journals at publication, before any dependency
    /// initializer or Runtime work can wait on another compiler operation.
    pub(crate) fn eval_prepared_with_link(
        &mut self,
        prepared: portable::modules::PreparedInput,
        linked: &mut bool,
        on_link: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<SessionValue, SessionError> {
        self.eval_prepared_callbacks(prepared, linked, on_link, |_| Ok(()))
    }
    pub(crate) fn eval_prepared_for_macro(
        &mut self, prepared: portable::modules::PreparedInput,
        on_input: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<SessionValue, SessionError> {
        self.eval_prepared_callbacks(prepared, &mut false, |_| Ok(()),
            on_input)
    }
    pub(super) fn eval_prepared_callbacks(
        &mut self, prepared: portable::modules::PreparedInput, linked: &mut bool,
        on_link: impl FnOnce(&mut Self) -> Result<(), SessionError>,
        on_input: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<SessionValue, SessionError> {
        let PreparedFragment {
            wasm,
            environment,
            cells,
            ..
        } = prepared.fragment;
        self.budget()?;
        let mut bytes: Vec<_> = prepared
            .modules
            .iter()
            .map(|module| module.wasm.as_slice())
            .collect();
        bytes.push(&wasm);
        let mut instances = self.install(&bytes, environment, &cells)?;
        *linked = true;
        on_link(self)?;
        let input = instances.pop().unwrap();
        self.initialize_modules(prepared.modules, instances)?;
        on_input(self)?;
        self.eval_instance(input, true)
    }
}
