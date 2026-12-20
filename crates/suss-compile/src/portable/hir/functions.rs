use super::*;

impl Analyzer<'_> {
    /// The captures of a once fn that JVM Clojure never clears (#660): a
    /// primitive local (by its source primitive class, as Clojure's
    /// LocalBinding), a letfn function, the fn's own name, a method's
    /// receiver (`this`, through which it reads fields), or anything else
    /// that is not a local.
    pub(super) fn once_kept(&mut self, captures: &[BindingId], span: &Range<usize>) -> Result<Once, Diagnostic> {
        // Every binding in scope, shadowed ones included, by id. Ids follow
        // analysis order, so an initializer reads only smaller ids.
        let mut bindings = BTreeMap::new();
        for local in self.locals.values() {
            let mut next = Some(local.clone());
            while let Some(binding) = next {
                next = binding.shadow.as_ref().map(|shadow| (**shadow).clone());
                bindings.entry(binding.id).or_insert(binding);
            }
        }
        let expander = &mut self.expander;
        let mut meter = |work| expander.charge_expansion_work(work, span.clone());
        let mut facts = primitive_returns::SourceFacts::default();
        let mut primitive = BTreeSet::new();
        for (id, binding) in &bindings {
            let kind = primitive_returns::local_primitive(binding, &mut facts, &mut meter)?;
            if kind != primitive_returns::Primitive::Boxed { primitive.insert(*id); }
            facts.insert(*id, kind);
        }
        let kept = captures.iter().copied().filter(|id| match bindings.get(id) {
            None => true,
            Some(binding) => primitive.contains(id)
                || matches!(binding.kind, LocalKind::LetFn | LocalKind::FunctionName)
                || matches!(binding.source_role, SourceRole::MethodThis { .. }),
        }).collect();
        Ok(Once { kept })
    }
    pub(super) fn function(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        let expanded;
        let args = if bootstrap_macro {
            expanded = self.destructured_function_arguments(form, args)?;
            expanded.as_slice()
        } else {
            args
        };
        let outer_scope_count = self.function_scopes.len();
        let suspendable = std::mem::replace(&mut self.suspendable, false);
        // A WIT export's numeric parameters are primitive (#385): its method
        // of that arity takes the hints; nested fns never see them.
        let outer_hints = self.pending_param_hints.take();
        self.pending_param_hints = name_hint.and_then(|hint| match &hint.kind {
            Kind::Symbol(symbol) if symbol.namespace.is_none() && !self.privileged => self
                .environment
                .export_param_hints(self.environment.current_namespace(self.phase), &symbol.name)
                .cloned(),
            _ => None,
        });
        // defn carries its declaration's return tag on the fn form, as
        // Clojure's :rettag. A plain def's :tag describes the var value and
        // must not change an initializer function's return behavior.
        let return_hint = primitive_tag_key(form, "rettag")?;
        let outer_return_hint = std::mem::replace(&mut self.pending_return_hint, return_hint);
        let native = self.origin.as_ref().is_some_and(|origin| origin.native_owner().is_some());
        if native { let pool=self.environment.native_function_pool(); self.native_function_pools.push(pool); self.native_pool_initializers.push(BTreeMap::new()); }
        let mut result = self.function_inner(form, args, bootstrap_macro, name_hint);
        if native {
            self.native_function_pools.pop();
            let initializers=self.native_pool_initializers.pop().unwrap();
            result=result.map(|value| Self::initialize_native_pool(value,initializers));
        }
        self.pending_return_hint = outer_return_hint;
        self.pending_param_hints = outer_hints;
        self.suspendable = suspendable;
        if result.is_ok() {
            let name = self.function_scopes.get(outer_scope_count).cloned();
            if let Some(callable) = self.source_callables.last_mut().and_then(Option::as_mut) {
                std::sync::Arc::make_mut(callable).name = name;
            }
        }
        if self.function_scopes.len() > outer_scope_count {
            self.function_scopes = self.function_scopes[..outer_scope_count].into();
        }
        result
    }
    pub(super) fn function_inner(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        if args
            .first()
            .is_some_and(|arg| matches!(&arg.kind, Kind::Vector(names)
                if !names.iter().any(|name| matches!(&name.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == "&"))))
        {
            self.enter_function_scope(form, name_hint, None);
            let (mut function, source_method) = self.fixed_function(form, args, bootstrap_macro)?;
            if !bootstrap_macro && once_operator(form) {
                let span = form.span.clone();
                if let Expression::Function { once, captures, .. } = std::sync::Arc::make_mut(&mut function.kind) {
                    *once = Some(self.once_kept(captures, &span)?);
                }
            }
            *self.source_callables.last_mut().expect("source function fact slot") = Some(std::sync::Arc::new(SourceCallable {
                name: None,
                methods: vec![source_method],
            }));
            return Ok(function);
        }
        let outer = self.locals.clone();
        let (self_binding, signatures) = if let Some(Form {
            kind: Kind::Symbol(name),
            ..
        }) = args.first()
        {
            if name.namespace.is_some() || name.name == "&" {
                return Err(fail(
                    args[0].span.clone(),
                    "Function name must be unqualified",
                ));
            }
            let id = BindingId(self.next);
            self.next += 1;
            self.insert_local(&args[0], id, Type::Value, LocalKind::FunctionName, None);
            (
                Some(Parameter {
                    id,
                    name: name.name.clone(),
                    metadata: args[0].metadata.clone(),
                    span: args[0].span.clone(),
                }),
                &args[1..],
            )
        } else {
            (None, args)
        };
        if let Some(parameter) = &self_binding {
            // These signatures are actual source declarations, before body analysis.
            let variadic = if let Some(Form {
                kind: Kind::Vector(names),
                ..
            }) = signatures.first()
            {
                names.iter().any(|name| matches!(&name.kind, Kind::Symbol(name) if name.namespace.is_none() && name.name == "&"))
            } else {
                signatures.iter().any(|signature| matches!(&signature.kind, Kind::List(parts) if matches!(parts.first().map(|part| &part.kind), Some(Kind::Vector(names)) if names.iter().any(|name| matches!(&name.kind, Kind::Symbol(name) if name.namespace.is_none() && name.name == "&")))))
            };
            std::sync::Arc::make_mut(&mut self.locals).get_mut(&parameter.name).unwrap().source_role = SourceRole::FunctionName {
                variadic,
                methods: None,
            };
        }
        let declaration = if self_binding.is_some() {
            args.first()
        } else {
            name_hint
        };
        let local = self_binding
            .as_ref()
            .map(|binding| self.locals[&binding.name].clone());
        self.enter_function_scope(form, declaration, local);
        if let Some(parameter) = &self_binding {
            let staged = std::sync::Arc::new(self.stage_function_parameters(form, signatures)?);
            let variadic = staged.methods.iter().any(|method| method.variadic);
            std::sync::Arc::make_mut(&mut self.locals)
                .get_mut(&parameter.name)
                .expect("self binding")
                .source_role = SourceRole::FunctionName {
                variadic,
                methods: Some(staged),
            };
        }
        let mut methods = Vec::new();
        let mut source_methods = Vec::new();
        let mut captures = BTreeSet::new();
        if signatures
            .first()
            .is_some_and(|arg| matches!(arg.kind, Kind::Vector(_)))
        {
            let (method, free, source_method) =
                self.general_method(form, signatures, bootstrap_macro)?;
            source_methods.push(source_method);
            captures.extend(free);
            methods.push(method);
        } else {
            for signature in signatures {
                let Kind::List(items) = &signature.kind else {
                    return Err(fail(
                        signature.span.clone(),
                        "Function signature requires a parameter vector and body",
                    ));
                };
                let multi = signatures.len() > 1;
                if multi {
                    self.analysis_contexts
                        .push(super::super::AnalysisContext::Expression);
                }
                let result = self.general_method(signature, items, bootstrap_macro);
                if multi {
                    self.analysis_contexts.pop();
                }
                let (method, free, source_method) = result?;
                source_methods.push(source_method);
                captures.extend(free);
                methods.push(method);
            }
        }
        let mut fixed_arities = BTreeSet::new();
        for method in methods.iter().filter(|method| !method.variadic) {
            if !fixed_arities.insert(method.parameters.len()) {
                return Err(fail(
                    form.span.clone(),
                    "Can't have 2 overloads with same arity",
                ));
            }
        }
        let variadic: Vec<_> = methods.iter().filter(|method| method.variadic).collect();
        if variadic.len() > 1
            || variadic.first().is_some_and(|method| {
                methods.iter().any(|fixed| {
                    !fixed.variadic && fixed.parameters.len() > method.parameters.len() - 1
                })
            })
        {
            return Err(fail(
                form.span.clone(),
                "Function requires one variadic signature with no larger fixed arity",
            ));
        }
        let rest_class = if variadic.is_empty() {
            None
        } else {
            Some(
                self.environment
                    .resolve(
                        self.phase,
                        &suss_reader::Symbol {
                            namespace: Some("suss.core".into()),
                            name: "IndexedSeq".into(),
                        },
                        form.span.clone(),
                    )?
                    .global()
                    .clone(),
            )
        };
        captures.clear();
        for method in &methods {
            let mut bound: BTreeSet<_> = method
                .parameters
                .iter()
                .map(|parameter| parameter.id)
                .collect();
            if let Some(parameter) = &self_binding {
                bound.insert(parameter.id);
            }
            free_bindings(&method.body, &bound, &mut captures);
        }
        self.locals = outer;
        if methods.is_empty() {
            return Err(fail(
                form.span.clone(),
                "Function requires at least one signature",
            ));
        }
        if let Some(parameter) = &self_binding {
            captures.remove(&parameter.id);
        }
        let captures: Vec<_> = captures.into_iter().collect();
        let once = if !bootstrap_macro && once_operator(form) {
            Some(self.once_kept(&captures, &form.span)?)
        } else { None };
        let function = Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::GeneralFunction {
                methods,
                captures,
                self_binding,
                rest_class,
                once,
            }),
        };
        let function = self.attach_callable_signatures(form, function)?;
        *self
            .source_callables
            .last_mut()
            .expect("source function fact slot") = Some(std::sync::Arc::new(SourceCallable {
            name: None,
            methods: source_methods,
        }));
        Ok(function)
    }
    pub(super) fn general_method(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
    ) -> Result<(Method, Vec<BindingId>, SourceMethod), Diagnostic> {
        let method_form = if matches!(&form.kind, Kind::List(parts)
            if matches!(parts.first().map(|part| &part.kind), Some(Kind::Vector(_))))
        {
            form.clone()
        } else {
            Form {
                kind: Kind::List(args.to_vec()),
                span: form.span.clone(),
                metadata: vec![],
            }
        };
        let (args, variadic, rest_parameter) = Self::normalize_function_method(form, args)?;
        let (mut method, mut source_method) = self.fixed_function_fields(
            form,
            &args,
            bootstrap_macro,
            &[],
            false,
            false,
            rest_parameter,
            None,
        )?;
        source_method.form = method_form;
        source_method.variadic = variadic;
        let Expression::Function {
            parameters,
            body,
            captures,
            ..
        } = method.take_kind()
        else {
            unreachable!()
        };
        Ok((
            Method {
                parameters,
                body,
                variadic,
            },
            captures,
            source_method,
        ))
    }
    pub(super) fn fixed_function(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
    ) -> Result<(Hir, SourceMethod), Diagnostic> {
        self.fixed_function_fields(form, args, bootstrap_macro, &[], false, false, None, None)
    }
    pub(super) fn fixed_function_fields(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
        fields: &[Form],
        method_receiver: bool,
        object_method: bool,
        rest_parameter: Option<usize>,
        receiver_type: Option<&Form>,
    ) -> Result<(Hir, SourceMethod), Diagnostic> {
        // Object and protocol methods also enter through this boundary rather
        // than the ordinary function wrapper. Their bodies are synchronous;
        // only a nested future may introduce a new suspendable context.
        let expanded;
        let args = if bootstrap_macro {
            expanded = self.destructured_function_arguments(form, args)?;
            expanded.as_slice()
        } else {
            args
        };
        let suspendable = std::mem::replace(&mut self.suspendable, false);
        let result = self.fixed_function_fields_inner(
            form,
            args,
            bootstrap_macro,
            fields,
            method_receiver,
            object_method,
            rest_parameter,
            receiver_type,
        );
        self.suspendable = suspendable;
        result
    }
    pub(super) fn fixed_function_fields_inner(
        &mut self,
        form: &Form,
        args: &[Form],
        bootstrap_macro: bool,
        fields: &[Form],
        method_receiver: bool,
        object_method: bool,
        rest_parameter: Option<usize>,
        receiver_type: Option<&Form>,
    ) -> Result<(Hir, SourceMethod), Diagnostic> {
        let Some(params) = args.first() else {
            return Err(fail(form.span.clone(), "fn requires a parameter vector"));
        };
        let Kind::Vector(names) = &params.kind else {
            return Err(fail(
                params.span.clone(),
                "Function signature requires a parameter vector",
            ));
        };
        if object_method && names.is_empty() {
            return Err(fail(
                params.span.clone(),
                "Object method requires a receiver",
            ));
        }
        // Pinned cljs.core/fn reads conditions from signature metadata as well
        // as a leading body map. fn* receives already-expanded syntax instead.
        if bootstrap_macro {
            for metadata in &params.metadata {
                let condition_key = |form: &Form| {
                    matches!(&form.kind, Kind::Keyword(key)
                        if key.namespace.is_none() && matches!(key.name.as_str(), "pre" | "post"))
                };
                if condition_key(metadata)
                    || matches!(&metadata.kind, Kind::Map(entries)
                        if entries.chunks_exact(2).any(|entry| condition_key(&entry[0])))
                {
                    return Err(fail(
                        params.span.clone(),
                        "Function pre/post conditions are not lowered yet",
                    ));
                }
            }
        }
        let method_environment = SourceMethodEnvironment {
            scope: self.capture_source_namespace(),
            namespace_snapshot: self
                .namespace_snapshot
                .as_ref()
                .expect("top-level source snapshot")
                .clone(),
            locals: self.locals.clone(),
            fields: self.fields.clone(),
            function_scopes: self.function_scopes.clone(),
            context: *self
                .analysis_contexts
                .last()
                .expect("method analysis context"),
        };
        let outer = self.locals.clone();
        let outer_fields = self.fields.clone();
        let (parameters, declarations) =
            self.allocate_function_parameters(names, rest_parameter, receiver_type.is_some())?;
        let target = LoopId(self.next_loop);
        self.next_loop += 1;
        let outer_target = self
            .target
            .replace((target, parameters.len() - usize::from(method_receiver)));
        let mut bindings = Vec::new();
        for parameter in parameters.iter().skip(usize::from(method_receiver)) {
            let id = BindingId(self.next);
            self.next += 1;
            bindings.push(Binding {
                id,
                name: parameter.name.clone(),
                metadata: parameter.metadata.clone(),
                span: parameter.span.clone(),
                value: Hir {
                    source: None,
                    span: parameter.span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Local(parameter.id)),
                },
            });
            self.remap_local(&parameter.name, id, Type::Value);
        }
        if !fields.is_empty() {
            let receiver = parameters
                .first()
                .ok_or_else(|| fail(form.span.clone(), "Protocol method requires a receiver"))?
                .id;
            for (source_index, field) in fields.iter().enumerate() {
                // JS constructor assignments alias fields with the same munged name;
                // the last declaration supplies their shared physical storage slot.
                let Kind::Symbol(field_symbol) = &field.kind else { unreachable!() };
                let storage_name = crate::portable::compiler_names::munge_name(
                    &field_symbol.name.encode_utf16().collect::<Vec<_>>());
                let index = fields.iter().rposition(|candidate| {
                    let Kind::Symbol(symbol) = &candidate.kind else { unreachable!() };
                    crate::portable::compiler_names::munge_name(
                        &symbol.name.encode_utf16().collect::<Vec<_>>()) == storage_name
                }).expect("field has its own storage declaration");
                let Kind::Symbol(symbol) = &field.kind else {
                    unreachable!()
                };
                let parameter = parameters
                    .iter()
                    .any(|parameter| parameter.name == symbol.name);
                if !parameter {
                    std::sync::Arc::make_mut(&mut self.locals).remove(&symbol.name);
                }
                let value = if object_method {
                    let key = self
                        .literal_form(field, Literal::String(storage_name));
                    self.nominal(
                        field,
                        Nominal::NamedGet,
                        vec![self.local(field, receiver), key],
                    )
                } else {
                    self.nominal(
                        field,
                        Nominal::Field(index),
                        vec![self.local(field, receiver)],
                    )
                };
                let record = FieldBinding {
                    identity: std::sync::Arc::new(()),
                    declaration: field.clone(),
                    origin: self.origin.clone(),
                    // Analyzer facts retain the original declaration order;
                    // only executable access uses the canonical storage slot.
                    index: source_index,
                    mutable: Self::field_mutable(field)?,
                    access: value,
                };
                if parameter {
                    let binding = std::sync::Arc::make_mut(&mut self.locals).get_mut(&symbol.name).expect("method parameter");
                    binding.shadow = None;
                    binding.shadow_field = Some(std::sync::Arc::new(record.clone()));
                }
                std::sync::Arc::make_mut(&mut self.fields).insert(symbol.name.clone(), record);
            }
        }
        // Retain the visible argument before this-as anchors the receiver.
        // Repeated names are legal: the last formal can shadow the receiver.
        let receiver_argument = if receiver_type.is_some() {
            parameters
                .first()
                .and_then(|parameter| self.locals.get(&parameter.name))
                .cloned()
        } else {
            None
        };
        if method_receiver {
            let parameter = parameters
                .first()
                .ok_or_else(|| fail(form.span.clone(), "Protocol method requires a receiver"))?;
            // Inline methods retain their receiver across recur. Only the
            // parameters after it participate in the recurrence loop.
            self.remap_local(&parameter.name, parameter.id, Type::Value);
        }
        if let Some(receiver_type) = receiver_type {
            self.record_method_roles(
                &parameters,
                names,
                receiver_type,
                object_method,
                receiver_argument,
            );
        }
        // Field reads occur at the original use, including in nested closures;
        // unreferenced fields must not introduce checks or effects before a body.
        // A `^long` or `^double` parameter (#385), as Clojure's primitive
        // fns: its name in the body is the checked cast of the argument, a
        // raw i64 or f64, so arithmetic and loops seeded from it stay raw.
        let mut casts = Vec::new();
        let mut source_casts = Vec::new();
        let mut source_parameters = vec![None; parameters.len()];
        let return_hint = primitive_tag(&args[0])?
            .or(if receiver_type.is_none() { self.pending_return_hint } else { None });
        // An exported fn's numeric WIT parameters, when its arity matches. The
        // body's own fns don't see them; another arity still can.
        let pending = self.pending_param_hints.take();
        let exported = pending.clone().filter(|hints| receiver_type.is_none() && rest_parameter.is_none() && hints.len() == parameters.len());
        for (position, parameter) in parameters.iter().enumerate().skip(usize::from(receiver_type.is_some())) {
            let export = exported.as_ref().and_then(|hints| hints[position]).map(|long| if long { Nominal::LongCast } else { Nominal::DoubleCast });
            let declared = primitive_hint(parameter)?;
            let Some(cast) = declared.or(export) else { continue };
            // The name's current binding: the method's loop binding, which
            // recur rebinds, not the entry parameter.
            let current = self.locals.get(&parameter.name).map_or(parameter.id, |binding| binding.id);
            let read = self.local(form, current);
            let value = self.nominal(form, cast, vec![read]);
            let binding = self.fresh_binding(form, value);
            let primitive = declared.map(|cast| if cast == Nominal::LongCast {
                primitive_returns::Primitive::Long
            } else { primitive_returns::Primitive::Double });
            source_parameters[position] = primitive;
            // A WIT-only conversion changes storage, not the source type.
            source_casts.push((binding.id, primitive.unwrap_or(primitive_returns::Primitive::Boxed)));
            self.remap_local(&parameter.name, binding.id, Type::Value);
            casts.push(binding);
        }
        self.method_recurrence.push((target, false));
        let inner_body = self.analyzed_body(
            &args[1..],
            form.span.clone(),
            super::super::AnalysisContext::Return,
            true,
        )?;
        if return_hint.is_some() || !source_casts.is_empty() {
            // Validate after lexical source facts are available, including
            // captures. Keep the genuine body before parameter conversions.
            self.primitive_methods.insert(target, primitive_returns::Method {
                body: inner_body.clone(), return_hint, casts: source_casts,
                parameters: parameters.iter().zip(source_parameters).skip(usize::from(method_receiver))
                    .map(|(parameter, primitive)| (parameter.name.clone(), primitive)).collect(),
            });
        }
        if exported.is_none() {
            self.pending_param_hints = pending;
        }
        // Tooling and macro source facts describe the caller's body, not the
        // storage-only parameter conversions inserted around executable HIR.
        let source_body = std::sync::Arc::new(inner_body.clone());
        let inner_body = if casts.is_empty() {
            inner_body
        } else {
            Hir {
                source: None,
                span: inner_body.span.clone(),
                metadata: Vec::new(),
                ty: inner_body.ty,
                kind: std::sync::Arc::new(Expression::Let { bindings: casts, body: Box::new(inner_body) }),
            }
        };
        let (method_target, recurred) = self
            .method_recurrence
            .pop()
            .expect("method recurrence frame");
        debug_assert_eq!(method_target, target);
        let source_method = SourceMethod {
            environment: method_environment,
            form: Form {
                kind: Kind::List(args.to_vec()),
                span: form.span.clone(),
                metadata: vec![],
            },
            declarations,
            parameters: parameters.clone(),
            variadic: rest_parameter.is_some(),
            recurs: recurred.then_some(true),
            body: source_body,
        };
        self.target = outer_target;
        let body = Box::new(Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: inner_body.ty,
            kind: std::sync::Arc::new(Expression::Loop {
                target,
                bindings,
                body: Box::new(inner_body),
            }),
        });
        // Clojure's boxed invoke delegates to invokePrim: a primitive return
        // tag converts the completed body on either entry. Keep this outside
        // the recurrence loop so recur remains a tail transfer and does not
        // convert intermediate values.
        let body = match return_hint {
            // Compiler primitive return unboxing uses Number.longValue,
            // unlike the checked RT.longCast used for parameters.
            Some(Nominal::LongCast) => Box::new(self.nominal(form, Nominal::UncheckedLongCast, vec![*body])),
            Some(cast) => Box::new(self.nominal(form, cast, vec![*body])),
            None => body,
        };
        self.locals = outer;
        self.fields = outer_fields;
        let bound = parameters.iter().map(|parameter| parameter.id).collect();
        let mut captures = BTreeSet::new();
        free_bindings(&body, &bound, &mut captures);
        Ok((
            Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Closure(parameters.len()),
                kind: std::sync::Arc::new(Expression::Function {
                    parameters,
                    captures: captures.into_iter().collect(),
                    body,
                    once: None,
                }),
            },
            source_method,
        ))
    }
}
