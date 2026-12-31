//! Stage a whole interactive submission before running any initializer.
//! Each top-level ns starts a new fragment with its own aliases and imports.
use super::*;
use portable::modules::PreparedInput;

pub(crate) struct StagedInput {
    pub input: PreparedInput,
    pub publication: Option<portable::resolve::Publication>,
}

impl CompilationSnapshot {
    pub(crate) fn new(
        environment: Environment,
        phase: Phase,
        source_paths: Vec<PathBuf>,
        provided: BTreeSet<ModuleIdentity>,
    ) -> Self {
        Self {
            environment,
            native_owner: None,
            phase,
            source_paths,
            provided,
        }
    }
    pub(crate) fn prepare_source(
        &self,
        source: &str,
        expander: &mut dyn portable::ExpansionHost,
    ) -> Result<Vec<StagedInput>, SessionError> {
        let mut request = portable::ExpansionRequest::new(expander, 0..source.len())
            .map_err(SessionError::Compile)?;
        let forms = crate::portable::memory::read_forms(
            source,
            Some(&mut |work| {
                portable::ExpansionHost::charge_expansion_work(&mut request, work, 0..source.len())
                    .map_err(|error| suss_reader::ParseError {
                        message: error.message,
                        span: error.span,
                        expected: vec![],
                    })
            }),
        )
        .map_err(|error| {
            SessionError::Compile(Diagnostic {
                span: error.span,
                message: error.message,
            })
        })?;
        portable::ExpansionHost::charge_expansion_work(
            &mut request,
            source.len() as u64,
            0..source.len(),
        )
        .map_err(SessionError::Compile)?;
        let prepared = self.prepare_inputs(
            forms,
            0..source.len(),
            &mut request,
            Some(&portable::SourceOrigin::new(source, None)),
        )?;
        drop(request);
        Ok(prepared)
    }
    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }
    pub(crate) fn prepare_with_origin(
        &self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<portable::modules::PreparedInput, SessionError> {
        portable::modules::prepare_input_forms_with_origin(
            forms,
            span,
            &self.source_paths,
            &self.environment,
            self.phase,
            &self.provided,
            expander,
            origin,
        )
        .map_err(input_error)
    }

    /// Prepare an input. A macro that one of its top-level forms defines can be
    /// used in the later ones.
    pub(super) fn prepare_inputs(
        &self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<Vec<StagedInput>, SessionError> {
        let Some(origin) = origin else { return self.prepare_chunks(forms, span, expander, None) };
        let origin = origin.continued();
        expander.begin_source_module(&origin).map_err(SessionError::Compile)?;
        let result = self.prepare_chunks(forms, span, expander, Some(&origin));
        let cleanup = expander.end_source_module().map_err(SessionError::Compile);
        match result { Err(error) => Err(error), Ok(inputs) => { cleanup?; Ok(inputs) } }
    }
    fn prepare_chunks(
        &self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<Vec<StagedInput>, SessionError> {
        // Let the ordinary single-fragment path do its own conditional
        // selection unless the input can actually change namespace mid-way.
        use suss_reader::forms::Kind;
        if !forms.iter().enumerate().any(|(i, form)| {
            matches!(form.kind, Kind::SplicingConditional(_))
                || (i != 0
                    && (portable::source::starts_input(form)
                        || matches!(form.kind, Kind::Conditional(_))))
        }) {
            if let Some(form) = forms.first().filter(|form| portable::source::starts_namespace(form)) {
                expander.declare_source_namespace(form).map_err(SessionError::Compile)?;
            }
            let mut input = self.prepare_with_origin(forms, span.clone(), expander, origin)?;
            let rest = std::mem::take(&mut input.fragment.rest);
            let mut inputs = vec![StagedInput { input, publication: None }];
            if !rest.is_empty() {
                let mut snapshot = self.clone();
                snapshot.advance(&inputs[0].input)?;
                let origin = origin.map(portable::SourceOrigin::detached);
                snapshot.stage_chunks(rest, span, expander, origin.as_ref(), &mut inputs)?;
            }
            return Ok(inputs);
        }
        let mut request = portable::ExpansionRequest::new(expander, span.clone())
            .map_err(SessionError::Compile)?;
        let selected = suss_reader::forms::resolve_conditionals_metered(forms, &mut |work| {
            portable::ExpansionHost::charge_expansion_work(&mut request, work, span.clone())
                .map_err(|error| suss_reader::ParseError {
                    message: error.message,
                    span: error.span,
                    expected: vec![],
                })
        })
        .map_err(|error| {
            SessionError::Compile(Diagnostic {
                span: error.span,
                message: error.message,
            })
        })?;
        let mut inputs = Vec::new();
        self.clone().stage_chunks(selected, span, &mut request, origin, &mut inputs)?;
        Ok(inputs)
    }
    /// Each change of namespace starts a new fragment, also in a `do`.
    fn stage_chunks(
        &mut self, forms: Vec<suss_reader::forms::Form>, span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost, origin: Option<&portable::SourceOrigin>,
        inputs: &mut Vec<StagedInput>,
    ) -> Result<(), SessionError> {
        let mut forms = std::collections::VecDeque::from(forms);
        let mut origin = origin.cloned();
        loop {
            let mut chunk = Vec::new();
            while let Some(form) = forms.pop_front_if(|form| chunk.is_empty() || !portable::source::starts_input(form)) {
                chunk.push(form);
            }
            if let Some(form) = chunk.first().filter(|form| portable::source::starts_namespace(form)) {
                expander.declare_source_namespace(form).map_err(SessionError::Compile)?;
            }
            let mut staged = self.stage_input(chunk, span.clone(), expander, origin.as_ref())?;
            if !staged.input.fragment.rest.is_empty() { origin = origin.map(|origin| origin.detached()); }
            for form in std::mem::take(&mut staged.input.fragment.rest).into_iter().rev() { forms.push_front(form); }
            inputs.push(staged);
            if forms.is_empty() { return Ok(()); }
        }
    }

    // Scripts and multi-namespace submissions compile against a staged
    // snapshot. At execution, publish just the changes introduced here so
    // earlier initializers can add new declarations via eval.
    pub(super) fn stage_input(
        &mut self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<StagedInput, SessionError> {
        let mut selected = self.clone();
        let origin = origin.map(portable::SourceOrigin::continued);
        let capture = self
            .native_owner
            .map(|_| selected.environment.begin_publication());
        let mut input = selected.prepare_with_origin(forms, span.clone(), expander, origin.as_ref())?;
        input.fragment.environment.clear_publication();
        let publication = capture.map(|capture| capture.finish());
        if let Some(publication) = &publication {
            publication
                .charge(&mut |work| expander.charge_expansion_work(work, span.clone()))
                .map_err(SessionError::Compile)?;
        }
        self.advance(&input)?;
        Ok(StagedInput { input, publication })
    }
    /// Later forms see what `input` declares.
    fn advance(&mut self, input: &PreparedInput) -> Result<(), SessionError> {
        self.environment = input.fragment.environment.clone();
        self.provided
            .extend(input.modules.iter().map(|module| module.identity.clone()));
        if let Some(identity) = input.session_namespace(self.phase)? {
            self.provided.insert(identity);
        }
        Ok(())
    }
}

impl PreparedInput {
    // A catalog entry or an in-ns switch alone cannot satisfy require.
    pub(super) fn session_namespace(
        &self,
        phase: Phase,
    ) -> Result<Option<ModuleIdentity>, SessionError> {
        self.fragment
            .namespace_directive
            .as_ref()
            .map(|_| {
                ModuleIdentity::new(phase, self.fragment.environment.current_namespace(phase))
                    .map_err(SessionError::Compile)
            })
            .transpose()
    }
}

impl SessionHost<'_> {
    pub(super) fn eval_inputs(
        &mut self,
        inputs: Vec<StagedInput>,
        on_link: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<SessionValue, SessionError> {
        // A namespace switch does not begin another evaluation request.
        let _budget = self.operation_budget_scope()?;
        if inputs.len() > 1 {
            let bytes = inputs.iter().flat_map(|StagedInput { input, .. }| {
                input
                    .modules
                    .iter()
                    .map(|module| module.wasm.as_slice())
                    .chain(std::iter::once(input.fragment.wasm.as_slice()))
            });
            let resident = registry_lock(&self.compiler).artifact_bytes;
            portable::memory::resident(resident, bytes).map_err(SessionError::Compile)?;
        }
        let mut link = Some(on_link);
        let mut result = None;
        if let Some(last) = inputs.last().filter(|entry| entry.publication.is_some()) {
            self.reserve_source_identities(&last.input.fragment.environment);
        }
        for StagedInput {
            mut input,
            publication,
        } in inputs
        {
            let namespace = input.session_namespace(self.phase)?;
            if let Some(publication) = publication {
                let mut environment = self.compilation_snapshot().environment;
                let mut meter = |work| self.charge_host_work(work);
                publication.apply_catalog(&mut environment, &mut meter)?;
                publication.apply_runtime(&mut environment, &mut meter)?;
                input.fragment.environment = environment;
            }
            let value = self.eval_prepared_with_link(input, &mut false, |session| {
                link.take().map_or(Ok(()), |link| link(session))
            })?;
            if let Some(identity) = namespace {
                registry_lock(&self.compiler).declare_inline(identity);
            }
            result = Some(value);
        }
        Ok(result.expect("empty source still compiles a nil fragment"))
    }
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    use super::*;
    use portable::memory::Policy;

    #[test]
    fn session_namespaces_share_fuel_and_reject_oversize_inputs_before_publication() {
        let mut session = Session::new_repl().unwrap();
        let chunk = "(ns measured) (loop [i 500] (if (zero? i) 1 (recur (dec i))))";
        let bytes = session.stats().resident_artifact_bytes;
        session.eval(chunk).unwrap();
        let size = session.stats().resident_artifact_bytes - bytes;
        let resident = session.stats().resident_artifact_bytes;
        let first = chunk.replace("measured", "provider");
        let second = chunk.replace("measured", "consumer");
        let full = format!("{first} {second}");
        let small = Policy {
            resident_bytes: resident + size + size / 2,
            ..Policy::default()
        };
        let (denied, _) = small.measure(|| session.eval(&full));
        let error = denied.err().expect("two chunks exceed the resident limit");
        assert!(
            error.to_string().contains("resident code memory admission"),
            "{error}"
        );
        assert_eq!(session.stats().resident_artifact_bytes, resident);
        assert_eq!(session.current_namespace(), "measured");
        assert!(session.eval("(ns check (:require provider))").is_err());

        // Interning a fresh namespace costs more than switching to an
        // existing one. Measure the same warm switch that the batch uses.
        session.eval(&first).unwrap();
        session.eval(&second).unwrap();
        session.eval(&first).unwrap();
        let cost =
            session.options().fuel_per_operation - session.operation_fuel_remaining().unwrap();
        session.set_operation_fuel(cost + cost / 2);
        session.eval(&first).unwrap();
        session.eval(&second).unwrap();
        let result = session.eval(&full);
        assert!(
            matches!(&result, Err(SessionError::Trap(trap))
            if trap.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)),
            "cost {cost}, remaining {:?}, error {:?}",
            session.operation_fuel_remaining(),
            result.err()
        );
        session.eval("42").unwrap();
    }
}
