//! Validate extensions and install their effects in source order.
use super::*;

impl Analyzer<'_> {
    /// Core abstractions of built-in and host types are closed to user code, as
    /// Clojure's interfaces on its built-in classes are (design decision
    /// 2026-10-25). User protocols may still extend them, and user types may
    /// implement core protocols. This keeps built-in hashing and equality native.
    /// Extension of a privileged core protocol or of Object methods.
    pub(super) fn extends_core_protocol(&self, args: &[Form]) -> bool {
        args.iter().filter(|arg| matches!(arg.kind, Kind::Symbol(_))).any(|protocol| {
            matches!(&protocol.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == "Object")
                || self.named_global(protocol).is_ok_and(|global| self.privileged_definition(&global))
        })
    }
    /// Whether user code names core's `Object`. No value of another type
    /// belongs to it, unlike the class of Clojure.
    pub(super) fn names_object(&self, class: &Form) -> bool {
        !self.privileged && matches!(&class.kind, Kind::Symbol(symbol) if symbol.name == "Object"
            && (symbol.namespace.is_some() || !self.locals.contains_key("Object")))
            && self.named_global(class).is_ok_and(|global| self.privileged_definition(&global))
    }
    pub(super) fn check_builtin_extension(&self, class: &Form, args: &[Form]) -> Result<(), Diagnostic> {
        if self.privileged {
            return Ok(());
        }
        // Identity, not spelling: user code that redefines core names (for
        // example by evaluating core source) defines ordinary user types.
        let runtime_class = |analyzer: &Self| matches!(&class.kind, Kind::Symbol(symbol)
            if analyzer.environment.resolve(analyzer.phase, symbol, class.span.clone())
                .is_ok_and(|binding| matches!(binding, ResolvedBinding::Core { .. } | ResolvedBinding::NumericClass { .. })));
        let builtin = NativeKind::from_form(class).is_some()
            || matches!(&class.kind, Kind::Symbol(symbol) if symbol.namespace.is_some() || !self.locals.contains_key(&symbol.name))
                && (self.named_global(class).is_ok_and(|global| self.privileged_definition(&global)) || runtime_class(self));
        if !builtin {
            return Ok(());
        }
        for protocol in args.iter().filter(|arg| matches!(arg.kind, Kind::Symbol(_))) {
            let object = matches!(&protocol.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == "Object");
            let core = object
                || self.named_global(protocol).is_ok_and(|global| self.privileged_definition(&global));
            if core {
                return Err(fail(
                    protocol.span.clone(),
                    "Core protocols of built-in types cannot be extended outside suss.core",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn native_protocol_extensions(
        &mut self,
        form: &Form,
        args: &[Form],
        kind: NativeKind,
    ) -> Result<Vec<Hir>, Diagnostic> {
        let mut effects = Vec::new();
        let mut index = 0;
        while index < args.len() {
            let protocol_name = &args[index];
            index += 1;
            let global = self.named_global(protocol_name)?;
            let methods = self
                .environment
                .protocols
                .get(&global)
                .cloned()
                .ok_or_else(|| {
                    fail(
                        protocol_name.span.clone(),
                        "Extension requires a declared protocol",
                    )
                })?;
            let protocol = self.protocol_native_value(protocol_name, &global, None);
            effects.push(self.nominal(protocol_name, Nominal::NativeMarker(kind), vec![protocol]));
            while index < args.len() && matches!(args[index].kind, Kind::List(_)) {
                let method_form = &args[index];
                index += 1;
                let Kind::List(items) = &method_form.kind else {
                    unreachable!()
                };
                let Some(method_name) = items.first() else {
                    return Err(fail(method_form.span.clone(), "Empty extension method"));
                };
                let Kind::Symbol(symbol) = &method_name.kind else {
                    return Err(fail(
                        method_name.span.clone(),
                        "Extension method requires a name",
                    ));
                };
                let method = methods
                    .iter()
                    .find(|method| method.name == symbol.name && symbol.namespace.is_none())
                    .ok_or_else(|| {
                        fail(
                            method_name.span.clone(),
                            "Method is not declared by this protocol",
                        )
                    })?;
                let signatures = if items
                    .get(1)
                    .is_some_and(|item| matches!(item.kind, Kind::Vector(_)))
                {
                    vec![&items[1..]]
                } else {
                    items[1..]
                        .iter()
                        .map(|item| {
                            if let Kind::List(items) = &item.kind {
                                Ok(items.as_slice())
                            } else {
                                Err(fail(
                                    item.span.clone(),
                                    "Extension signature requires a list",
                                ))
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()?
                };
                if signatures.is_empty() {
                    return Err(fail(
                        method_form.span.clone(),
                        "Extension method requires a signature",
                    ));
                }
                for signature in &signatures {
                    let Some(params) = signature.first() else {
                        return Err(fail(method_form.span.clone(), "Empty extension signature"));
                    };
                    let Kind::Vector(parameters) = &params.kind else {
                        return Err(fail(
                            params.span.clone(),
                            "Extension signature requires a parameter vector",
                        ));
                    };
                    if !method
                        .signatures
                        .iter()
                        .any(|(arity, _)| *arity == parameters.len())
                    {
                        return Err(fail(
                            params.span.clone(),
                            "Extension arity is not declared by this protocol",
                        ));
                    }
                }
                // Base-type assignment replaces one entire multi-arity function,
                // unlike independent prototype slots on a nominal extension.
                let operator = Form {
                    span: method_name.span.clone(),
                    metadata: Vec::new(),
                    kind: Kind::Symbol(suss_reader::Symbol {
                        namespace: None,
                        name: "fn*".into(),
                    }),
                };
                let mut function_items = vec![operator];
                // Destructured parameters and conditions, as `fn` has them.
                function_items.extend(self.destructured_function_arguments(method_form, &items[1..], true)?);
                let function_form = Form {
                    span: method_form.span.clone(),
                    metadata: method_form.metadata.clone(),
                    kind: Kind::List(function_items),
                };
                let implementation = self.form(&function_form)?;
                let method_value =
                    self.protocol_native_value(method_name, &global, Some(&method.name));
                effects.push(self.nominal(
                    form,
                    Nominal::NativeSet(kind),
                    vec![method_value, implementation],
                ));
            }
        }
        Ok(effects)
    }
    pub(super) fn protocol_extensions(
        &mut self,
        form: &Form,
        args: &[Form],
        class: Hir,
        fields: &[Form],
        context: MethodContext,
        type_declaration: &Form,
    ) -> Result<Vec<Hir>, Diagnostic> {
        // Inline methods of a type (deftype, or extend-type of the type inside
        // its own intrinsic body) own its mutable fields. Other extensions keep
        // the enclosing owner, so closures created in method bodies keep it.
        let outer = self.field_owner;
        if context != MethodContext::Extension {
            if let Expression::Local(owner) = *class.kind {
                self.field_owner = Some(owner);
            }
        }
        let effects = self.protocol_extension_effects(form, args, class, fields, context, type_declaration);
        self.field_owner = outer;
        effects
    }
    fn protocol_extension_effects(
        &mut self,
        form: &Form,
        args: &[Form],
        class: Hir,
        fields: &[Form],
        context: MethodContext,
        type_declaration: &Form,
    ) -> Result<Vec<Hir>, Diagnostic> {
        let mut effects = Vec::new();
        let mut index = 0;
        while index < args.len() {
            let protocol_name = &args[index];
            index += 1;
            if matches!(&protocol_name.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == "Object")
            {
                let mut groups: Vec<(Form, String, Vec<Method>)> = Vec::new();
                while index < args.len() && matches!(args[index].kind, Kind::List(_)) {
                    let method_form = &args[index];
                    index += 1;
                    let Kind::List(items) = &method_form.kind else {
                        unreachable!()
                    };
                    let Some(method_name) = items.first() else {
                        return Err(fail(method_form.span.clone(), "Empty Object method"));
                    };
                    let Kind::Symbol(symbol) = &method_name.kind else {
                        return Err(fail(
                            method_name.span.clone(),
                            "Object method requires a name",
                        ));
                    };
                    if symbol.namespace.is_some() {
                        return Err(fail(
                            method_name.span.clone(),
                            "Object method requires an unqualified name",
                        ));
                    }
                    let name = Self::object_method_name(method_name, &symbol.name)?;
                    // Pinned add-obj-methods assigns prototype.__proto__; its
                    // inherited setter changes the prototype instead of storing
                    // an ordinary method. The prototype adapter is unfinished.
                    if name == "__proto__" {
                        return Err(fail(
                            method_name.span.clone(),
                            "Object __proto__ methods require unsupported prototype mutation",
                        ));
                    }
                    let group =
                        if let Some(group) = groups.iter().position(|(_, key, _)| key == &name) {
                            group
                        } else {
                            groups.push((method_name.clone(), name, Vec::new()));
                            groups.len() - 1
                        };
                    let signatures = if items
                        .get(1)
                        .is_some_and(|item| matches!(item.kind, Kind::Vector(_)))
                    {
                        vec![&items[1..]]
                    } else {
                        if context == MethodContext::Inline {
                            return Err(fail(
                                method_form.span.clone(),
                                "deftype overloads require separate method forms with parameter vectors",
                            ));
                        }
                        let mut signatures = Vec::new();
                        for signature in &items[1..] {
                            let Kind::List(items) = &signature.kind else {
                                return Err(fail(
                                    signature.span.clone(),
                                    "Object extension signature requires a list",
                                ));
                            };
                            signatures.push(items.as_slice());
                        }
                        if signatures.is_empty() {
                            return Err(fail(
                                method_form.span.clone(),
                                "Object method requires a signature",
                            ));
                        }
                        signatures
                    };
                    for signature in signatures {
                        // Pinned core.cljc adapt-obj-params anchors this-as outside
                        // the loop, with only user parameters replaced by recur.
                        let (signature, variadic, rest_parameter) =
                            Self::normalize_function_method(method_form, signature)?;
                        let (implementation, _) = self.fixed_function_fields(
                            method_form,
                            &signature,
                            true,
                            fields,
                            true,
                            true,
                            rest_parameter,
                            Some(type_declaration),
                        )?;
                        let mut implementation = implementation;
                        let Expression::Function {
                            parameters, body, ..
                        } = implementation.take_kind()
                        else {
                            unreachable!()
                        };
                        groups[group].2.push(Method { parameters, body, variadic });
                    }
                }
                for (method_name, name, mut methods) in groups {
                    methods.reverse();
                    let mut arities = BTreeSet::new();
                    methods.retain(|method| arities.insert((method.parameters.len(), method.variadic)));
                    methods.reverse();
                    let mut captures = BTreeSet::new();
                    for method in &methods {
                        let bound = method
                            .parameters
                            .iter()
                            .map(|parameter| parameter.id)
                            .collect();
                        free_bindings(&method.body, &bound, &mut captures);
                    }
                    let variadic: Vec<_> = methods.iter().filter(|method| method.variadic).collect();
                    if variadic.len() > 1 || variadic.first().is_some_and(|method| {
                        methods.iter().any(|fixed| !fixed.variadic
                            && fixed.parameters.len() > method.parameters.len() - 1)
                    }) {
                        return Err(fail(method_name.span.clone(),
                            "Object method requires one variadic signature with no larger fixed arity"));
                    }
                    let rest_class = if variadic.is_empty() { None } else {
                        Some(self.environment.resolve(self.phase, &suss_reader::Symbol {
                            namespace: Some("suss.core".into()), name: "IndexedSeq".into(),
                        }, method_name.span.clone())?.global().clone())
                    };
                    let kind = if methods.len() == 1 && !methods[0].variadic {
                        let method = methods.remove(0);
                        Expression::Function {
                            parameters: method.parameters,
                            body: method.body,
                            captures: captures.into_iter().collect(),
                            once: None,
                        }
                    } else {
                        Expression::GeneralFunction {
                            methods,
                            captures: captures.into_iter().collect(),
                            once: None,
                            self_binding: None,
                rest_class,
                        }
                    };
                    let implementation = Hir {
                        source: None,
                        span: method_name.span.clone(),
                        metadata: method_name.metadata.clone(),
                        ty: Type::Value,
                        kind: std::sync::Arc::new(kind),
                    };
                    let key = self
                        .literal_form(&method_name, Literal::String(name.encode_utf16().collect()));
                    effects.push(self.nominal(
                        &method_name,
                        Nominal::ObjectSet,
                        vec![class.clone(), key, implementation],
                    ));
                }
                continue;
            }
            let global = self.named_global(protocol_name)?;
            let methods = self
                .environment
                .protocols
                .get(&global)
                .cloned()
                .ok_or_else(|| {
                    fail(
                        protocol_name.span.clone(),
                        "Extension requires a declared protocol",
                    )
                })?;
            let protocol = Hir {
                source: None,
                span: protocol_name.span.clone(),
                metadata: protocol_name.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Global(global.clone())),
            };
            // An inline implementation uses InlineMarker on the live protocol
            // descriptor Key(0), so a later extend-type on that same protocol
            // throws (#810). A record's core protocols and the name-keyed
            // direct_marker keep Marker, so IPrintWithWriter overrides and
            // redeclared protocols remain valid.
            let marker_op = if context == MethodContext::Inline
                || context == MethodContext::Intrinsic && !self.environment.core_protocols.contains(&global)
            {
                Nominal::InlineMarker
            } else {
                Nominal::Marker
            };
            let marker = self.nominal(protocol_name, Nominal::Key(0), vec![protocol.clone()]);
            effects.push(self.nominal(protocol_name, marker_op, vec![class.clone(), marker]));
            // Validate the live protocol value before publishing name membership.
            if global.namespace() != "suss.core" {
                let marker = self.direct_marker(protocol_name, &global);
                effects.push(self.nominal(protocol_name, Nominal::Marker, vec![class.clone(), marker]));
            }
            while index < args.len() && matches!(args[index].kind, Kind::List(_)) {
                let method_form = &args[index];
                index += 1;
                let Kind::List(items) = &method_form.kind else {
                    unreachable!()
                };
                let Some(method_name) = items.first() else {
                    return Err(fail(method_form.span.clone(), "Empty extension method"));
                };
                let Kind::Symbol(symbol) = &method_name.kind else {
                    return Err(fail(
                        method_name.span.clone(),
                        "Extension method requires a name",
                    ));
                };
                let method = methods
                    .iter()
                    .find(|method| method.name == symbol.name && symbol.namespace.is_none())
                    .ok_or_else(|| {
                        fail(
                            method_name.span.clone(),
                            "Method is not declared by this protocol",
                        )
                    })?;
                let mut signatures = Vec::new();
                if items
                    .get(1)
                    .is_some_and(|item| matches!(item.kind, Kind::Vector(_)))
                {
                    signatures.push(&items[1..]);
                } else {
                    if context == MethodContext::Inline {
                        return Err(fail(
                            method_form.span.clone(),
                            "deftype overloads require separate method forms with parameter vectors",
                        ));
                    }
                    for signature in &items[1..] {
                        let Kind::List(signature) = &signature.kind else {
                            return Err(fail(
                                method_form.span.clone(),
                                "Extension signature requires a list",
                            ));
                        };
                        signatures.push(signature.as_slice());
                    }
                }
                if signatures.is_empty() {
                    return Err(fail(
                        method_form.span.clone(),
                        "Extension method requires a signature",
                    ));
                }
                for signature in signatures {
                    let Some(params) = signature.first() else {
                        return Err(fail(method_form.span.clone(), "Empty extension signature"));
                    };
                    let Kind::Vector(parameters) = &params.kind else {
                        return Err(fail(
                            params.span.clone(),
                            "Extension signature requires a parameter vector",
                        ));
                    };
                    let key_index = method
                        .signatures
                        .iter()
                        .find(|(arity, _)| *arity == parameters.len())
                        .map(|(_, key)| *key)
                        .ok_or_else(|| {
                            fail(
                                params.span.clone(),
                                "Extension arity is not declared by this protocol",
                            )
                        })?;
                    let (implementation, _) = self.fixed_function_fields(
                        method_form,
                        signature,
                        true,
                        fields,
                        context != MethodContext::Extension,
                        false,
                        None,
                        Some(type_declaration),
                    )?;
                    let key =
                        self.nominal(method_name, Nominal::Key(key_index), vec![protocol.clone()]);
                    effects.push(self.nominal(
                        method_form,
                        Nominal::Set,
                        vec![class.clone(), key, implementation],
                    ));
                }
            }
        }
        Ok(effects)
    }
}
