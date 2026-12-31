//! Resolve and invoke compiled transformers at the analyzer's lexical call site.
use super::*;

impl MacroHost<'_> {
    fn fallback_expand(
        &mut self, form: &Form, context: ExpansionContext<'_>,
        on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<Form>, Diagnostic> {
        if self.fallback.is_none() { return Ok(None); }
        let result = self.fallback_step(form.span.clone(), true, |host| host.expand_with_handler(form, context, on_throw));
        // Context entry and restoration run outside the transformer's
        // own stage tracking. Fuel exhaustion there still belongs to this
        // source invocation. Keep cancellation and guest payloads intact.
        if result.is_err()
            && let Some(error) = self.invocation_error.take_if(|error| out_of_fuel(error))
        {
            return Err(Diagnostic {
                span: form.span.clone(),
                message: format!("Compiled macro expansion failed during isolated invocation: {error}"),
            });
        }
        result
    }
    pub(super) fn expand_form(
        &mut self,
        form: &Form,
        context: ExpansionContext<'_>,
        on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<Form>, Diagnostic> {
        let Kind::List(items) = &form.kind else {
            return Ok(None);
        };
        let Some(Form {
            kind: Kind::Symbol(name),
            ..
        }) = items.first()
        else {
            return Ok(None);
        };
        // A form that is evaluated again for a macro defines no macros, and
        // stays in the namespace it was in.
        if context.top_level && self.is_replaying()
            && (context.environment.resolves_bootstrap_name(context.phase, name, "defmacro")
                || crate::portable::source::namespace_change(form, context.environment, context.phase).is_some())
        {
            return Ok(Some(Form { span: form.span.clone(), metadata: vec![], kind: Kind::Nil }));
        }
        let inline_declaration = context.top_level && catalog(&self.catalog).inline_modules.last()
            .is_some_and(|module| context.origin.is_some_and(|origin| origin.same_input(&module.origin)));
        if inline_declaration
            && context.function_scopes.is_empty()
            && context.locals.is_empty()
            && context.fields.is_empty()
            && context
                .environment
                .resolves_bootstrap_name(context.phase, name, "defmacro")
        {
            if catalog(&self.catalog)
                .inline_modules
                .last()
                .is_some_and(|module| module.external)
            {
                return self.fallback_expand(form, context, on_throw);
            }
            self.define_inline_macro(form, context.environment, context.phase)
                .map_err(|error| Diagnostic {
                    span: form.span.clone(),
                    message: format!("Compiled local macro declaration failed: {}", reason(&error)),
                })?;
            return Ok(Some(Form {
                span: form.span.clone(),
                metadata: vec![],
                kind: Kind::Nil,
            }));
        }
        if name.namespace.is_none()
            && matches!(
                name.name.as_str(),
                "quote"
                    | "if"
                    | "do"
                    | "let"
                    | "let*"
                    | "loop"
                    | "loop*"
                    | "recur"
                    | "fn"
                    | "fn*"
                    | "def"
                    | "var"
                    | "defonce"
                    | "set!"
                    | "throw"
                    | "try"
                    | "new"
                    | "ns"
            )
        {
            return Ok(None);
        }
        let target = context
            .environment
            .resolve_source_macro(context.phase, name)
            .or_else(|| {
                // Standalone source definitions are registered in the host
                // before the Runtime snapshot has a macro-export entry.
                let own = (
                    context
                        .environment
                        .current_namespace(context.phase)
                        .to_owned(),
                    name.name.clone(),
                );
                (name.namespace.is_none() && catalog(&self.catalog).definitions.contains_key(&own))
                    .then_some(own)
            })
            .or_else(|| {
                bootstrap::NAMES.into_iter().find_map(|core_name| {
                    context
                        .environment
                        .resolves_bootstrap_name(context.phase, name, core_name)
                        .then(|| ("suss.core".into(), core_name.into()))
                })
            })
            .unwrap_or_else(|| {
                (
                    name.namespace
                        .as_deref()
                        .unwrap_or(context.environment.current_namespace(context.phase))
                        .into(),
                    name.name.clone(),
                )
            });
        let native = context.phase == self.session.phase()
            && (self.fallback.is_some()
                || context.origin.and_then(|origin| origin.native_owner())
                    == Some(self.session.native_owner()));
        let live_status = if native {
            match context.environment.native_macro_global(
                context.phase,
                &target.0,
                &target.1,
                self.session.native_owner(),
            ) {
                Some(global) => self
                    .session
                    .native_macro_enabled(&global)
                    .map_err(|error| binding_diagnostic(form, error))?,
                None => None,
            }
        } else {
            None
        };
        if live_status == Some(false)
            || (live_status.is_none()
                && context
                    .environment
                    .source_macro_overridden(context.phase, &target.0, &target.1))
        {
            return Ok(None);
        }
        let foreign = context
            .environment
            .macro_binding_owner(context.phase, &target.0, &target.1)
            .is_some_and(|owner| owner != self.session.native_owner());
        let function = if foreign {
            None
        } else {
            catalog(&self.catalog).definitions.get(&target).cloned()
        };
        let caller = context.environment.current_namespace(context.phase);
        let mut binding_override = false;
        let function = if native {
            if let Some(global) = context.environment.native_macro_global(
                context.phase,
                &target.0,
                &target.1,
                self.session.native_owner(),
            ) && (function.is_some() || live_status == Some(true))
            {
                self.session
                    .check_macro_access(&global, caller, form.span.clone())?;
                let selected = self
                    .session
                    .binding_value(&global)
                    .map_err(|error| binding_diagnostic(form, error))?;
                binding_override = match function.as_ref() {
                    Some(function) => !self
                        .session
                        .identical_values(function, &selected)
                        .map_err(|error| binding_diagnostic(form, error))?,
                    None => true,
                };
                Some(selected)
            } else {
                function
            }
        } else if let Some(original) = function {
            let global = crate::portable::resolve::Environment::default().declare_cell(
                self.session.phase(),
                &target.0,
                &target.1,
            )?;
            if self
                .session
                .native_macro_enabled(&global)
                .map_err(|error| binding_diagnostic(form, error))?
                == Some(false)
            {
                return Ok(None);
            }
            self.session
                .check_macro_access(&global, caller, form.span.clone())?;
            let selected = self
                .session
                .binding_value(&global)
                .map_err(|error| binding_diagnostic(form, error))?;
            binding_override = !self
                .session
                .identical_values(&original, &selected)
                .map_err(|error| binding_diagnostic(form, error))?;
            Some(selected)
        } else {
            None
        };
        let Some(function) = function else {
            if !self
                .fallback
                .as_ref()
                .is_some_and(|service| service.contains_source_macro(&target.0, &target.1))
            {
                return Ok(None);
            }
            return self.fallback_expand(form, context, on_throw);
        };
        let (mut caller_form_free, mut environment_free, mut compiler_catalog) = {
            let state = catalog(&self.catalog);
            (
                !binding_override && state.caller_form_free.contains(&target),
                !binding_override && state.environment_free.contains(&target),
                if binding_override {
                    None
                } else {
                    state.compiler_catalog_macros.get(&target).copied()
                },
            )
        };
        // A canonical caller Var owns its cell even when its function still
        // belongs to the isolated source Store. Authenticate the function,
        // rather than deriving its body proofs from the cell's owner.
        let mut imported_transformer = false;
        if native && binding_override {
            self.session
                .charge_host_work((target.0.len() + target.1.len()) as u64 * 4 + 32)
                .map_err(|error| binding_diagnostic(form, error))?;
            let proof = self
                .fallback
                .as_ref()
                .and_then(|service| service.source_macro_function_proofs(&target));
            if let Some(proof) = proof {
                let matches = self
                    .session
                    .matches_imported_function_root(&function, &proof.root)
                    .map_err(|error| binding_diagnostic(form, error))?;
                if matches {
                    caller_form_free = proof.caller_form_free;
                    environment_free = proof.environment_free;
                    compiler_catalog = proof.compiler_catalog;
                    imported_transformer = true;
                }
            }
        }
        if context.phase == crate::portable::resolve::Phase::Runtime {
            self.update_helpers(&target, context.environment, form.span.clone())?;
        }
        let native_owner = context.origin.and_then(|origin| origin.native_owner());
        let before = native.then(|| self.session.compilation_snapshot().environment);
        let mut stage = String::from("caller form provenance");
        let caller_namespace = context
            .environment
            .current_namespace(context.phase)
            .to_owned();
        let origin = context.origin;
        let inspecting = on_throw.is_some();
        let runtime = (context.phase == crate::portable::resolve::Phase::Runtime).then_some(context.environment);
        let result = crate::portable::expansion::invoke(
            &mut self.session,
            form,
            |session| -> Result<Option<Form>, SessionError> {
                trace_fuel(session, &target, "start")?;
                let mut meter = |work| {
                    session.charge_host_work(work).map_err(|error| Diagnostic {
                        span: form.span.clone(),
                        message: error.to_string(),
                    })
                };
                let caller_data = match context.origin {
                    Some(origin) => origin.macro_form_data_metered(form, &mut meter),
                    None => crate::portable::clone_form_metered(form, &mut meter),
                }
                .map_err(SessionError::Compile)?;
                trace_fuel(session, &target, "provenance")?;
                stage = "caller &form input transport".into();
                // Keep complete provenance for explicit arguments and &env. Only
                // the unused implicit parameter can be replaced with nil. Any
                // source expansion while compiling the body disables this proof.
                let quote = |session: &mut SessionHost<'_>, form: &Form| {
                    if let Some(owner) = native_owner {
                        self.bridge.quote_evaluation_ref(session, form, owner)
                    } else {
                        self.bridge.quote_ref(session, form)
                    }
                };
                let caller_form = if caller_form_free {
                    self.bridge.quote(
                        session,
                        Form {
                            span: form.span.clone(),
                            metadata: vec![],
                            kind: Kind::Nil,
                        },
                    )?
                } else {
                    quote(session, &caller_data)?
                };
                trace_fuel(session, &target, "caller-form")?;
                // A macro that cannot read &env receives nil instead of a
                // materialized analysis graph; nothing else can observe it.
                stage = "caller &env input transport".into();
                let mut owner_catalog = None;
                let mut arguments = vec![caller_form];
                if imported_transformer && !environment_free
                    && matches!(compiler_catalog, Some(CompilerCatalogMode::Full)) {
                    // Keep the analyzer graph shared. Sending the materialized
                    // catalog back through Form would expand every shared edge.
                    catalog(&self.catalog).environment_materializations += 1;
                    owner_catalog = Some(context);
                } else if environment_free {
                    arguments.push(self.bridge.quote(
                        session,
                        Form {
                            span: form.span.clone(),
                            metadata: vec![],
                            kind: Kind::Nil,
                        },
                    )?);
                } else {
                    catalog(&self.catalog).environment_materializations += 1;
                    let mut graph = AnalysisGraph::new(&self.bridge, session);
                    arguments.push(match compiler_catalog {
                        Some(CompilerCatalogMode::Full) => {
                            graph.expansion_with_compiler_catalog(context)?
                        }
                        Some(CompilerCatalogMode::RecordBindings) => {
                            graph.expansion_with_record_catalog(context)?
                        }
                        None if native_owner.is_some() => {
                            graph.native_evaluation_locals(context)?
                        }
                        None => graph.ordinary_expansion(context)?,
                    });
                }
                trace_fuel(session, &target, "caller-environment")?;
                let Kind::List(caller_items) = &caller_data.kind else {
                    unreachable!("matched macro call")
                };
                for (index, argument) in caller_items[1..].iter().enumerate() {
                    stage = format!("explicit argument {} input transport", index + 1);
                    arguments.push(quote(session, argument)?);
                }
                trace_fuel(session, &target, "arguments")?;
                let arguments = arguments.iter().collect::<Vec<_>>();
                stage = "caller namespace".into();
                let namespace = caller_namespace.as_str();
                let current_namespace = catalog(&self.catalog).macro_namespace.clone();
                if !native && current_namespace.as_deref() != Some(namespace) {
                    let object = catalog(&self.catalog)
                        .namespace_objects
                        .get(namespace)
                        .cloned();
                    let object = match object {
                        Some(object) => object,
                        None => {
                            let name = self.bridge.quote(
                                session,
                                Form {
                                    span: form.span.clone(),
                                    metadata: vec![],
                                    kind: Kind::Symbol(suss_reader::Symbol::new(namespace)),
                                },
                            )?;
                            let object =
                                session.invoke_compiler_root(&self.namespace_interner, &[&name])?;
                            catalog(&self.catalog)
                                .namespace_objects
                                .insert(namespace.to_owned(), object.clone());
                            object
                        }
                    };
                    session.invoke_compiler_root(&self.namespace_setter, &[&object])?;
                    catalog(&self.catalog).macro_namespace = Some(namespace.to_owned());
                }
                // A caller-owned macro can also be used while an ordinary source
                // dependency is compiled. Bind its call-site namespace temporarily;
                // the caller's root and a native eval's existing frame stay intact.
                let namespace_checkpoint = if native && native_owner.is_none() {
                    let object = catalog(&self.catalog)
                        .namespace_objects
                        .get(namespace)
                        .cloned();
                    let object = match object {
                        Some(object) => object,
                        None => {
                            let name = self.bridge.quote(
                                session,
                                Form {
                                    span: form.span.clone(),
                                    metadata: vec![],
                                    kind: Kind::Symbol(suss_reader::Symbol::new(namespace)),
                                },
                            )?;
                            let object =
                                session.invoke_compiler_root(&self.namespace_interner, &[&name])?;
                            catalog(&self.catalog)
                                .namespace_objects
                                .insert(namespace.to_owned(), object.clone());
                            object
                        }
                    };
                    Some(session.enter_compilation_namespace(&object)?)
                } else {
                    None
                };
                stage = "compiled macro invocation".into();
                enum Expansion {
                    Local(SessionValue),
                    Imported(Form),
                }
                let invocation = if imported_transformer {
                    session.invoke_imported_macro(&function, &arguments, owner_catalog,
                        inspecting, form.span.clone(), native_owner)
                        .map(|result| result.map(Expansion::Imported))
                } else {
                    crate::portable::expansion::transformer_result(
                        session.invoke(&function, &arguments), inspecting)
                        .map(|result| result.map(Expansion::Local))
                };
                let restoration = match &namespace_checkpoint {
                    Some(checkpoint) => session.leave_compilation_namespace(checkpoint),
                    None => Ok(()),
                };
                let result = match invocation {
                    Ok(value) => {
                        restoration?;
                        let Some(value) = value else { return Ok(None); };
                        value
                    }
                    Err(error) => {
                        if native || native_owner.is_some() {
                            return Err(error);
                        }
                        if let SessionError::Language(payload) = &error {
                            // The native accessor reads canonical exception storage;
                            // arbitrary thrown values return nil. Keep the original
                            // failure if extraction cannot produce a String.
                            if let Ok(message) =
                                session.invoke_compiler_root(&self.exception_message, &[payload])
                            {
                                if let Ok(Form {
                                    kind: Kind::String(ref units),
                                    ..
                                }) = self.bridge.read(session, &message, form.span.clone())
                                {
                                    return Err(SessionError::Compile(Diagnostic {
                                        span: form.span.clone(),
                                        message: String::from_utf16_lossy(units),
                                    }));
                                }
                            }
                        }
                        return Err(error);
                    }
                };
                trace_fuel(session, &target, "invoked")?;
                stage = "expanded result transport".into();
                let mut expanded = match (result, native_owner) {
                    (Expansion::Imported(form), _) => form,
                    (Expansion::Local(value), Some(owner)) => {
                        let expanded = session.read_native_evaluation(&self.bridge, &value, form.span.clone())?;
                        session.transport_expansion_constants(expanded, owner)?
                    }
                    (Expansion::Local(value), None) => self.bridge.read(session, &value, form.span.clone())?,
                };
                trace_fuel(session, &target, "decoded")?;
                restore_written_positions(&caller_data, &mut expanded, |work| {
                    session.charge_host_work(work)
                })?;
                crate::portable::expansion::record(
                    session,
                    &target.0,
                    &target.1,
                    origin,
                    &caller_data,
                    &expanded,
                )?;
                Ok(Some(expanded))
            },
        );
        if let Some(before) = before {
            let after = self.session.compilation_snapshot().environment;
            if before.source_generation() != after.source_generation() {
                self.native_effects.push((before, after));
            }
        }
        match result {
            Ok(value) => {
                if let (None, Some(handler)) = (&value, on_throw) {
                    handler(format!("Error expanding {}/{}", target.0, target.1));
                }
                Ok(value)
            }
            Err(error) => {
                let detail = match &error {
                    SessionError::Compile(diagnostic) if diagnostic.span == form.span => {
                        diagnostic.message.clone()
                    }
                    _ => error.to_string(),
                };
                let detail = if ["No method in multimethod", "No implementation of method"].iter().any(|missing| detail.contains(missing))
                    && let Some(reason) = runtime.and_then(|runtime| ExpansionHost::missing_extension(self, &target, runtime)) {
                    format!("{detail} ({reason})")
                } else { detail };
                let message = format!("Compiled macro expansion failed during {stage}: {detail}");
                if native || native_owner.is_some() {
                    self.invocation_error = Some(match error {
                        SessionError::Trap(trap) => SessionError::Trap(trap.context(format!(
                            "Compiled macro expansion failed during {stage} at bytes {:?}",
                            form.span
                        ))),
                        other => other,
                    });
                }
                Err(Diagnostic {
                    span: form.span.clone(),
                    message,
                })
            }
        }
    }
}

