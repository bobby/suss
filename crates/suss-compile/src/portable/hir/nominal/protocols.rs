//! Create protocol values and lower statically resolved protocol calls.
use super::*;

impl Analyzer<'_> {
    // Private source adaptation for pinned statically nominal protocol calls.
    // Resolve a canonical method key, read the actual owner's live method before
    // argument effects, and invoke with the explicit portable receiver formal.
    // This is not general hint inference or native protocol fallback dispatch.
    pub(in crate::portable::hir) fn direct_protocol_call(
        &mut self,
        form: &Form,
        args: &[Form],
    ) -> Result<Hir, Diagnostic> {
        let [protocol_name, method_name, owner, rest @ ..] = args else {
            return Err(fail(
                form.span.clone(),
                "Direct protocol call requires protocol, method and receiver",
            ));
        };
        let (Kind::Symbol(protocol_symbol), Kind::Symbol(method_symbol)) =
            (&protocol_name.kind, &method_name.kind)
        else {
            return Err(fail(
                form.span.clone(),
                "Direct protocol call requires static protocol/method names",
            ));
        };
        if protocol_symbol.namespace.is_some() || method_symbol.namespace.is_some() {
            return Err(fail(
                form.span.clone(),
                "Direct protocol names must be unqualified canonical core names",
            ));
        }
        if !matches!(
            (protocol_symbol.name.as_str(), method_symbol.name.as_str()),
            ("IIndexed", "-nth")
                | ("IVector", "-assoc-n")
                | ("IEquiv", "-equiv")
                | ("ILookup", "-lookup")
                | ("IAssociative", "-assoc")
                | ("ISeq", "-first")
                | ("INext", "-next")
                | ("IMapEntry", "-val")
        ) {
            return Err(fail(
                method_name.span.clone(),
                "Direct protocol adapter supports only enumerated canonical typed core methods",
            ));
        }
        let protocol = self
            .environment
            .protocols
            .keys()
            .find(|global| {
                global.phase() == self.phase
                    && global.namespace() == "suss.core"
                    && global.name() == protocol_symbol.name
            })
            .cloned()
            .ok_or_else(|| {
                fail(
                    protocol_name.span.clone(),
                    "Direct protocol call requires a declared canonical core protocol",
                )
            })?;
        let arity = rest.len() + 1;
        if !self.environment.protocols[&protocol].iter().any(|method| {
            method.name == method_symbol.name && method.signatures.iter().any(|(n, _)| *n == arity)
        }) {
            return Err(fail(
                method_name.span.clone(),
                "Direct protocol method/arity is not declared",
            ));
        }
        let schema = (0..arity)
            .map(|_| self.literal_form(form, Literal::String(vec![])))
            .collect();
        let key = self.stable_key(form, &protocol, &method_symbol.name, arity, schema);
        let value = self.form(owner)?;
        let owner_binding = self.fresh_binding(owner, value);
        let owner_read = self.local(owner, owner_binding.id);
        let descriptor = self.nominal(owner, Nominal::ObjectDescriptor, vec![owner_read.clone()]);
        let lookup = self.nominal(form, Nominal::MethodGet, vec![descriptor, key]);
        let method = self.fresh_binding(method_name, lookup);
        let mut arguments = vec![owner_read];
        for argument in rest {
            arguments.push(self.form(argument)?);
        }
        let body = Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call {
                callee: Box::new(self.local(method_name, method.id)),
                arguments,
            }),
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings: vec![owner_binding, method],
                body: Box::new(body),
            }),
        })
    }
    /// The method that the receiver's metadata supplies, or nil.
    fn metadata_method(&mut self, name: &Form, receiver: Hir, marker: Hir) -> Result<Hir, Diagnostic> {
        let Kind::Symbol(symbol) = &name.kind else { unreachable!("protocol method name") };
        let part = |kind| Form { span: name.span.clone(), metadata: Vec::new(), kind };
        let node = |kind, ty| Hir {
            source: None,
            span: name.span.clone(),
            metadata: Vec::new(),
            ty,
            kind: std::sync::Arc::new(kind),
        };
        let namespace = self.environment.current_namespace(self.phase).to_owned();
        let key = self.form(&part(Kind::List(vec![
            part(Kind::Symbol(suss_reader::Symbol::new("quote"))),
            part(Kind::Symbol(suss_reader::Symbol::namespaced(&namespace, &symbol.name))),
        ])))?;
        let test = self.nominal(name, Nominal::IsObject, vec![receiver.clone()]);
        let descriptor = self.nominal(name, Nominal::ObjectDescriptor, vec![receiver.clone()]);
        let lookup = self.nominal(name, Nominal::MethodGet, vec![descriptor, marker]);
        let marker = node(Expression::If {
            condition: Box::new(test),
            consequent: Box::new(lookup),
            alternative: Box::new(self.literal_form(name, Literal::Nil)),
        }, Type::Value);
        let helper = suss_reader::Symbol::namespaced("suss.core", "protocol-metadata-method");
        let (callee, ty) = self.global_value(&helper, name.span.clone())?;
        Ok(node(Expression::Call {
            callee: Box::new(node(callee, ty)),
            arguments: vec![receiver, marker, key],
        }, Type::Value))
    }
    pub(super) fn protocol_definition(&mut self, form: &Form, args: &[Form]) -> Result<Hir, Diagnostic> {
        let Some(name) = args.first() else {
            return Err(fail(form.span.clone(), "defprotocol requires a name"));
        };
        let declaration = self.definition(form, &[name.clone()], false)?;
        let Expression::Definition {
            global: protocol, ..
        } = &*declaration.kind
        else {
            unreachable!()
        };
        let mut bindings = Vec::new();
        let stable = self.privileged || protocol.namespace() == "suss.core";
        let marker = self.protocol_key_binding(form, protocol, "", 0, vec![], stable);
        bindings.push(self.fresh_binding(form, marker));
        let mut methods = Vec::new();
        let mut definitions = Vec::new();
        let mut registrations = Vec::new();
        if protocol.namespace() == "suss.core" && protocol.name() == "IFn" {
            // Method keys include a receiver, so slot zero is available
            // for the arity-independent check of IFn membership.
            let zero = self.literal_form(form, Literal::Long(0));
            let marker = self.local(form, bindings[0].id);
            let register = self.nominal(form, Nominal::CallableKeyRegister, vec![zero, marker]);
            registrations.push(self.fresh_binding(form, register));
        }
        let mut method_names = BTreeSet::new();
        let mut declarations = &args[1..];
        let mut via_metadata = false;
        // A docstring and keyword options, in any order. Clojure also ignores
        // the options that it does not know.
        loop {
            declarations = match declarations {
                [Form { kind: Kind::String(_), .. }, rest @ ..] => rest,
                [Form { kind: Kind::Keyword(option), .. }, value, rest @ ..] => {
                    if option.namespace.is_none() && option.name == "extend-via-metadata" {
                        via_metadata = !matches!(value.kind, Kind::Nil | Kind::Bool(false));
                    }
                    rest
                }
                [option @ Form { kind: Kind::Keyword(_), .. }] => {
                    return Err(fail(option.span.clone(), "Protocol option has no value"));
                }
                _ => break,
            };
        }
        for declaration in declarations {
            let Kind::List(items) = &declaration.kind else {
                return Err(fail(
                    declaration.span.clone(),
                    "Protocol method declaration requires a list",
                ));
            };
            let Some(method_name) = items.first() else {
                return Err(fail(
                    declaration.span.clone(),
                    "Empty protocol method declaration",
                ));
            };
            let Kind::Symbol(symbol) = &method_name.kind else {
                return Err(fail(
                    method_name.span.clone(),
                    "Protocol method name requires a symbol",
                ));
            };
            if symbol.namespace.is_some() || !method_names.insert(symbol.name.clone()) {
                return Err(fail(
                    method_name.span.clone(),
                    "Protocol method names must be unqualified and distinct",
                ));
            }
            let mut signatures = Vec::new();
            let mut wrappers = Vec::new();
            let mut captures = Vec::new();
            let mut arities = BTreeSet::new();
            for params in &items[1..] {
                if matches!(params.kind, Kind::String(_)) {
                    continue;
                }
                let Kind::Vector(parameters) = &params.kind else {
                    return Err(fail(
                        params.span.clone(),
                        "Protocol signature requires a fixed parameter vector",
                    ));
                };
                if parameters.is_empty() || !arities.insert(parameters.len()) {
                    return Err(fail(
                        params.span.clone(),
                        "Protocol signatures require a receiver and distinct arities",
                    ));
                }
                let mut names = BTreeSet::new();
                let mut schema = Vec::new();
                for parameter in parameters {
                    let Kind::Symbol(symbol) = &parameter.kind else {
                        return Err(fail(
                            parameter.span.clone(),
                            "Protocol parameters require symbols",
                        ));
                    };
                    if symbol.namespace.is_some()
                        || symbol.name == "&"
                        || !names.insert(symbol.name.clone())
                    {
                        return Err(fail(
                            parameter.span.clone(),
                            "Protocol parameters must be unqualified fixed names",
                        ));
                    }
                    schema.push(self.literal_form(
                        parameter,
                        Literal::String(symbol.name.encode_utf16().collect()),
                    ));
                }
                let key_index = bindings.len();
                let descriptor =
                    self.protocol_key_binding(params, protocol, &symbol.name, parameters.len(), schema, stable);
                let key = self.fresh_binding(params, descriptor);
                let key_value = self.local(params, key.id);
                bindings.push(key);
                if protocol.namespace() == "suss.core"
                    && protocol.name() == "IFn"
                    && symbol.name == "-invoke"
                {
                    // A call with k arguments to a value that isn't a closure
                    // looks up this key, for signature arity k + 1, in the
                    // runtime's out-of-line call path (ADR-0004).
                    let arity = self.literal_form(params, Literal::Long(parameters.len() as i64));
                    let register = self.nominal(params, Nominal::CallableKeyRegister, vec![arity, key_value.clone()]);
                    // Bound after the bundle, which holds only the keys.
                    registrations.push(self.fresh_binding(params, register));
                }
                let namespace = self.environment.current_namespace(self.phase).to_owned();
                self.environment
                    .declare_cell(self.phase, &namespace, &symbol.name)?;
                // The dispatcher's native table is the method's original
                // wrapper, not the public var's current value (#279).
                let cell = Hir {
                    source: None,
                    span: method_name.span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::GlobalCell(
                        self.environment
                            .protocol_native(protocol, Some(&symbol.name), self.privileged),
                    )),
                };
                // IFn's emitted JS methods omit the physical receiver formal.
                // Explicit -invoke still passes the target in its argument list,
                // so nominal dispatch selects the next source method arity.
                let dispatcher = if protocol.namespace() == "suss.core"
                    && protocol.name() == "IFn"
                    && symbol.name == "-invoke"
                {
                    let schema = (0..=parameters.len())
                        .map(|_| self.literal_form(params, Literal::String(vec![])))
                        .collect();
                    let next = self.stable_key(params, protocol, &symbol.name, parameters.len() + 1, schema);
                    let next = self.fresh_binding(params, next);
                    let next_value = self.local(params, next.id);
                    bindings.push(next);
                    self.nominal(
                        params,
                        Nominal::IFnLiveDispatcher,
                        vec![key_value, cell, next_value],
                    )
                } else {
                    self.nominal(params, Nominal::LiveDispatcher, vec![key_value, cell])
                };
                let dispatcher = self.fresh_binding(params, dispatcher);
                captures.push(dispatcher.id);
                if via_metadata && !captures.contains(&bindings[0].id) {
                    captures.push(bindings[0].id);
                }
                let callee = self.local(params, dispatcher.id);
                // Dispatcher locals are not part of the public protocol bundle.
                let mut wrapper_params = Vec::new();
                let mut arguments = Vec::new();
                for parameter in parameters {
                    let Kind::Symbol(symbol) = &parameter.kind else {
                        unreachable!()
                    };
                    let id = BindingId(self.next);
                    self.next += 1;
                    wrapper_params.push(Parameter {
                        id,
                        name: symbol.name.clone(),
                        metadata: parameter.metadata.clone(),
                        span: parameter.span.clone(),
                    });
                    arguments.push(self.local(parameter, id));
                }
                let call = |callee, arguments| Hir {
                    source: None,
                    span: declaration.span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Call { callee: Box::new(callee), arguments }),
                };
                let mut body = call(callee, arguments.clone());
                if via_metadata {
                    let marker = self.local(params, bindings[0].id);
                    let method = self.metadata_method(method_name, arguments[0].clone(), marker)?;
                    let method = self.fresh_binding(method_name, method);
                    let read = self.local(method_name, method.id);
                    let node = |kind| Hir {
                        source: None,
                        span: declaration.span.clone(),
                        metadata: Vec::new(),
                        ty: Type::Value,
                        kind: std::sync::Arc::new(kind),
                    };
                    let found = node(Expression::If {
                        condition: Box::new(read.clone()),
                        consequent: Box::new(call(read, arguments)),
                        alternative: Box::new(body),
                    });
                    body = node(Expression::Let { bindings: vec![method], body: Box::new(found) });
                }
                wrappers.push(Method { variadic: false, parameters: wrapper_params, body: Box::new(body) });
                definitions.push((method_name.clone(), dispatcher));
                signatures.push((parameters.len(), key_index));
            }
            if signatures.is_empty() {
                return Err(fail(
                    declaration.span.clone(),
                    "Protocol method requires a signature",
                ));
            }
            let function = Hir {
                source: None,
                span: declaration.span.clone(),
                metadata: declaration.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::GeneralFunction {
                    methods: wrappers,
                    captures,
                    self_binding: None,
                rest_class: None,
                    once: None,
                }),
            };
            methods.push(ProtocolMethod {
                name: symbol.name.clone(),
                signatures,
                via_metadata,
            });
            // Store each complete method definition after its dispatcher bindings.
            definitions.push((
                method_name.clone(),
                self.fresh_binding(declaration, function),
            ));
        }
        self.environment.set_protocol(protocol.clone(), methods, self.privileged);
        let bundle = self.nominal(
            form,
            Nominal::Array,
            bindings
                .iter()
                .map(|binding| self.local(form, binding.id))
                .collect(),
        );
        let protocol_value = self.nominal(form, Nominal::Protocol, vec![bundle]);
        let protocol_binding = self.fresh_binding(form, protocol_value);
        let protocol_value = self.local(form, protocol_binding.id);
        bindings.push(protocol_binding);
        bindings.extend(registrations);
        let protocol = protocol.clone();
        let mut effects = vec![
            self.protocol_native_definition(form, &protocol, None, protocol_value.clone()),
            self.nominal_definition(form, name, protocol_value.clone())?,
        ];
        // Only the last entry for each method is the complete wrapper; preceding
        // entries are the captured dispatcher bindings, initialized in order.
        for (method_name, binding) in definitions {
            if matches!(*binding.value.kind, Expression::GeneralFunction { .. }) {
                let value = self.local(&method_name, binding.id);
                bindings.push(binding);
                let Kind::Symbol(symbol) = &method_name.kind else {
                    unreachable!()
                };
                effects.push(self.protocol_native_definition(
                    form,
                    &protocol,
                    Some(&symbol.name),
                    value.clone(),
                ));
                effects.push(self.nominal_definition(form, &method_name, value)?);
            } else {
                bindings.push(binding);
            }
        }
        // A bare fragment lacks the Symbol type. Preserve the truth of
        // defprotocol with its protocol value until quoting is available.
        let symbols = suss_reader::Symbol {
            namespace: Some("suss.core".into()),
            name: "Symbol".into(),
        };
        let result = if self.environment.current_namespace(self.phase) == "suss.core"
        {
            self.literal_form(form, Literal::Nil)
        } else if self.environment.resolve(self.phase, &symbols, name.span.clone()).is_err() {
            protocol_value
        } else {
            let part = |kind| Form {
                span: name.span.clone(),
                metadata: Vec::new(),
                kind,
            };
            self.form(&part(Kind::List(vec![
                part(Kind::Symbol(suss_reader::Symbol::new("quote"))),
                part(name.kind.clone()),
            ])))?
        };
        effects.push(result);
        let body = self.do_hir(form, effects);
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings,
                body: Box::new(body),
            }),
        })
    }
}
