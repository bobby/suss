//! Original bounded binding/with-redefs bootstrap, informed by the pinned macros.
use super::*;
impl Analyzer<'_> {
    pub(super) fn binding_flag(&self, form: &Form, global: Global, operation: Bitwise) -> Hir {
        let cell = Hir {
            source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
            kind: std::sync::Arc::new(Expression::GlobalCell(global)),
        };
        Hir {
            source: None, span: form.span.clone(), metadata: vec![], ty: operation.result(),
            kind: std::sync::Arc::new(Expression::Bitwise { operation, arguments: vec![cell] }),
        }
    }

    pub(super) fn assignment_target(&mut self, form: &Form) -> Result<Global, Diagnostic> {
        let Kind::Symbol(name) = &form.kind else {
            return Err(fail(
                form.span.clone(),
                "Binding target requires a resolved var",
            ));
        };
        if name.namespace.is_none()
            && (self.locals.contains_key(&name.name) || self.fields.contains_key(&name.name))
        {
            return Err(fail(
                form.span.clone(),
                "Cannot assign a local or immutable field",
            ));
        }
        match self
            .environment
            .resolve(self.phase, name, form.span.clone())?
        {
            ResolvedBinding::Cell(global) => {
                self.environment.check_wit_binding(&global, form.span.clone())?;
                Ok(global)
            }
            ResolvedBinding::Arithmetic { global, .. } | ResolvedBinding::Core { global, .. } => {
                self.environment.materialize_bootstrap(global.clone());
                Ok(global)
            }
            _ => Err(fail(
                form.span.clone(),
                "Binding target is not a materialized runtime var",
            )),
        }
    }
    pub(super) fn language_error(&self, form: &Form, text: String) -> Hir {
        let message = self.literal_form(form, Literal::String(text.encode_utf16().collect()));
        let exception = self.nominal(form, Nominal::LanguageError, vec![message]);
        Hir {
            source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Throw(Box::new(exception))),
        }
    }

    pub(super) fn assign_dynamic(&mut self, form: &Form, global: Global, value: Hir) -> Hir {
        // Evaluate the RHS exactly once, even on a failed assignment.
        let value = self.fresh_binding(form, value);
        let node = |kind| Hir {
            source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
            kind: std::sync::Arc::new(kind),
        };
        let error = self.language_error(form, format!(
            "Can't change/establish root binding of: {} with set", global.name()));
        let cell = node(Expression::GlobalCell(global));
        let read = self.local(form, value.id);
        let updated = self.nominal(form, Nominal::BindingTrySet, vec![cell, read.clone()]);
        let body = node(Expression::If {
            condition: Box::new(updated),
            consequent: Box::new(read),
            alternative: Box::new(error),
        });
        node(Expression::Let { bindings: vec![value], body: Box::new(body) })
    }

    pub(super) fn dynamic_scope(
        &mut self,
        form: &Form,
        args: &[Form],
        context: super::super::AnalysisContext,
        roots: bool,
    ) -> Result<Hir, Diagnostic> {
        let Some(Form {
            kind: Kind::Vector(pairs),
            ..
        }) = args.first()
        else {
            return Err(fail(
                form.span.clone(),
                "binding/with-redefs requires a binding vector",
            ));
        };
        if pairs.len() % 2 != 0 {
            return Err(fail(args[0].span.clone(), "Binding has no initializer"));
        }
        let mut last_source_value = std::collections::BTreeMap::new();
        if roots {
            for (index, pair) in pairs.chunks_exact(2).enumerate() {
                if let Kind::Symbol(symbol) = &pair[0].kind {
                    self.expander.charge_expansion_work(
                        (symbol.name.len() + symbol.namespace.as_ref().map_or(0, String::len)) as u64 + 1,
                        pair[0].span.clone())?;
                    last_source_value.insert((symbol.namespace.as_deref(), symbol.name.as_str()), index);
                }
            }
        }
        let mut source_keys = std::collections::BTreeSet::new();
        let mut bindings = Vec::new();
        for pair in pairs.chunks_exact(2) {
            // Clojure's with-redefs macro first zipmaps source (var symbol)
            // keys. An identical source key replaces its initializer before
            // analysis or execution. Ordinary binding builds a runtime map
            // instead, so all of its initializers still run.
            // Replacing an array-map value retains the first key's position.
            let value = if let (true, Kind::Symbol(symbol)) = (roots, &pair[0].kind) {
                let key = (symbol.namespace.as_deref(), symbol.name.as_str());
                if !source_keys.insert(key) { continue; }
                &pairs[last_source_value[&key] * 2 + 1]
            } else { &pair[1] };
            bindings.push((self.assignment_target(&pair[0])?, self.form(value)?));
        }
        // Both scope forms evaluate operands left to right before installing
        // a frame. Check all Vars after the last initializer, preserving its
        // value across the checks. Keep the scope itself in source position
        // so a returning binding shares its ^:once captures with its body.
        if !roots && !self.privileged {
            let mut checks = Vec::new();
            for (global, _) in &bindings {
                let test = self.binding_flag(form, global.clone(), Bitwise::BindingEligible);
                let message = format!("Can't dynamically bind non-dynamic var: {}/{}",
                    global.namespace(), global.name());
                let error = self.language_error(form, message);
                checks.push(self.control_if(form, test, self.literal_form(form, Literal::Nil), error));
                // Shipped core Vars are lazy. Make the Var visible in the
                // frame even when the body never refers to it by name.
                if global.namespace() == "suss.core"
                    && self.environment.existing_core_link(global).is_some()
                {
                    checks.push(self.binding_var(form, global, false)?);
                }
            }
            if let Some((_, last)) = bindings.last_mut() {
                let init = self.fresh_binding(form, last.clone());
                checks.push(self.local(form, init.id));
                *last = Hir {
                    source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Let {
                        bindings: vec![init], body: Box::new(self.do_hir(form, checks)),
                    }),
                };
            }
        }
        let target = self.target.take();
        let body = self.body(&args[1..], form.span.clone(), context.returning(), false);
        self.target = target;
        let body = body?;
        if roots {
            let mut globals = std::collections::BTreeSet::new();
            // Distinct source keys may resolve to the same Var. Clojure
            // evaluates their retained values, then map construction rejects
            // the duplicate actual Var before replacing any root.
            if let Some((duplicate, _)) = bindings.iter().find(|(global, _)| !globals.insert(global.clone())) {
                let namespace = if duplicate.namespace() == "suss.core" {
                    "clojure.core"
                } else { duplicate.namespace() };
                let failure = self.language_error(form,
                    format!("Duplicate key: #'{namespace}/{}", duplicate.name()));
                let mut effects = bindings.into_iter().map(|(_, initializer)| initializer).collect::<Vec<_>>();
                effects.push(failure);
                return Ok(self.do_hir(form, effects));
            }
        }
        let kind = if self.suspension.is_some() {
            Expression::AsyncDynamicScope { roots, bindings, body: Box::new(body) }
        } else {
            let body = self.exception_region(form, vec![], body);
            Expression::DynamicScope { roots, bindings, body: Box::new(body) }
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(kind),
        })
    }
}