// The macro bridge transports metadata as ordinary maps, without byte spans.
// A form that keeps the start and end of an argument is that argument, so give
// it back its own span: errors then name its line, not the macro call's.
// Only elide unchanged reader entries. Recover written spans before filtering the
// reader's indexing keys. Use the reader's end coordinates so reordering or
// copying two equal arguments does not transfer annotations between them.
fn restore_written_positions(
    input: &Form,
    output: &mut Form,
    mut charge: impl FnMut(u64) -> Result<(), SessionError>,
) -> Result<(), SessionError> {
    fn coordinate(metadata: &[Form], end: bool) -> Option<(i64, i64)> {
        let mut line = None;
        let mut column = None;
        for prefix in metadata.iter().rev() {
            if let Kind::Map(entries) = &prefix.kind {
                for pair in entries.chunks_exact(2) {
                    if let (Kind::Keyword(key), Kind::Long(value)) = (&pair[0].kind, &pair[1].kind)
                    {
                        if key.namespace.is_none() {
                            match key.name.as_str() {
                                "end-line" if end => line = Some(*value),
                                "line" if !end => line = Some(*value),
                                "column" if !end => column = Some(*value),
                                "end-column" if end => column = Some(*value),
                                _ => (),
                            }
                        }
                    }
                }
            }
        }
        Some((line?, column?))
    }
    use crate::portable::hir::position_name;
    // Track the winning prefix per key. None denotes explicit metadata.
    // Remember the actual indexed value so a macro may replace a coordinate
    // while retaining all other entries from the original metadata map.
    let mut positions = std::collections::BTreeMap::new();
    let mut starts = std::collections::BTreeMap::new();
    let mut spans = std::collections::BTreeMap::new();
    let mut pending = vec![input];
    while let Some(node) = pending.pop() {
        charge(1 + node.metadata.len() as u64)?;
        if let Some(coord) = coordinate(&node.metadata, true) {
            if let Some(start) = coordinate(&node.metadata, false) {
                spans.insert((start, coord), &node.span);
                starts
                    .entry(start)
                    .and_modify(|old| *old = None)
                    .or_insert(Some(coord));
            }
            for prefix in node.metadata.iter().rev() {
                if let Some(name) = position_name(prefix) {
                    positions.insert((coord, name), (None, &prefix.span));
                }
                if let Kind::Map(entries) = &prefix.kind {
                    charge(entries.len() as u64)?;
                    for pair in entries.chunks_exact(2) {
                        if let Some(name) = position_name(&pair[0]) {
                            let indexed = (pair[0].span == prefix.span).then_some(&pair[1].kind);
                            positions.insert((coord, name), (indexed, &pair[0].span));
                        }
                    }
                }
            }
        }
        if let Kind::List(items) | Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) =
            &node.kind
        {
            pending.extend(items);
        }
    }
    let mut pending = vec![output];
    while let Some(node) = pending.pop() {
        charge(1 + node.metadata.len() as u64)?;
        if let (Some(start), Some(end)) = (coordinate(&node.metadata, false), coordinate(&node.metadata, true))
            && let Some(span) = spans.get(&(start, end))
        {
            node.span = (*span).clone();
        }
        // If a macro moved the end, match by an unambiguous start.
        let coord = coordinate(&node.metadata, true)
            .filter(|end| positions.contains_key(&(*end, "end-line")))
            .or_else(|| {
                starts
                    .get(&coordinate(&node.metadata, false)?)
                    .copied()
                    .flatten()
            });
        for prefix in &mut node.metadata {
            if let Kind::Map(entries) = &mut prefix.kind {
                charge(entries.len() as u64)?;
                for pair in entries.chunks_exact_mut(2) {
                    let Some(name) = position_name(&pair[0]) else {
                        continue;
                    };
                    match coord.and_then(|coord| positions.get(&(coord, name))) {
                        Some((Some(Kind::Long(old)), _)) if matches!(&pair[1].kind, Kind::Long(new) if new == old) => {
                            ()
                        }
                        Some((Some(Kind::String(old)), _)) if matches!(&pair[1].kind, Kind::String(new) if new == old) => {
                            ()
                        }
                        Some((None, span)) => pair[0].span = (*span).clone(),
                        // A new or modified annotation was written at this call.
                        _ => pair[0].span = prefix.span.start..prefix.span.start,
                    }
                }
            }
        }
        if let Kind::List(items) | Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) =
            &mut node.kind
        {
            pending.extend(items);
        }
    }
    Ok(())
}
/// An error to quote in another one, which has its own position.
pub(super) fn reason(error: &SessionError) -> String {
    match error {
        SessionError::Compile(diagnostic) => diagnostic.message.clone(),
        _ => error.to_string(),
    }
}
