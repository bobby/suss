use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Inspection {
    Once,
    Outer,
    Recursive,
}

impl Analyzer<'_> {
    fn expand_compiled_macro(
        &mut self,
        form: &Form,
        context: super::super::AnalysisContext,
        top_level: bool,
        on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<Form>, Diagnostic> {
        let expansion_context = super::super::ExpansionContext {
            environment: &self.environment,
            namespace_snapshot: self
                .namespace_snapshot
                .as_ref()
                .expect("top-level source snapshot"),
            origin: self.origin.as_ref(),
            phase: self.phase,
            context,
            locals: &self.locals,
            fields: &self.fields,
            function_scopes: &self.function_scopes,
            top_level,
        };
        let expanded = self.expander.expand_with_handler(form, expansion_context, on_throw)?;
        self.expander.refresh_native_environment(&mut self.environment, form.span.clone())?;
        Ok(expanded)
    }

    fn expand_binding_macro(
        &mut self,
        form: &Form,
        symbol: &suss_reader::Symbol,
    ) -> Result<Option<Form>, Diagnostic> {
        // Bootstrap binding forms lower before source facts are
        // recorded. let shares the pinned function-pattern binder;
        // loop retains one raw recurrence slot per binding.
        // Pinned EPL-1.0 core.cljc772–813 expands let/loop to their
        // primitive forms. Analyze that actual expansion before
        // recording source facts; lexical callees stay untouched.
        let primitive =
            match self.environment.resolve_bootstrap_macro(self.phase, symbol) {
                Some(ResolvedBinding::BootstrapLet(global)) => Some(if global.name() == "letfn" { "letfn*" } else { "let*" }),
                Some(ResolvedBinding::BootstrapLoop(_)) => Some("loop*"),
                _ => None,
            };
        if let Some(primitive) = primitive {
            if primitive == "loop*" {
                if let Some(expanded) = self.destructured_loop(form)? {
                    return Ok(Some(expanded));
                }
            }
            let mut expanded = if primitive == "let*" {
                self.destructured_let(form)?
            } else if primitive == "letfn*" {
                self.letfn_expansion(form)?
            } else {
                form.clone()
            };
            let Kind::List(items) = &mut expanded.kind else {
                unreachable!()
            };
            items[0].kind = Kind::Symbol(suss_reader::Symbol {
                namespace: None,
                name: primitive.into(),
            });
            return Ok(Some(expanded));
        }
        Ok(None)
    }

    /// Like the pinned core.cljc macros, inspect a quoted form in the caller's
    /// environment. Never analyze or execute
    /// the resulting expression, including an unresolved or throwing operand.
    fn quoted_expansion(
        &mut self,
        form: &Form,
        args: &[Form],
        context: super::super::AnalysisContext,
        mode: Inspection,
    ) -> Result<Hir, Diagnostic> {
        let invalid = || fail(form.span.clone(), "Macro expansion requires one quoted form");
        let [Form { kind: Kind::List(quoted), .. }] = args else { return Err(invalid()); };
        let [Form { kind: Kind::Symbol(head), .. }, original] = quoted.as_slice() else {
            return Err(invalid());
        };
        if head.namespace.is_some() || head.name != "quote" { return Err(invalid()); }
        let mut expanded = original.clone();
        if let Some(message) = self.inspect_form(&mut expanded, context, mode)? {
            return Ok(self.language_error(form, message));
        }
        if mode == Inspection::Recursive {
            self.quote_walk_result(&expanded)
        } else {
            self.quote_data(&expanded, 0)
        }
    }

    /// The pre-order traversal used by clojure.walk/macroexpand-all also
    /// visits quoted subforms. Share the caller's expansion budget and
    /// transformer exception handling with the two outer inspections.
    fn inspect_form(
        &mut self,
        current: &mut Form,
        context: super::super::AnalysisContext,
        mode: Inspection,
    ) -> Result<Option<String>, Diagnostic> {
        while let Kind::List(call) = &current.kind {
            let Some(Form { kind: Kind::Symbol(symbol), .. }) = call.first() else { break };
            // A recursive walk considers the quoted tree as data. A
            // lexical binding outside that tree cannot shadow a macro in it.
            if mode != Inspection::Recursive && symbol.namespace.is_none()
                && (self.locals.contains_key(&symbol.name) || self.fields.contains_key(&symbol.name))
            {
                break;
            }
            self.expander.charge_expansion_work(1, current.span.clone())?;
            let mut thrown = None;
            let expansion = self.expand_compiled_macro(current, context, false, Some(&mut |message| thrown = Some(message)))?;
            if let Some(message) = thrown {
                return Ok(Some(message));
            }
            let next = match expansion {
                Some(next) => next,
                None => match self.inspect_bootstrap(current, symbol, &call[1..]) {
                    Ok(Some(next)) => next,
                    Err(error) => return Ok(Some(error.message)),
                    Ok(None) => match self.expand_binding_macro(current, symbol)? {
                        Some(next) => next,
                        None => break,
                    },
                },
            };
            *current = next;
            if mode == Inspection::Once { break; }
        }
        if mode == Inspection::Recursive {
            let children = match &mut current.kind {
                Kind::List(xs) | Kind::Vector(xs) | Kind::Map(xs) | Kind::Set(xs) => xs,
                _ => return Ok(None),
            };
            for child in children {
                self.expander.charge_expansion_work(1, child.span.clone())?;
                let error = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
                    self.inspect_form(child, context, mode)
                })?;
                if error.is_some() { return Ok(error); }
            }
        }
        Ok(None)
    }

    /// Analyze what a top-level macro call expands to, which is at the top
    /// level too.
    fn top_level_expansion(
        &mut self, form: &Form, mut expanded: Form, context: super::super::AnalysisContext, tail: bool, name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        if let Some(change) = self.namespace_change(&expanded) {
            self.rest.push(change);
            expanded = Form { span: form.span.clone(), metadata: vec![], kind: Kind::Nil };
        }
        let user = matches!(&form.kind, Kind::List(items) if matches!(items.first().map(|head| &head.kind), Some(Kind::Symbol(head))
            if self.environment.resolve_source_macro(self.phase, head).is_some_and(|(namespace, _)| namespace != "suss.core")));
        if self.expanding.is_none() { self.call = form.span.clone(); }
        let outer = self.expanding.replace(if user { Expanding::User } else { Expanding::Core });
        self.top_level = true;
        let result = self.form_in_named(&expanded, context, tail, name_hint);
        self.expanding = outer;
        result
    }

    pub(super) fn expand_or_analyze(
        &mut self,
        form: &Form,
        context: super::super::AnalysisContext,
        tail: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        let top_level = std::mem::take(&mut self.top_level);
        if let Kind::List(items) = &form.kind {
            if let Some(Form {
                kind: Kind::Symbol(symbol),
                ..
            }) = items.first()
            {
                let shadowed = symbol.namespace.is_none()
                    && (self.locals.contains_key(&symbol.name)
                        || self.fields.contains_key(&symbol.name));
                if !shadowed {
                    let expanded = self.expand_compiled_macro(form, context, top_level, None)?;
                    if let Some(expanded) = expanded {
                        let mut declaration_placeholder = None;
                        if self.environment.resolves_bootstrap_name(self.phase, symbol, "defmacro") {
                            let namespace = self.environment.current_namespace(self.phase).to_owned();
                            if let Some(names) = self.expander.declared_macro_exports(&namespace) {
                                self.environment.declare_macro_exports(self.phase, &namespace, &names)?;
                                if let Some(Form { kind: Kind::Symbol(name), .. }) = items.get(1) {
                                    if matches!(expanded.kind, Kind::Nil) {
                                        declaration_placeholder = Some(Environment::default().declare_cell(self.phase, &namespace, &name.name)?);
                                    }
                                    self.environment.record_macro_declaration(self.phase, &namespace, &name.name);
                                    self.environment.record_macro_owner(self.phase, &namespace, &name.name,
                                        self.expander.macro_binding_owner(&namespace, &name.name));
                                }
                            }
                        }
                        let value = if top_level {
                            self.top_level_expansion(form, expanded, context, tail, name_hint)?
                        } else {
                            self.form_in_named(&expanded, context, tail, name_hint)?
                        };
                        return Ok(match declaration_placeholder {
                            Some(global) => {
                                let mut value = value;
                                if let Some(source) = &mut value.source {
                                    std::sync::Arc::make_mut(source).declaration_placeholder = Some(global);
                                }
                                value
                            }
                            None => value,
                        });
                    }
                    for (name, mode) in [
                        ("macroexpand-1", Inspection::Once),
                        ("macroexpand", Inspection::Outer),
                    ] {
                        if self.environment.resolves_bootstrap_name(self.phase, symbol, name) {
                            return self.quoted_expansion(form, &items[1..], context, mode);
                        }
                    }
                    if let Some(expanded) = self.expand_binding_macro(form, symbol)? {
                        // The fixed primitive rewrite is analyzed in this
                        // frame; it cannot form a recursive bootstrap chain.
                        return stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
                            self.expand_or_analyze(&expanded, context, tail, name_hint)
                        });
                    }
                }
            }
        }
        let coerced = {
            let expander = &mut *self.expander;
            super::super::syntax_quote::reader_sequence_initializer(
                form, &self.environment, self.phase, self.origin.as_ref(),
                &mut |work| expander.charge_expansion_work(work, form.span.clone()),
            )?
        };
        let namespace = self.environment.current_namespace(self.phase).to_owned();
        let scope = self.capture_source_namespace();
        let locals = self.locals.clone();
        let fields = self.fields.clone();
        let function_scopes = self.function_scopes.clone();
        let symbol = match &form.kind {
            Kind::Symbol(symbol) => Some(symbol),
            Kind::List(items) => items.first().and_then(|head| {
                if let Kind::Symbol(symbol) = &head.kind {
                    Some(symbol)
                } else {
                    None
                }
            }),
            _ => None,
        };
        let resolved = symbol.and_then(|symbol| {
            if symbol.namespace.is_none() {
                if let Some(binding) = self.locals.get(&symbol.name) {
                    return Some(SourceBinding::Local(std::sync::Arc::new(binding.clone())));
                }
                if let Some(field) = self.fields.get(&symbol.name) {
                    return Some(SourceBinding::Field(std::sync::Arc::new(field.clone())));
                }
            }
            self.environment
                .resolve(self.phase, symbol, form.span.clone())
                .ok()
                .map(|binding| {
                    let global = binding.global().clone();
                    let declaration = self.constant_definitions.get(&global)
                        .filter(|info| info.constant.is_some()).cloned()
                        .or_else(|| self.environment.shared_definition_info(&global).cloned());
                    SourceBinding::Global {
                        global,
                        declaration,
                    }
                })
        });
        if let (Kind::List(items), Some(SourceBinding::Global { global, .. })) =
            (&form.kind, &resolved)
        {
            if global.namespace() == "clojure.walk" && global.name() == "macroexpand-all" {
                return self.quoted_expansion(form, &items[1..], context, Inspection::Recursive);
            }
        }
        // A nested source function gets its own fact slot. Compiler-only
        // wrappers never become the evidence for a source function's methods.
        self.source_callables.push(None);
        self.source_nodes.push(None);
        let result = match coerced {
            Some(coerced) => self.reader_sequence_call(form, coerced),
            None => {
                self.top_level = top_level && matches!(symbol, Some(symbol) if symbol.namespace.is_none() && symbol.name == "do");
                self.form_inner(form, context, tail, name_hint)
            }
        };
        let callable = self
            .source_callables
            .pop()
            .expect("source callable fact slot");
        let node = self.source_nodes.pop().expect("source node fact slot");
        result.and_then(|mut expression| {
            // A bootstrap/source expansion may already have returned its actual
            // analyzed node. Preserve that record instead of attributing the
            // original macro call to the expanded expression.
            if expression.source.is_none() {
                let tags = source_tags::source_tags_metered(
                    form,
                    resolved.as_ref(),
                    callable.as_deref(),
                    &expression,
                    &mut |work| self.expander.charge_expansion_work(work, form.span.clone()),
                )?;
                let mut source = SourceAnalysis {
                    declaration_placeholder: None,
                    is_body: false,
                    tags,
                    form: form.clone(),
                    resolved,
                    name_hint: name_hint.cloned(),
                    scope,
                    namespace_snapshot: self
                        .namespace_snapshot
                        .as_ref()
                        .expect("top-level source snapshot")
                        .clone(),
                    callable,
                    node,
                    locals,
                    fields,
                    function_scopes,
                    context,
                    phase: self.phase,
                    namespace,
                    origin: self.origin.clone(),
                };
                if let Some(node) = &source.node
                    && let SourceNode::WithMeta {
                        expression: value,
                        metadata,
                        inner,
                    } = node.as_ref()
                {
                    // The child uses the original entry snapshot and form,
                    // but the expression context of analyze-wrap-meta.
                    let mut value = value.as_ref().clone();
                    let mut child = source.clone();
                    child.context = super::super::AnalysisContext::Expression;
                    child.node = inner.clone();
                    value.source = Some(std::sync::Arc::new(child));
                    source.tags = source_tags::metadata_wrapper_tags_metered(
                        form,
                        &mut |work| self.expander.charge_expansion_work(work, form.span.clone()),
                    )?;
                    source.node = Some(std::sync::Arc::new(SourceNode::WithMeta {
                        expression: std::sync::Arc::new(value),
                        metadata: metadata.clone(),
                        inner: inner.clone(),
                    }));
                }
                expression.source = Some(std::sync::Arc::new(source));
            }
            Ok(expression)
        })
    }
    /// A syntax quote's `(sequence ...)` call, which reads core's sequence
    /// through a private fallback cell.
    pub(super) fn reader_sequence_call(&mut self, form: &Form, coerced: Form) -> Result<Hir, Diagnostic> {
        let (global, fallback, fresh) = self.environment.reader_sequence_cells(self.phase);
        if fresh {
            let initializer = self.form(&coerced)?;
            self.fragment_initializers.insert(
                fallback.clone(),
                Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Definition {
                compiler_root: false, bindable: None,
                result: None,
                constant: None,
                        global: fallback.clone(),
                        name_metadata: Vec::new(),
                        name_span: form.span.clone(),
                        docstring: None,
                        initializer: Some(Box::new(initializer)),
                        once: true,
                        linked: None,
                    }),
                },
            );
        }
        let Kind::List(items) = &form.kind else {
            unreachable!()
        };
        // Shipped core's own syntax quotes read its direct-linked sequence.
        let global = self.core_reference_link(&global).unwrap_or(global);
        let argument = self.form(&items[1])?;
        // The call has the source facts of an ordinary call of sequence,
        // so tooling and macro environments see an invocation (#299). In
        // core, sequence may not be declared yet: the call then has none.
        let declared = matches!(&items[0].kind, Kind::Symbol(symbol)
            if self.environment.resolve(self.phase, symbol, items[0].span.clone()).is_ok());
        if declared {
            let callee = self.form(&items[0])?;
            *self.source_nodes.last_mut().expect("source node fact slot") =
                Some(std::sync::Arc::new(SourceNode::Invoke {
                    callee: std::sync::Arc::new(callee),
                    arguments: vec![argument.clone()].into(),
                }));
        }
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call {
                callee: Box::new(Hir {
                    source: None,
                    span: items[0].span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::GlobalOrFallback { global, fallback }),
                }),
                arguments: vec![argument],
            }),
        })
    }
    pub(super) fn form_inner(
        &mut self,
        form: &Form,
        context: super::super::AnalysisContext,
        tail: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        let kind = match &form.kind {
            Kind::NativeConstant { owner, index } => return self.native_constant(form, *owner, *index),
            Kind::Nil => Expression::Literal(Literal::Nil),
            Kind::Bool(value) => Expression::Literal(Literal::Bool(*value)),
            Kind::Number(value) => Expression::Literal(Literal::Number(*value)),
            Kind::Long(value) => Expression::Literal(Literal::Long(*value)),
            Kind::Instant(value) => return self.tagged_literal(form, "instant-from-ms", [value.0]),
            Kind::Uuid(value) => return self.tagged_literal(form, "uuid-from-parts", [value.most, value.least]),
            Kind::Pattern(value) => return self.pattern_literal(form, value),
            Kind::Exact(number) => return self.exact_literal(form, number),
            Kind::String(value) => Expression::Literal(Literal::String(value.clone())),
            Kind::Keyword(value) => {
                return self.identifier_literal(
                    form,
                    value.namespace.as_deref(),
                    &value.name,
                    true,
                );
            }
            Kind::Vector(items) => {
                let value = self.vector_literal(form, items)?;
                return self.attach_literal_metadata(form, value);
            }
            Kind::Map(items) => {
                let value = self.map_literal(form, items)?;
                return self.attach_literal_metadata(form, value);
            }
            Kind::Set(items) => {
                let value = self.set_literal(form, items)?;
                return self.attach_literal_metadata(form, value);
            }
            // A tagged literal is the constant it reads as, as in Clojure:
            // `#queue [(f)]` holds the list `(f)`, and its metadata is data.
            Kind::Tagged { .. } => return self.quote_data(form, 0),
            Kind::List(items) if items.is_empty() => {
                // The pinned emitter reads List.EMPTY for each empty-list literal.
                // Resolve the canonical core binding, never a lexical/user List.
                let symbol = suss_reader::Symbol {
                    namespace: Some("suss.core".into()),
                    name: "List".into(),
                };
                let (kind, ty) = self.global_value(&symbol, form.span.clone())?;
                let owner = Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: Vec::new(),
                    ty,
                    kind: std::sync::Arc::new(kind),
                };
                let key =
                    self.literal_form(form, Literal::String("EMPTY".encode_utf16().collect()));
                // Compiler lowering, not user field access: core's own List.EMPTY.
                let value = self.nominal(form, Nominal::CoreNamedGet, vec![owner, key]);
                return self.attach_literal_metadata(form, value);
            }
            Kind::Symbol(symbol) => {
                let (kind, ty) =
                    if symbol.namespace.is_none() {
                        if let Some(binding) = self.locals.get(&symbol.name) {
                            (Expression::Local(binding.id), binding.ty)
                        } else if let Some(field) = self.fields.get(&symbol.name) {
                            (Expression::clone(&field.access.kind), field.access.ty)
                        } else {
                            self.global_value(symbol, form.span.clone())?
                        }
                    } else {
                        self.global_value(symbol, form.span.clone())?
                    };
                return Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty,
                    kind: kind.into(),
                });
            }
            Kind::List(items) if !items.is_empty() => {
                return self.list(form, items, context, tail, name_hint);
            }
            _ => {
                return Err(fail(
                    form.span.clone(),
                    "Form requires namespace, macro, collection or closure lowering not yet implemented",
                ));
            }
        };
        let ty = match &kind {
            Expression::Literal(value) => value.ty(),
            _ => unreachable!(),
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty,
            kind: std::sync::Arc::new(kind),
        })
    }
}
