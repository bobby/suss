use super::*;

impl Analyzer<'_> {
    pub(super) fn global_value(
        &mut self,
        symbol: &suss_reader::Symbol,
        span: Range<usize>,
    ) -> Result<(Expression, Type), Diagnostic> {
        let binding = self.environment.resolve(self.phase, symbol, span.clone())?;
        let global = binding.global();
        if !self.privileged && super::super::bootstrap::is_core_private(global.name()) && self.privileged_definition(global) {
            return Err(fail(span, format!("{} is private to suss.core", global.name())));
        }
        if !self.privileged {
            self.environment.check_var_access(global, self.environment.current_namespace(self.phase), span.clone())?;
        }
        if let Some(info) = self.constant_definitions.get(global)
            && let Some(constant) = &info.constant
            && let Some(initializer) = info.initializer.as_deref()
        {
            // Read the initialized revision preceding this top-level form.
            // Copying its literal would allocate distinct BigInt/Ratio objects
            // on every use and lose the constant's observable identity.
            return Ok((Expression::Global(constant.clone()), initializer.ty));
        }
        match binding {
            ResolvedBinding::NumericClass { kind, .. } => Ok((Expression::Nominal { operation: Nominal::NumericClass(kind), arguments: vec![] }, Type::Value)),
            ResolvedBinding::Cell(global) => {
                let global = self.core_reference_link(&global).unwrap_or(global);
                Ok((Expression::Global(global), Type::Value))
            }
            ResolvedBinding::Core { global, export: None } if self.privileged => {
                let link = self.environment.core_link_cell(&global);
                Ok((Expression::Global(link), Type::Value))
            }
            ResolvedBinding::Arithmetic { global, .. } | ResolvedBinding::Core { global, .. } => {
                if self.privileged {
                    // Shipped core reads its own copy, never a user redefinition.
                    let link = self.environment.bootstrap_link(&global);
                    return Ok((Expression::Global(link), Type::Value));
                }
                self.environment.materialize_bootstrap(global.clone());
                Ok((Expression::Global(global), Type::Value))
            }
            _ => Err(fail(
                span,
                "Bootstrap core function/macro values are not materialized yet",
            )),
        }
    }

    pub(super) fn dynamic_metadata(name: &Form) -> bool {
        name.metadata.iter().any(|metadata| match &metadata.kind {
            Kind::Map(entries) => entries.chunks(2).any(|pair| {
                matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none() && matches!(key.name.as_str(), "dynamic" | "redef"))
                    && !matches!(pair.get(1).map(|value| &value.kind), Some(Kind::Nil | Kind::Bool(false)) | None)
            }),
            Kind::Keyword(key) => key.namespace.is_none() && matches!(key.name.as_str(), "dynamic" | "redef"),
            _ => false,
        })
    }
    /// The direct-link callee for a call of `global`, in an AOT build (#360).
    pub(super) fn direct_link(&self, global: &Global) -> Option<usize> {
        // Core calls its own definitions, which it reads through their core
        // link cells; user AOT code calls user definitions.
        let global = if self.privileged {
            if !self.environment.core_image_links {
                return None;
            }
            global.core_var_of_link()?
        } else if self.environment.direct_linking && global.namespace() != "suss.core" {
            global.clone()
        } else {
            return None;
        };
        self.environment.direct_links.get(&global)
            .filter(|&&(_, definition)| !self.privileged || self.fragment_links.contains(&definition))
            .map(|&(slot, definition)| link_pair(slot, definition))
    }
    /// Shipped core's own definitions are direct-linked, except dynamic and
    /// `^:redef` vars (as in Clojure), including ones a later form redeclares.
    pub(super) fn core_link(&mut self, global: &Global, dynamic: bool) -> Option<Global> {
        (self.privileged && !dynamic && global.namespace() == "suss.core")
            .then(|| self.environment.core_link_cell(global))
    }
    /// A privileged reference to a direct-linked core definition: only when
    /// that definition (or its declaration) registered a link cell.
    pub(super) fn core_reference_link(&mut self, global: &Global) -> Option<Global> {
        if !self.privileged || global.namespace() != "suss.core" {
            return None;
        }
        self.environment.existing_core_link(global)
    }
    /// The current binding was defined by compiler-authored source, such as
    /// the shipped core, rather than by user code reusing a core name.
    /// Whether arithmetic and comparisons keep the coercing primitives that
    /// core's pinned source relies on (#286). Source in `suss.core` keeps
    /// them, whether shipped or loaded directly, so core behaves the same
    /// either way; every other namespace gets Clojure's number-only operands.
    pub(in super::super) fn coercing_operands(&self) -> bool {
        self.privileged || self.environment.current_namespace(self.phase) == "suss.core"
    }
    pub(in super::super) fn privileged_definition(&self, global: &Global) -> bool {
        self.environment
            .definition_info(global)
            .and_then(|info| info.origin.as_ref())
            .is_some_and(|origin| origin.is_privileged())
    }
    /// Whether `resolved` is core's `name`, called where it can't be
    /// redefined: from direct-linked user code (#360), or from core through
    /// its link cell.
    pub(super) fn linked_core_call(&self, resolved: &Option<ResolvedBinding>, name: &str) -> bool {
        let Some(ResolvedBinding::Cell(global)) = resolved else { return false };
        if global.namespace() != "suss.core" || global.name() != name {
            return false;
        }
        if self.privileged {
            self.direct_link(global).is_some()
        } else {
            self.environment.direct_linking
        }
    }
    /// The protocol whose method `resolved` is, for a call with `count`
    /// operands (the receiver first), when the call may dispatch at its site:
    /// from core, or from direct-linked user code, as Clojure's call sites
    /// test the receiver's class whatever the var later holds. IFn's -invoke
    /// keeps its own dispatcher.
    pub(super) fn protocol_call_site(&self, resolved: &Option<ResolvedBinding>, count: usize) -> Option<Global> {
        let Some(ResolvedBinding::Cell(global)) = resolved else { return None };
        if count == 0 || count > crate::runtime_abi::MAX_FIXED as usize {
            return None;
        }
        let allowed = if self.privileged {
            global.namespace() == "suss.core"
        } else {
            self.environment.direct_linking
        };
        if !allowed {
            return None;
        }
        self.environment
            .protocols
            .iter()
            .find(|(protocol, methods)| {
                protocol.phase() == self.phase
                    && protocol.namespace() == global.namespace()
                    && !(protocol.namespace() == "suss.core" && protocol.name() == "IFn")
                    && methods.iter().any(|method| {
                        !method.via_metadata && method.name == global.name() && method.signatures.iter().any(|(n, _)| *n == count)
                    })
            })
            .map(|(protocol, _)| protocol.clone())
    }
    /// `(m x a …)` for protocol method m (#378): an object receiver whose
    /// descriptor has the method calls it directly, through the site's cached
    /// method lookup and closure call; anything else calls m, whose
    /// dispatcher also tries native and default implementations and raises
    /// the protocol's error. Operands are evaluated once, in order.
    pub(super) fn protocol_site_call(&mut self, form: &Form, items: &[Form], protocol: &Global) -> Result<Hir, Diagnostic> {
        let Kind::Symbol(symbol) = &items[0].kind else { unreachable!("protocol call by symbol") };
        let mut bindings = Vec::with_capacity(items.len() - 1);
        for item in &items[1..] {
            let value = self.form(item)?;
            bindings.push(self.fresh_binding(item, value));
        }
        let locals = bindings
            .iter()
            .map(|binding| {
                let mut local = self.local(form, binding.id);
                local.ty = binding.value.ty;
                local
            })
            .collect::<Vec<_>>();
        let callee = self.form(&items[0])?;
        let callee = match &*callee.kind {
            Expression::Global(global) => match self.direct_link(global) {
                Some(link) => self.nominal(&items[0], Nominal::DirectLinkRead(link), vec![]),
                None => callee,
            },
            _ => callee,
        };
        *self.source_nodes.last_mut().expect("source node fact slot") =
            Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(callee.clone()),
                arguments: bindings.iter().map(|binding| binding.value.clone()).collect::<Vec<_>>().into(),
            }));
        let call = |this: &mut Self, callee: Hir| -> Result<Hir, Diagnostic> {
            Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Call {
                    callee: Box::new(this.prepare_source_callee(form, callee, locals.len())?),
                    arguments: locals.clone(),
                }),
            })
        };
        let native = self.nominal(form, Nominal::NativeMethodGet, vec![callee.clone(), locals[0].clone()]);
        let slow = call(self, callee)?;
        let node = |kind: Expression, ty: Type| Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty,
            kind: std::sync::Arc::new(kind),
        };
        // The method: an object's, from its descriptor through the site's
        // cache; any other receiver's native or default one, through the
        // protocol fn's tables and a second cache (#445); or nil. The protocol
        // fn is called in one place, for nil, to raise its error.
        // The site reads the method's key without creating it: only a method
        // definition creates a key (`stable_key`), so while it is unbound no
        // type has the method, and a definition bumps the protocol epoch.
        let key = self.environment.protocol_key(protocol, &symbol.name, locals.len());
        let key = node(Expression::Global(key), Type::Value);
        let key = self.fresh_binding(form, key);
        let key_read = self.local(form, key.id);
        let descriptor = self.nominal(form, Nominal::ObjectDescriptor, vec![locals[0].clone()]);
        let lookup = self.nominal(form, Nominal::MethodGet, vec![descriptor, key_read.clone()]);
        let bound = self.nominal(form, Nominal::IsDescriptor, vec![key_read]);
        let nil = || node(Expression::Literal(Literal::Nil), Type::Value);
        let lookup = node(
            Expression::If { condition: Box::new(bound), consequent: Box::new(lookup), alternative: Box::new(nil()) },
            Type::Value,
        );
        let lookup = node(Expression::Let { bindings: vec![key], body: Box::new(lookup) }, Type::Value);
        let test = self.nominal(form, Nominal::IsObject, vec![locals[0].clone()]);
        let lookup = node(
            Expression::If {
                condition: Box::new(test),
                consequent: Box::new(lookup),
                alternative: Box::new(native),
            },
            Type::Value,
        );
        let method = self.fresh_binding(form, lookup);
        let method_read = self.local(form, method.id);
        let direct = node(Expression::Call { callee: Box::new(method_read.clone()), arguments: locals.clone() }, Type::Value);
        let absent = node(Expression::NilTest(Box::new(method_read)), Type::Bool);
        let found = node(
            Expression::If { condition: Box::new(absent), consequent: Box::new(slow), alternative: Box::new(direct) },
            Type::Value,
        );
        let body = node(Expression::Let { bindings: vec![method], body: Box::new(found) }, Type::Value);
        Ok(node(Expression::Let { bindings, body: Box::new(body) }, Type::Value))
    }
    /// `(str a b …)` with 2 to 8 operands (#388): each operand's `(str x)`,
    /// in order, concatenated, which is what str's variadic arity computes,
    /// without its rest seq. Operands are evaluated once, in order, before
    /// any is converted, as for the call.
    pub(super) fn str_call(&mut self, form: &Form, items: &[Form]) -> Result<Hir, Diagnostic> {
        let mut bindings = Vec::with_capacity(items.len() - 1);
        for item in &items[1..] {
            let value = self.form(item)?;
            bindings.push(self.fresh_binding(item, value));
        }
        let locals = bindings
            .iter()
            .map(|binding| {
                let mut local = self.local(form, binding.id);
                local.ty = binding.value.ty;
                local
            })
            .collect::<Vec<_>>();
        let source_callee = self.form(&items[0])?;
        let mut callee = source_callee.clone();
        // This specialization is selected only for a fixed core call. An
        // AOT user's multi-argument str must keep that same original function
        // for each unary conversion, rather than invoking a rebound public
        // function once per operand. Value uses/aliases still read the var.
        if !self.privileged && self.environment.direct_linking {
            if let Expression::Global(global) = &*callee.kind {
                if global.namespace() == "suss.core" && global.name() == "str"
                    && self.privileged_definition(global)
                {
                    if let Some(link) = self.environment.existing_core_link(global) {
                        callee.kind = std::sync::Arc::new(Expression::Global(link));
                    }
                }
            }
        }
        let callee = match &*callee.kind {
            Expression::Global(global) => match self.direct_link(global) {
                Some(link) => self.nominal(&items[0], Nominal::DirectLinkRead(link), vec![]),
                None => callee,
            },
            _ => callee,
        };
        *self.source_nodes.last_mut().expect("source node fact slot") =
            Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(source_callee),
                arguments: bindings.iter().map(|binding| binding.value.clone()).collect::<Vec<_>>().into(),
            }));
        let node = |kind: Expression, ty: Type| Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty,
            kind: std::sync::Arc::new(kind),
        };
        // The text so far, bound once; a later long operand's digits are
        // appended to it directly, with no intermediate digit string.
        let mut text: Option<Hir> = None;
        for local in locals {
            let converted = node(
                Expression::Call {
                    callee: Box::new(self.prepare_source_callee(form, callee.clone(), 1)?),
                    arguments: vec![local.clone()],
                },
                Type::Value,
            );
            text = Some(match text {
                None => converted,
                Some(left) => {
                    let left = self.fresh_binding(form, left);
                    let read = self.local(form, left.id);
                    let test = self.nominal(form, Nominal::IsLongValue, vec![local.clone()]);
                    let append = self.nominal(form, Nominal::StringAppendLong, vec![read.clone(), local]);
                    let concat = self.nominal(form, Nominal::ConcatString, vec![read, converted]);
                    let choice = node(
                        Expression::If { condition: Box::new(test), consequent: Box::new(append), alternative: Box::new(concat) },
                        Type::Value,
                    );
                    node(Expression::Let { bindings: vec![left], body: Box::new(choice) }, Type::Value)
                }
            });
        }
        Ok(node(Expression::Let { bindings, body: Box::new(text.expect("operands")) }, Type::Value))
    }
    /// `(f a …)` where every operand is an i31 runs `fast` on the operands,
    /// and otherwise calls f (#387). Operands are evaluated once, in order.
    pub(super) fn small_integer_call(
        &mut self,
        form: &Form,
        items: &[Form],
        fast: impl FnOnce(&mut Self, &Form, Vec<Hir>) -> Hir,
    ) -> Result<Hir, Diagnostic> {
        self.typed_small_integer_call(form, items, fast, None)
    }
    /// The same, with the call's result through `cast`, for a callee whose
    /// result is always of the cast's kind, so both branches join raw (#387).
    pub(super) fn typed_small_integer_call(
        &mut self,
        form: &Form,
        items: &[Form],
        fast: impl FnOnce(&mut Self, &Form, Vec<Hir>) -> Hir,
        cast: Option<Nominal>,
    ) -> Result<Hir, Diagnostic> {
        let mut bindings = Vec::with_capacity(items.len() - 1);
        for item in &items[1..] {
            let value = self.form(item)?;
            bindings.push(self.fresh_binding(item, value));
        }
        let locals = bindings
            .iter()
            .map(|binding| {
                let mut local = self.local(form, binding.id);
                local.ty = binding.value.ty;
                local
            })
            .collect::<Vec<_>>();
        let callee = self.form(&items[0])?;
        let callee = match &*callee.kind {
            Expression::Global(global) => match self.direct_link(global) {
                Some(link) => self.nominal(&items[0], Nominal::DirectLinkRead(link), vec![]),
                None => callee,
            },
            _ => callee,
        };
        *self.source_nodes.last_mut().expect("source node fact slot") =
            Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(callee.clone()),
                arguments: bindings.iter().map(|binding| binding.value.clone()).collect::<Vec<_>>().into(),
            }));
        let call = Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call {
                callee: Box::new(self.prepare_source_callee(form, callee, locals.len())?),
                arguments: locals.clone(),
            }),
        };
        let call = match cast {
            Some(cast) => self.nominal(form, cast, vec![call]),
            None => call,
        };
        let test = self.nominal(form, Nominal::AllSmallIntegers, locals.clone());
        let fast = fast(self, form, locals);
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings,
                body: Box::new(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::If {
                        condition: Box::new(test),
                        consequent: Box::new(fast),
                        alternative: Box::new(call),
                    }),
                }),
            }),
        })
    }
    /// A call of core's `get`, `contains?`, `nth` or `first` in direct-linked
    /// code (#442, #433): the runtime's `operation` answers for the
    /// collections and keys it reads directly, and its undefined answer, for
    /// anything else, calls core's function. The operation takes the call's
    /// first `taken` operands, then `extra`, a constant (first's index 0).
    /// Operands evaluate once, in order.
    pub(super) fn lookup_call(
        &mut self,
        form: &Form,
        items: &[Form],
        operation: Nominal,
        taken: usize,
        extra: Option<Form>,
    ) -> Result<Hir, Diagnostic> {
        let count = items.len() - 1;
        let mut bindings = Vec::with_capacity(items.len());
        for item in items[1..].iter().chain(extra.as_ref()) {
            let value = self.form(item)?;
            bindings.push(self.fresh_binding(item, value));
        }
        let locals = bindings
            .iter()
            .map(|binding| {
                let mut local = self.local(form, binding.id);
                local.ty = binding.value.ty;
                local
            })
            .collect::<Vec<_>>();
        let mut callee = self.form(&items[0])?;
        let mut source_callee = None;
        // Clojure's inline nth also ignores root replacement on a native miss
        // (lists, strings, out-of-bounds indices, ...). Use the owned core body
        // there, preserving the public var in the source AST. Unknown/user
        // definitions and lexical shadows never enter this path.
        if operation == Nominal::VectorNth {
            if let Expression::Global(global) = &*callee.kind
                && global.namespace() == "suss.core" && global.name() == "nth"
                && self.privileged_definition(global)
                && let Some(link) = self.environment.existing_core_link(global)
            {
                source_callee = Some(callee.clone());
                callee.kind = std::sync::Arc::new(Expression::Global(link));
            }
        }
        let callee = match &*callee.kind {
            Expression::Global(global) => match self.direct_link(global) {
                Some(link) => self.nominal(&items[0], Nominal::DirectLinkRead(link), vec![]),
                None => callee,
            },
            _ => callee,
        };
        *self.source_nodes.last_mut().expect("source node fact slot") =
            Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(source_callee.unwrap_or_else(|| callee.clone())),
                arguments: bindings[..count].iter().map(|binding| binding.value.clone()).collect::<Vec<_>>().into(),
            }));
        let node = |kind: Expression, ty: Type| Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty,
            kind: std::sync::Arc::new(kind),
        };
        let call = node(
            Expression::Call {
                callee: Box::new(self.prepare_source_callee(form, callee, count)?),
                arguments: locals[..count].to_vec(),
            },
            Type::Value,
        );
        let operands = locals[..taken].iter().chain(&locals[count..]).cloned().collect();
        let fast = self.nominal(form, operation, operands);
        let answer = self.fresh_binding(form, fast);
        let read = self.local(form, answer.id);
        let missing = self.nominal(form, Nominal::IsFastPathMiss, vec![read.clone()]);
        let choose = node(
            Expression::If { condition: Box::new(missing), consequent: Box::new(call), alternative: Box::new(read) },
            Type::Value,
        );
        bindings.push(answer);
        Ok(node(Expression::Let { bindings, body: Box::new(choose) }, Type::Value))
    }
    pub(super) fn call(&mut self, form: &Form, items: &[Form]) -> Result<Hir, Diagnostic> {
        let mut callee = Box::new(self.form(&items[0])?);
        // A call of a direct-linked var calls its current definition (#360).
        if let Expression::Global(global) = &*callee.kind
            && let Some(link) = self.direct_link(global)
        {
            callee = Box::new(self.nominal(&items[0], Nominal::DirectLinkRead(link), vec![]));
        }
        let arguments = items[1..]
            .iter()
            .map(|arg| self.form(arg))
            .collect::<Result<Vec<_>, _>>()?;
        // A known closure called with another count compiles, as in Clojure:
        // the call reaches the definition's arity-error entry, which throws
        // Clojure's arity error when it runs (ADR-0004).
        *self.source_nodes.last_mut().expect("source node fact slot") =
            Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(callee.as_ref().clone()),
                arguments: arguments.clone().into(),
            }));
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call {
                callee: Box::new(self.prepare_source_callee(form, *callee, arguments.len())?),
                arguments,
            }),
        })
    }
}
