//! Stage a whole interactive submission before running any initializer.
//! Each top-level ns starts a new fragment with its own aliases and imports.
use super::*;
use portable::modules::PreparedInput;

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
    ) -> Result<Vec<PreparedInput>, SessionError> {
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

    pub(super) fn prepare_inputs(
        &self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<Vec<PreparedInput>, SessionError> {
        // Let the ordinary single-fragment path do its own conditional
        // selection unless the input can actually change namespace mid-way.
        use suss_reader::forms::Kind;
        if !forms.iter().enumerate().any(|(i, form)| {
            matches!(form.kind, Kind::SplicingConditional(_))
                || (i != 0
                    && (portable::source::starts_namespace(form)
                        || matches!(form.kind, Kind::Conditional(_))))
        }) {
            return self
                .prepare_with_origin(forms, span, expander, origin)
                .map(|input| vec![input]);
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
        let mut forms = selected.into_iter().peekable();
        let mut snapshot = self.clone();
        let mut inputs = Vec::new();
        loop {
            let mut chunk = Vec::new();
            if let Some(first) = forms.next() {
                chunk.push(first);
                while let Some(next) =
                    forms.next_if(|form| !portable::source::starts_namespace(form))
                {
                    chunk.push(next);
                }
            }
            let input = snapshot.prepare_with_origin(chunk, span.clone(), &mut request, origin)?;
            if forms.peek().is_none() {
                inputs.push(input);
                return Ok(inputs);
            }
            snapshot.advance_input(&input)?;
            inputs.push(input);
        }
    }

    pub(super) fn advance_input(&mut self, input: &PreparedInput) -> Result<(), SessionError> {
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
        inputs: Vec<PreparedInput>,
        on_link: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<SessionValue, SessionError> {
        let mut link = Some(on_link);
        let mut result = None;
        for input in inputs {
            let namespace = input.session_namespace(self.phase)?;
            let value = self.eval_prepared_with_link(input, &mut false, |session| {
                link.take().map_or(Ok(()), |link| link(session))
            })?;
            if let Some(identity) = namespace {
                registry_lock(&self.compiler).provided.insert(identity);
            }
            result = Some(value);
        }
        Ok(result.expect("empty source still compiles a nil fragment"))
    }
}
