//! Compilation requests, source lifetimes and artifact emission for the Macro host.
use super::*;

impl MacroHost<'_> {
    fn load_fallback_macro_namespace(&mut self, namespace: &str,
        policy: crate::portable::MacroReload, span: std::ops::Range<usize>,
    ) -> Result<Vec<String>, Diagnostic> {
        let service = self.fallback.clone().expect("native fallback service");
        let result = (|| {
            let before = self.session.compilation_snapshot().environment;
            let context = self.session.evaluation_math_context()?;
            let allowance = self.session.operation_fuel_remaining()?;
            let interrupt = self.session.host_work_interrupt();
            let owner = self.session.native_owner();
            let phase = self.session.phase();
            let loaded = crate::portable_session::suspended::scope(&mut self.session, ||
                service.load_source_namespace_for_caller(allowance, context, interrupt,
                    namespace, policy, owner, phase));
            // Preserve completed dependency publications even when a later
            // source form fails. Analysis must retain those live cell owners.
            let after = self.session.compilation_snapshot().environment;
            self.native_effects.push((before, after));
            let (result, spent) = loaded?;
            self.session.settle_nested_fuel(allowance, spent)?;
            result
        })();
        result.map_err(|error: SessionError| {
            let message = error.to_string();
            self.invocation_error = Some(error);
            Diagnostic { span, message }
        })
    }
}
impl ExpansionHost for MacroHost<'_> {
    fn intern_source_macro_var(&mut self, owner: u64, global: &crate::portable::resolve::Global,
        span: std::ops::Range<usize>) -> Result<Option<u64>, Diagnostic> {
        let key = (global.namespace().to_owned(), global.name().to_owned());
        self.session.charge_host_work((key.0.len() + key.1.len()) as u64 + 1)
            .map_err(|error| Diagnostic { span: span.clone(), message: error.to_string() })?;
        let known = catalog(&self.catalog).definitions.contains_key(&key);
        if !known {
            if self.fallback.is_some() {
                return self.fallback_step(span.clone(), false, |host| host.intern_source_macro_var(owner, global, span));
            }
            return Ok(None);
        }
        if owner == self.session.native_owner() { return Ok(Some(owner)); }
        // Pending source declarations still belong to their linking journal.
        // Do not publish them as successful caller roots before that boundary.
        let pending = catalog(&self.catalog).declaration_transactions.iter().any(|tx|
            tx.globals.iter().any(|g| g.namespace() == global.namespace() && g.name() == global.name()));
        let result = if pending {
            let source_owner = self.session.native_owner();
            self.session.admit_source_macro_var(owner, global).map(|()| Some(source_owner))
        } else {
            self.session.project_source_macro_var(owner, global, false).map(|()| Some(owner))
        };
        result.map_err(|error| {
            let message = error.to_string(); self.invocation_error = Some(error);
            Diagnostic { span, message }
        })
    }
    fn intern_native_var(&mut self, owner: u64, global: &crate::portable::resolve::Global,
        declaration: &Form, doc: Option<&[u16]>) -> Result<(), Diagnostic> {
        let result = if owner == self.session.native_owner() {
            self.session.intern_analyzed_var(global, declaration, doc)
        } else {
            Err(wasmtime::Error::msg("Native Var admission has a foreign owner").into())
        };
        result.map_err(|error| {
            let message = error.to_string();
            self.invocation_error = Some(error);
            Diagnostic { span: declaration.span.clone(), message }
        })
    }
    fn refresh_native_environment(&mut self, environment: &mut crate::portable::resolve::Environment, span: std::ops::Range<usize>) -> Result<(), Diagnostic> {
        for (before, after) in std::mem::take(&mut self.native_effects) {
            environment.apply_native_effects(&before, &after, &mut |work| {
                self.session.charge_host_work(work).map_err(|error| Diagnostic { span: span.clone(), message: error.to_string() })
            })?;
        }
        Ok(())
    }
    fn begin_declarations(&mut self) -> Result<(), Diagnostic> {
        if self.fallback.is_some() {
            let mut began = false;
            let result = self.fallback_step(0..0, false, |host| {
                host.begin_declarations()?;
                began = true;
                Ok(())
            });
            if let Err(error) = result {
                if began {
                    let _ = self.fallback.as_ref().unwrap().preparation_cleanup(|host| host.end_declarations(false));
                }
                return Err(error);
            }
        }
        catalog(&self.catalog).declaration_transactions.push(DeclarationTransaction::default());
        Ok(())
    }
    fn end_declarations(&mut self, commit: bool) -> Result<(), Diagnostic> {
        let mut transaction = catalog(&self.catalog).declaration_transactions.pop().expect("declaration transaction");
        let recorded = std::mem::take(&mut transaction.helpers);
        {
            let mut state = catalog(&self.catalog);
            if !commit {
                state.helpers.undo(recorded);
            } else {
                let state = &mut *state;
                match state.declaration_transactions.last_mut() {
                    Some(outer) => outer.helpers.append(recorded),
                    None => state.helpers.accept(recorded),
                }
            }
        }
        let local = if !commit {
            (|| {
                if let Some(checkpoint) = transaction.checkpoint {
                    let mut owned = Vec::new();
                    for global in &transaction.globals {
                        if self.session.source_root_staged(global)? == Some(true) { owned.push(global.clone()); }
                    }
                    self.restore_bindings(checkpoint, &owned)?;
                }
                for checkpoint in transaction.metadata.into_values() {
                    self.session.restore_var_metadata(checkpoint)?;
                }
                Ok(())
            })().map_err(|error: SessionError| Diagnostic { span: 0..0, message: error.to_string() })
        } else {
            (|| {
                for global in &transaction.globals {
                    let outer = catalog(&self.catalog).declaration_transactions.iter()
                        .any(|transaction| transaction.globals.contains(global));
                    if !outer && self.session.source_root_staged(global)?.is_some() {
                        self.session.mark_source_root(global, false)?;
                        self.session.mark_metadata_staged(global, false)?;
                    }
                }
                Ok(())
            })().map_err(|error: SessionError| Diagnostic { span: 0..0, message: error.to_string() })
        };
        let service = self.fallback.clone();
        // Read the journal while it is live, then always finish its cleanup,
        // including when collection or publication exhausts the allowance.
        let pending = if commit {
            if let Some(service) = &service {
                let result = (|| {
                    let allowance = self.session.operation_fuel_remaining()?;
                    let interrupt = self.session.host_work_interrupt();
                    let (result, spent) = crate::portable_session::suspended::scope(&mut self.session, ||
                        service.pending_source_bindings(allowance, interrupt))?;
                    self.session.settle_nested_fuel(allowance, spent)?;
                    result
                })();
                result.map_err(|error: SessionError| Diagnostic { span: 0..0, message: error.to_string() })
            } else { Ok(Vec::new()) }
        } else { Ok(Vec::new()) };
        let external = if let Some(service) = &service {
            service.preparation_cleanup(|host| host.end_declarations(commit))
        } else { Ok(()) };
        local.and(external)?;
        let pending = pending?;
        if let Some(service) = service {
            let result = (|| {
                let phase = self.session.phase();
                let environment = self.session.compilation_snapshot().environment;
                let mut targets = Vec::new();
                for (namespace, name) in pending {
                    self.session.charge_host_work((namespace.len() + name.len()) as u64 * 4 + 1)?;
                    // A native transformer may have reasserted this name after
                    // the source declaration was staged. That live owner wins.
                    if environment.macro_binding_owner(phase, &namespace, &name) == Some(service.source_owner()) {
                        targets.push(crate::portable::resolve::Environment::default()
                            .declare_cell(phase, &namespace, &name).map_err(SessionError::Compile)?);
                    }
                }
                if targets.is_empty() { return Ok(()); }
                let allowance = self.session.operation_fuel_remaining()?;
                let interrupt = self.session.host_work_interrupt();
                let owner = self.session.native_owner();
                let (result, spent) = crate::portable_session::suspended::scope(&mut self.session, ||
                    service.project_linked_source_bindings(allowance, interrupt, owner, &targets))?;
                self.session.settle_nested_fuel(allowance, spent)?;
                result
            })();
            result.map_err(|error: SessionError| Diagnostic { span: 0..0, message: error.to_string() })?;
        }
        Ok(())
    }
    fn begin_source_module(&mut self, forms: &[Form], origin: &crate::portable::SourceOrigin) -> Result<(), Diagnostic> {
        let external = self.fallback.is_some() && origin.native_owner().is_none();
        if external {
            let mut began = false;
            let result = self.fallback_step(0..0, false, |host| {
                host.begin_source_module(forms, origin)?;
                began = true;
                Ok(())
            });
            if let Err(error) = result {
                if began {
                    let _ = self.fallback.as_ref().unwrap().preparation_cleanup(|host| host.end_source_module());
                }
                return Err(error);
            }
        }
        let result = (|| {
        let mut declarations = Vec::new();
        let mut top_level_heads = BTreeMap::new();
        for form in forms {
            self.charge_expansion_work(1, form.span.clone())?;
            let Kind::List(items) = &form.kind else { continue };
            let Some(Form { kind: Kind::Symbol(head), .. }) = items.first() else { continue };
            self.charge_expansion_work((std::mem::size_of::<(usize, usize, suss_reader::Symbol)>() + head.name.len() + head.namespace.as_ref().map_or(0, String::len)) as u64, form.span.clone())?;
            top_level_heads.insert((form.span.start, form.span.end), head.clone());
            if head.name == "ns" && (head.namespace.is_none() || matches!(head.namespace.as_deref(), Some("suss.core" | "clojure.core" | "cljs.core"))) {
                declarations.push(crate::portable::clone_form_metered(form, &mut |work| self.charge_expansion_work(work, form.span.clone()))?);
            }
        }
        catalog(&self.catalog).inline_modules.push(InlineModule { external, declarations, active_declaration: None, top_level_heads, origin: origin.clone(), caller: None });
        Ok(())
        })();
        if result.is_err() && external {
            let _ = self.fallback.as_ref().unwrap().preparation_cleanup(|host| host.end_source_module());
        }
        result
    }
    fn end_source_module(&mut self) -> Result<(), Diagnostic> {
        let module = catalog(&self.catalog).inline_modules.pop().expect("source module scope");
        if module.external {
            return self.fallback.as_ref().expect("source module fallback").preparation_cleanup(|host| host.end_source_module());
        }
        if let Some(caller) = module.caller {
            self.enter_namespace(&caller).map_err(|error| Diagnostic { span: 0..0, message: error.to_string() })?;
        }
        Ok(())
    }
    fn defined(&mut self, form: &Form, defined: &[crate::portable::resolve::Global], namespace: &str,
        origin: &crate::portable::SourceOrigin) -> Result<(), Diagnostic> {
        match &self.fallback {
            Some(service) => service.preparation_cleanup(|host| host.defined(form, defined, namespace, origin)),
            None => { self.record_helpers(form, defined, namespace, origin); Ok(()) }
        }
    }
    fn expanded(&mut self, form: &Form, expanded: Option<&Form>, namespace: &str) {
        if !helpers::is_extending(form, expanded, namespace) { return; }
        match &self.fallback {
            Some(service) => { let _ = service.preparation_cleanup(|host| { host.expanded(form, expanded, namespace); Ok(()) }); }
            None => self.record_expansion(form, expanded, namespace),
        }
    }
    fn helpers_changed(&self) -> bool {
        match &self.fallback {
            Some(service) => service.preparation_read(|host| host.helpers_changed()),
            None => catalog(&self.catalog).helpers.need_update(),
        }
    }
    fn missing_extension(&mut self, target: &(String, String), runtime: &crate::portable::resolve::Environment) -> Option<String> {
        match self.fallback.clone() {
            Some(service) => service.preparation_cleanup(|host| Ok(host.missing_extension(target, runtime))).ok()?,
            None => MacroHost::missing_extension(self, target, runtime).ok()?,
        }
    }
    fn update_helpers(&mut self, target: &(String, String), runtime: &crate::portable::resolve::Environment,
        span: std::ops::Range<usize>) -> Result<(), Diagnostic> {
        // The language's own macros use nothing of a program.
        if target.0 == "suss.core" || !self.helpers_changed() { return Ok(()); }
        if self.fallback.is_some() {
            return self.fallback_step(span.clone(), true, |host| host.update_helpers(target, runtime, span));
        }
        let unusable = self.follow_changes(Some(target), runtime).and_then(|()| self.retry_helpers(target, runtime))
            .and_then(|()| self.unusable_helper(target, runtime));
        match unusable.map_err(|error| super::transformer::reason(&error)) {
            Ok(None) => Ok(()),
            Ok(Some(reason)) | Err(reason) => Err(Diagnostic { span, message: format!("Compiled macro expansion failed: {reason}") }),
        }
    }
    fn declared_macro_exports(&self, namespace: &str) -> Option<Vec<String>> {
        let mut names: BTreeSet<_> = catalog(&self.catalog).definitions.keys()
            .filter(|(ns, _)| ns == namespace).map(|(_, name)| name.clone()).collect();
        names.extend(self.session.native_macro_exports(namespace));
        if let Some(service) = &self.fallback {
            if let Some(external) = service.preparation_read(|host| host.declared_macro_exports(namespace)) {
                names.extend(external);
            }
        }
        Some(names.into_iter().collect())
    }
    fn macro_binding_owner(&self, namespace: &str, name: &str) -> Option<u64> {
        if catalog(&self.catalog).inline_modules.last().is_some_and(|module| module.external) {
            return self.fallback.as_ref().and_then(|service| service.preparation_read(|host| host.macro_binding_owner(namespace, name)));
        }
        if catalog(&self.catalog).definitions.contains_key(&(namespace.to_owned(), name.to_owned())) {
            return Some(self.session.native_owner());
        }
        self.fallback.as_ref().and_then(|service| service.preparation_read(|host| host.macro_binding_owner(namespace, name)))
    }
    fn private_macro(&self, namespace: &str, name: &str) -> Result<bool, Diagnostic> {
        if self.session.private_name(namespace, name)? {
            return Ok(true);
        }
        self.fallback.as_ref().map_or(Ok(false), |service| service.preparation_read(|host| host.private_macro(namespace, name)))
    }
    fn expansion_work_fuel(&self) -> u64 {
        self.session.compilation_work_allowance()
    }
    fn begin_expansion_request(&mut self, span: std::ops::Range<usize>) -> Result<(), Diagnostic> {
        self.session.begin_operation_budget().map_err(|error| Diagnostic {
            span,
            message: format!("Unable to start macro expansion budget: {error}"),
        })
    }
    fn end_expansion_request(&mut self) {
        self.session.end_operation_budget();
    }

    fn charge_expansion_work(&mut self, work: u64, span: std::ops::Range<usize>) -> Result<(), Diagnostic> {
        self.session.charge_host_work(work).map_err(|error| Diagnostic {
            span,
            message: format!("Macro expansion analysis budget exhausted: {error}"),
        })
    }

    fn emit_fragment(
        &mut self,
        function: &crate::portable::ir::Function,
        phase: crate::portable::resolve::Phase,
        forms: &[Form],
        origin: Option<&crate::portable::SourceOrigin>,
    ) -> Result<Vec<u8>, Diagnostic> {
        let dependencies = self.artifact_dependencies();
        // Source callers and their supplied service reuse the same bounded
        // byte cache, after effectful analysis, with the complete caller and
        // source dependency key. No initialized objects or expansions are cached.
        let cache = match &self.fallback {
            Some(service) => service.artifact_cache(),
            None => catalog(&self.catalog).artifact_cache.clone(),
        };
        let session = &mut self.session;
        cache.lock().unwrap_or_else(|error| error.into_inner()).emit_metered(
            function, phase, forms, origin, dependencies.as_deref(),
            &mut |work| session.charge_host_work(work).map_err(|error| Diagnostic {
                span: function.span.clone(),
                message: format!("Artifact preparation budget exhausted: {error}"),
            }),
        )
    }
    fn artifact_dependencies(&self) -> Option<Vec<(String, String)>> {
        if !catalog(&self.catalog).incomplete_sources.is_empty() {
            return None;
        }
        let mut dependencies = vec![(
            "bootstrap".into(),
            crate::portable::bootstrap::sha256(crate::portable::bootstrap::SOURCE.as_bytes()),
        )];
        dependencies.push((
            "record-factory-source".into(),
            crate::portable::bootstrap::sha256(crate::portable_record_factories::SOURCE.as_bytes()),
        ));
        dependencies.push((
            "record-label-source".into(),
            crate::portable::bootstrap::sha256(crate::portable_record_label::SOURCE.as_bytes()),
        ));
        dependencies.push((
            "record-protocol-facts-source".into(),
            crate::portable::bootstrap::sha256(
                crate::portable_record_protocol_facts::SOURCE.as_bytes(),
            ),
        ));
        dependencies.push((
            "record-emitter-source".into(),
            crate::portable::bootstrap::sha256(crate::portable_record_emitter::SOURCE.as_bytes()),
        ));
        dependencies.push((
            "record-public-source".into(),
            crate::portable::bootstrap::sha256(crate::portable_record_public::SOURCE.as_bytes()),
        ));
        dependencies.extend(
            catalog(&self.catalog).loaded_sources
                .iter()
                .map(|(name, source)| (format!("module:{name}"), source.clone())),
        );
        dependencies.extend(
            catalog(&self.catalog).declaration_sources
                .iter()
                .map(|((namespace, name), source)| {
                    (format!("macro:{namespace}/{name}"), source.clone())
                }),
        );
        dependencies.extend(catalog(&self.catalog).helpers.sources());
        if let Some(service) = &self.fallback {
            let external = service.preparation_read(|host| host.artifact_dependencies())?;
            dependencies.extend(external.into_iter().map(|(name, hash)| (format!("isolated:{name}"), hash)));
        }
        Some(dependencies)
    }

    fn supports_macro_imports(&self) -> bool {
        true
    }
    fn source_paths(&mut self, paths: &[std::path::PathBuf]) {
        self.session.set_source_paths(paths);
        if self.fallback.is_some() {
            if let Err(error) = self.fallback_step(0..0, false, |host| { host.source_paths(paths); Ok(()) }) {
                self.invocation_error = Some(SessionError::Compile(error));
            }
        }
    }
    fn refresh_macros(&mut self, active: bool) {
        catalog(&self.catalog).refreshed = active.then(Default::default);
    }
    fn load_macro_namespace(
        &mut self,
        namespace: &str,
        span: std::ops::Range<usize>,
    ) -> Result<Vec<String>, Diagnostic> {
        if self.fallback.is_some() {
            return self.load_fallback_macro_namespace(namespace, crate::portable::MacroReload::Once, span);
        }
        self.load_source_namespace(namespace, crate::portable::MacroReload::Once, None)
            .map_err(|error| Diagnostic {
                span,
                message: format!("Compiled macro namespace loading failed: {error}"),
            })
    }

    fn load_macro_namespace_with_policy(
        &mut self,
        namespace: &str,
        policy: crate::portable::MacroReload,
        span: std::ops::Range<usize>,
    ) -> Result<Vec<String>, Diagnostic> {
        if self.fallback.is_some() {
            return self.load_fallback_macro_namespace(namespace, policy, span);
        }
        self.load_source_namespace(namespace, policy, None)
            .map_err(|error| Diagnostic {
                span,
                message: format!("Compiled macro namespace loading failed: {error}"),
            })
    }
    fn expand(&mut self, form: &Form, context: ExpansionContext<'_>) -> Result<Option<Form>, Diagnostic> {
        self.expand_with_handler(form, context, None)
    }
    fn expand_with_handler(
        &mut self, form: &Form, context: ExpansionContext<'_>,
        on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<Form>, Diagnostic> {
        // Only a top-level expansion can extend something now.
        let namespace = (context.phase == crate::portable::resolve::Phase::Runtime
            && context.function_scopes.is_empty())
            .then(|| context.environment.current_namespace(context.phase).to_owned());
        if let Some(namespace) = &namespace { self.expanded(form, None, namespace); }
        let expanded = self.expand_form(form, context, on_throw)?;
        if let (Some(expanded), Some(namespace)) = (&expanded, namespace) { self.expanded(form, Some(expanded), &namespace); }
        // Release the catalog before scanning, which takes it again.
        let seen = catalog(&self.catalog).expanded_parameters;
        if let (Some(expanded), Some(mut seen)) = (&expanded, seen) {
            for (seen, name) in seen.iter_mut().zip(["&env", "&form"]) {
                *seen = *seen || mentions_parameter(expanded, name, &mut |work| self.session.charge_host_work(work))
                    .map_err(|error| Diagnostic { span: form.span.clone(), message: error.to_string() })?;
            }
            catalog(&self.catalog).expanded_parameters = Some(seen);
        }
        Ok(expanded)
    }
}
