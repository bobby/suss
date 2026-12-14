use super::*;

impl<'a, 'store> AnalysisGraph<'a, 'store> {
    pub(super) fn ast(&mut self, hir: &Hir, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        let Some(source) = &hir.source else {
            return self.lowering(hir, depth);
        };
        let key = Arc::as_ptr(source) as usize;
        self.charge(1)?;
        if let Some((_, value)) = self.asts.get(&key) {
            return Ok(value.clone());
        }
        let value = self.task(Task::Ast(hir.clone()))?;
        self.asts.insert(key, (source.clone(), value));
        Ok(value)
    }
    pub(super) fn callable(&mut self, callable: &Arc<hir::SourceCallable>) -> Result<Value> {
        let key = Arc::as_ptr(callable) as usize;
        self.charge(1)?;
        if let Some((_, value)) = self.callables.get(&key) {
            return Ok(*value);
        }
        let value = self.task(Task::Callable(callable.clone()))?;
        self.callables.insert(key, (callable.clone(), value));
        Ok(value)
    }
    pub(super) fn callable_record(
        &mut self,
        slot: Value,
        callable: &hir::SourceCallable,
        depth: usize,
    ) -> Result<Value> {
        let mut methods = Vec::new();
        for method in &callable.methods {
            let mut parameters = Vec::new();
            for parameter in &method.parameters {
                let form = Form {
                    span: parameter.span.clone(),
                    metadata: parameter.metadata.clone(),
                    kind: Kind::Symbol(suss_reader::Symbol {
                        namespace: None,
                        name: parameter.name.clone(),
                    }),
                };
                parameters.push(self.form(&form, depth + 1)?);
            }
            let parameters = self.vector(&parameters)?;
            let body = self.ast(&method.body, depth + 1)?;
            let variadic = self.flag(method.variadic)?;
            methods.push(self.map(vec![
                ("suss/parameters", parameters),
                ("suss/body", body),
                ("suss/variadic", variadic),
            ])?);
        }
        let methods = self.vector(&methods)?;
        let variadic = self.flag(callable.variadic())?;
        let fixed = callable.max_fixed_arity().ok_or_else(|| {
            SessionError::Host(wasmtime::Error::msg(
                "Invalid source callable method or variadic parameter list",
            ))
        })?;
        let fixed = self.number(fixed)?;
        self.map_in_task_slot(
            slot,
            vec![
                ("suss/methods", methods),
                ("suss/variadic", variadic),
                ("suss/max-fixed-arity", fixed),
            ],
        )
    }
    pub(super) fn ast_record(&mut self, slot: Value, hir: &Hir, depth: usize) -> Result<Value> {
        let source = hir.source.as_ref().expect("source AST task");
        let quote = if source.form.metadata.is_empty()
            && let Kind::List(items) = &source.form.kind
            && items.len() == 2
            && matches!(&items[0].kind, Kind::Symbol(head)
                if head.namespace.is_none() && head.name == "quote")
        {
            Some(items)
        } else {
            None
        };
        let (form, quoted_datum) = if let Some(items) = quote {
            // One actual quoted datum is shared by the source form and the
            // const child's form/val, even when reader construction repeats
            // ordinary map/set occurrences elsewhere in the analysis graph.
            validate_form_data(&source.form, &mut |units| {
                self.session.charge_host_work(units)
            })?;
            let datum = self.form(&items[1], depth + 1)?;
            self.charge(0)?;
            let datum = self.recipe(Recipe::Alias(datum))?;
            let head = self.form(&items[0], depth + 1)?;
            self.charge(0)?;
            let form = self.recipe(Recipe::List(vec![head, datum]))?;
            (form, Some(datum))
        } else {
            (self.form(&source.form, depth + 1)?, None)
        };
        let env = self.environment(
            &source.namespace_snapshot,
            &source.scope,
            &source.locals,
            &source.fields,
            &source.function_scopes,
            source.context,
            depth + 1,
        )?;
        let lowering = self.lowering(hir, depth + 1)?;
        let mut fields = field_entries!(self; [("form", form), ("env", env), ("suss/lowering", lowering)]);
        if source.is_body {
            field_push!(self, fields; ("body?", self.flag(true)?));
        }
        // Genuine scalar source constants follow pinned analyzer.cljc's
        // analyze-keyword/analyze-form contract, not the physical HIR value.
        // Metadata wrappers, quotes and compound source ASTs need their own
        // source records; do not fabricate those from a lowered result.
        if source.form.metadata.is_empty()
            && matches!(
                &source.form.kind,
                Kind::Nil | Kind::Bool(_) | Kind::Number(_) | Kind::Long(_) | Kind::Uuid(_) | Kind::Pattern(_) | Kind::String(_) | Kind::Keyword(_)
            )
        {
            field_push!(self, fields; ("op", self.keyword("const")?));
            field_push!(self, fields; ("val", form));
        }
        // Source entries were analyzed exactly once before physical collection
        // construction. Empty and factory literals keep these same source ops.
        // Metadata wrappers are handled separately; do not infer their schema
        // from the enclosing form or its lowered with-meta call.
        if let Some(collection) = &source.node
            && matches!(
                collection.as_ref(),
                hir::SourceNode::Vector(_) | hir::SourceNode::Map(_) | hir::SourceNode::Set(_)
            )
        {
            let (operation, children) = match collection.as_ref() {
                hir::SourceNode::Vector(items) => {
                    ("vector", field_entries!(self; [("items", items.iter().collect::<Vec<_>>())]))
                }
                hir::SourceNode::Set(items) => {
                    ("set", field_entries!(self; [("items", items.iter().collect::<Vec<_>>())]))
                }
                hir::SourceNode::Map(items) => {
                    if items.len() % 2 != 0 {
                        return Err(SessionError::Host(wasmtime::Error::msg(
                            "Unpaired source map children",
                        )));
                    }
                    (
                        "map",
                        field_entries!(self; [
                            ("keys", items.iter().step_by(2).collect::<Vec<_>>()),
                            ("vals", items.iter().skip(1).step_by(2).collect::<Vec<_>>()),
                        ]),
                    )
                }
                _ => unreachable!("non-collection handled separately"),
            };
            field_push!(self, fields; ("op", self.keyword(operation)?));
            let mut names = Vec::new();
            for (name, children) in children {
                names.push(self.keyword(name)?);
                let mut records = Vec::new();
                for child in children {
                    records.push(self.ast(child, depth + 1)?);
                }
                field_push!(self, fields; (name, self.vector(&records)?));
            }
            // c4295f3 analyzer.cljc4392: vector keys AND [:items] are literals.
            // Map/set routes are outside this correction.
            field_push!(self, fields; ("children", self.vector(&names)?));
        }
        if let Some(node) = &source.node
            && let hir::SourceNode::Bindings {
                is_loop,
                is_letfn,
                bindings,
                body,
            } = node.as_ref()
        {
            field_push!(self, fields; ("op", self.keyword(if *is_letfn { "letfn" } else if *is_loop { "loop" } else { "let" })?));
            let mut records = Vec::new();
            for binding in bindings.iter() {
                records.push(self.local(binding, depth + 1)?);
            }
            field_push!(self, fields; ("bindings", self.vector(&records)?));
            field_push!(self, fields; ("body", self.ast(body, depth + 1)?));
            let bindings = self.keyword("bindings")?;
            let body = self.keyword("body")?;
            field_push!(self, fields; ("children", self.vector(&[bindings, body])?));
        }
        if let Some(hir::SourceNode::Try {
            body,
            handler,
            cleanup,
            payload,
        }) = source.node.as_deref()
        {
            field_push!(self, fields; ("op", self.keyword("try")?));
            field_push!(self, fields; ("body", self.ast(body, depth + 1)?));
            field_push!(self, fields; ("catch", self.ast(handler, depth + 1)?));
            let name = if let Some(payload) = payload {
                self.form(&payload.declaration, depth + 1)?
            } else {
                self.scalar(Literal::Nil)?
            };
            field_push!(self, fields; ("name", name));
            let mut children = vec![self.keyword("body")?, self.keyword("catch")?];
            let finally = if let Some(cleanup) = cleanup {
                children.push(self.keyword("finally")?);
                self.ast(cleanup, depth + 1)?
            } else {
                self.scalar(Literal::Nil)?
            };
            field_push!(self, fields; ("finally", finally));
            field_push!(self, fields; ("children", self.vector(&children)?));
        }
        if let Some(node) = &source.node {
            // These are original analyzed operands retained before dispatch or
            // storage lowering, not children reconstructed from physical HIR.
            let (operation, many, one) = match node.as_ref() {
                hir::SourceNode::Do { statements, result } => (
                    "do",
                    field_entries!(self; [("statements", statements.as_ref())]),
                    field_entries!(self; [("ret", result.as_ref())]),
                ),
                hir::SourceNode::If {
                    condition,
                    consequent,
                    alternative,
                } => (
                    "if",
                    vec![],
                    field_entries!(self; [
                        ("test", condition.as_ref()),
                        ("then", consequent.as_ref()),
                        ("else", alternative.as_ref()),
                    ]),
                ),
                hir::SourceNode::Recur(arguments) => {
                    ("recur", field_entries!(self; [("exprs", arguments.as_ref())]), vec![])
                }
                hir::SourceNode::Throw(exception) => {
                    ("throw", vec![], field_entries!(self; [("exception", exception.as_ref())]))
                }
                hir::SourceNode::Assign { target, value } => (
                    "set!",
                    vec![],
                    field_entries!(self; [("target", target.as_ref()), ("val", value.as_ref())]),
                ),
                hir::SourceNode::Invoke { callee, arguments } => (
                    "invoke",
                    field_entries!(self; [("args", arguments.as_ref())]),
                    field_entries!(self; [("fn", callee.as_ref())]),
                ),
                hir::SourceNode::Construct { class, arguments } => (
                    "new",
                    field_entries!(self; [("args", arguments.as_ref())]),
                    field_entries!(self; [("class", class.as_ref())]),
                ),
                hir::SourceNode::Future(body) => {
                    ("suss/future", vec![], field_entries!(self; [("body", body.as_ref())]))
                }
                hir::SourceNode::Await(value) => {
                    ("suss/await", vec![], field_entries!(self; [("value", value.as_ref())]))
                }
                _ => ("", vec![], vec![]),
            };
            if !operation.is_empty() {
                let op_key = match node.as_ref() {
                    hir::SourceNode::Do { .. } | hir::SourceNode::If { .. }
                    | hir::SourceNode::Recur(_) | hir::SourceNode::Throw(_)
                    | hir::SourceNode::Assign { .. } | hir::SourceNode::Invoke { .. }
                    | hir::SourceNode::Construct { .. } => "op",
                    _ => "op",
                };
                field_push!(self, fields; (op_key, self.keyword(operation)?));
                // Preserve the public analyzer's declared edge order.
                let names: &[&str] = match operation {
                    "do" => &["statements", "ret"],
                    "if" => &["test", "then", "else"],
                    "recur" => &["exprs"],
                    "throw" => &["exception"],
                    "set!" => &["target", "val"],
                    "invoke" => &["fn", "args"],
                    "new" => &["class", "args"],
                    "suss/future" => &["body"],
                    "suss/await" => &["value"],
                    _ => unreachable!(),
                };
                for (name, children) in many {
                    let mut records = Vec::new();
                    for child in children {
                        records.push(self.ast(child, depth + 1)?);
                    }
                    field_push!(self, fields; (name, self.vector(&records)?));
                }
                for (name, child) in one {
                    field_push!(self, fields; (name, self.ast(child, depth + 1)?));
                }
                let mut keywords = Vec::new();
                for name in names {
                    keywords.push(self.keyword(*name)?);
                }
                field_push!(self, fields; ("children", self.vector(&keywords)?));
            }
        }
        if let Some(node) = &source.node
            && let hir::SourceNode::WithMeta {
                expression,
                metadata,
                ..
            } = node.as_ref()
        {
            if expression.source.is_none() || metadata.source.is_none() {
                return Err(SessionError::Host(wasmtime::Error::msg(
                    "Incomplete metadata source children",
                )));
            }
            field_push!(self, fields; ("op", self.keyword("with-meta")?));
            field_push!(self, fields; ("meta", self.ast(metadata, depth + 1)?));
            field_push!(self, fields; ("expr", self.ast(expression, depth + 1)?));
            let meta = self.keyword("meta")?;
            let expr = self.keyword("expr")?;
            field_push!(self, fields; ("children", self.vector(&[meta, expr])?));
        }
        // Pinned analyzer.cljc2630–2655 retains quote syntax separately
        // from its literal const child. Use the actual retained source datum;
        // quoted collection constructor HIR is not a source child AST.
        if let Some(datum) = quoted_datum {
            let literal = self.flag(true)?;
            let mut constant = field_entries!(self; [
                ("op", self.keyword("const")?),
                ("env", env),
                ("literal?", literal),
                ("val", datum),
                ("form", datum),
            ]);
            if let Some(tag) = &source.tags.quoted_const_tag {
                let tag = match tag {
                    Some(tag) => self.form(tag, depth + 1)?,
                    None => self.form(
                        &Form {
                            kind: Kind::Nil,
                            span: 0..0,
                            metadata: vec![],
                        },
                        depth + 1,
                    )?,
                };
                field_push!(self, constant; ("tag", tag));
            }
            let constant = constant
                .into_iter()
                .map(|(key, value)| Ok((self.keyword(key)?, value)))
                .collect::<Result<Vec<_>>>()?;
            self.charge(0)?;
            let expr = self.recipe(Recipe::Map(constant))?;
            let expr_key = self.keyword("expr")?;
            field_extend!(self, fields; [
                ("op", self.keyword("quote")?),
                ("literal?", literal),
                ("expr", expr),
                ("children", self.vector(&[expr_key])?),
            ]);
        }
        // Only a genuine resolved source symbol is a local reference. A list
        // head may resolve to a local too, but its AST is an invocation, not a
        // reference. Share canonical declaration/initializer graph recipes.
        if matches!(&source.form.kind, Kind::Symbol(_)) {
            if let Some(hir::SourceBinding::Local(binding)) = &source.resolved {
                field_push!(self, fields; ("op", self.keyword("local")?));
                field_push!(self, fields; ("info", self.local(binding, depth + 1)?));
                field_push!(self, fields; ("name", self.form(&binding.declaration, depth + 1)?));
                field_push!(self, fields; ("local",
                    self.keyword(match binding.source_kind() {
                        hir::LocalKind::Let => "let",
            hir::LocalKind::LetFn => "letfn",
                        hir::LocalKind::Loop => "loop",
                        hir::LocalKind::Argument { .. } => "arg",
                        hir::LocalKind::FunctionName => "fn",
                        hir::LocalKind::Catch => "catch",
                    })?,
                ));
                if let hir::LocalKind::Argument { index, .. } = binding.source_kind() {
                    field_push!(self, fields; ("arg-id", self.number(index)?));
                }
                if let SourceRole::FunctionName {
                    variadic,
                    methods: Some(_),
                } = &binding.source_role
                {
                    field_push!(self, fields; ("variadic?", self.flag(*variadic)?));
                }
                if let Some(initializer) = &binding.initializer {
                    field_push!(self, fields; ("init", self.ast(initializer, depth + 1)?));
                }
            }
        }
        if matches!(&source.form.kind, Kind::Symbol(_))
            && let Some(hir::SourceBinding::Field(binding)) = &source.resolved
        {
            field_push!(self, fields; ("op", self.keyword("local")?));
            field_push!(self, fields; ("local", self.keyword("field")?));
            field_push!(self, fields; ("info", self.field(binding, depth + 1)?));
            field_push!(self, fields; ("name", self.form(&binding.declaration, depth + 1)?));
        }
        // Owned JS references retain their genuine source operation. They do
        // not manufacture a source namespace/declaration revision or extern map.
        if matches!(&source.form.kind, Kind::Symbol(_))
            && let Some(hir::SourceBinding::JavaScript { global }) = &source.resolved
        {
            let op = self.keyword("js-var")?;
            let name = self.symbol(&format!("js/{}", global.name()))?;
            let ns = self.symbol("js")?;
            let tag = self.symbol("js")?;
            let info = field_map!(self; [("op", op), ("name", name), ("ns", ns), ("tag", tag)])?;
            field_extend!(self, fields; [
                ("op", op),
                ("name", name),
                ("ns", ns),
                ("tag", tag),
                ("info", info),
            ]);
        }
        let resolved_var = if matches!(&source.form.kind, Kind::Symbol(_))
            && let Some(hir::SourceBinding::Global {
                global,
                declaration,
            }) = &source.resolved
        {
            // Pinned resolve-var copies the captured declaration revision and
            // overrides these resolved identity fields. The catalog stays
            // untouched, including any raw :name/:ns metadata in that record.
            let declaration = self.declaration(global, declaration.as_ref(), depth + 1)?;
            let Some(Recipe::Map(entries)) = self.recipes.get(declaration).and_then(Option::as_ref)
            else {
                return Err(SessionError::Host(wasmtime::Error::msg(
                    "Missing resolved declaration graph recipe",
                )));
            };
            let mut entries = entries.clone();
            let op_key = self.keyword("op")?;
            let name_key = self.keyword("name")?;
            let ns_key = self.keyword("ns")?;
            let tag_key = self.keyword("tag")?;
            let tag = entries
                .iter()
                .find(|(key, _)| *key == tag_key)
                .map(|(_, value)| *value);
            let operation = self.keyword("var")?;
            let name = self.symbol(&format!("{}/{}", global.namespace(), global.name()))?;
            let namespace = self.symbol(global.namespace())?;
            entries.retain(|(key, _)| ![op_key, name_key, ns_key].contains(key));
            entries.extend([(op_key, operation), (name_key, name), (ns_key, namespace)]);
            self.charge(0)?;
            let info = self.recipe(Recipe::Map(entries))?;
            field_extend!(self, fields; [
                ("op", operation),
                ("name", name),
                ("ns", namespace),
                // Each resolution makes a fresh outer map, while reusing the
                // captured declaration's nested values. Structural interning
                // would incorrectly make two distinct references identical.
                ("info", info),
            ]);
            // Global AST tags are selected from resolved info, unlike local
            // reference inference. Preserve actual presence, including false.
            if let Some(tag) = tag {
                field_push!(self, fields; ("tag", tag));
            }
            true
        } else {
            false
        };
        if !resolved_var && let Some(tag) = &source.tags.tag {
            field_push!(self, fields; ("tag", self.form(tag, depth + 1)?));
        }
        if let Some(tag) = &source.tags.inferred_return {
            let value = if let Some(tag) = tag {
                self.form(tag, depth + 1)?
            } else {
                self.scalar(Literal::Nil)?
            };
            field_push!(self, fields; ("inferred-ret-tag", value));
        }
        if let Some(callable) = &source.callable {
            field_push!(self, fields; ("suss/source-function", self.callable(callable)?));
            if !matches!(
                source.node.as_deref(),
                Some(hir::SourceNode::WithMeta { .. })
            ) {
                field_push!(self, fields; ("op", self.keyword("fn")?));
                let mut methods = Vec::new();
                // c4295f3 analyzer.cljc2263-2275 analyze-fn-method.
                for method in &callable.methods {
                    let mut parameters = Vec::new();
                    for declaration in &method.declarations {
                        parameters.push(self.local(declaration, depth + 1)?);
                    }
                    let parameters = self.vector(&parameters)?;
                    let body = self.ast(&method.body, depth + 1)?;
                    let form = self.form(&method.form, depth + 1)?;
                    let entry = &method.environment;
                    let env = self.environment(
                        &entry.namespace_snapshot,
                        &entry.scope,
                        &entry.locals,
                        &entry.fields,
                        &entry.function_scopes,
                        entry.context,
                        depth + 1,
                    )?;
                    let op = self.keyword("fn-method")?;
                    let params = self.keyword("params")?;
                    let body_key = self.keyword("body")?;
                    let children = self.vector(&[params, body_key])?;
                    let variadic = self.flag(method.variadic)?;
                    let arity = method
                        .parameters
                        .len()
                        .checked_sub(usize::from(method.variadic))
                        .ok_or_else(|| {
                            SessionError::Host(wasmtime::Error::msg(
                                "Invalid source method parameter list",
                            ))
                        })?;
                    let fixed = self.number(arity)?;
                    let recurs = match method.recurs {
                        Some(value) => self.flag(value)?,
                        None => self.scalar(Literal::Nil)?,
                    };
                    methods.push(field_map!(self; [
                        ("op", op),
                        ("form", form),
                        ("env", env),
                        ("params", parameters),
                        ("body", body),
                        ("children", children),
                        ("variadic?", variadic),
                        ("fixed-arity", fixed),
                        ("recurs", recurs),
                    ])?);
                }
                field_push!(self, fields; ("methods", self.vector(&methods)?));
                let methods = self.keyword("methods")?;
                let children = if let Some(scope) = &callable.name {
                    let name = self.scope(scope, depth + 1)?;
                    field_push!(self, fields; ("name", name));
                    field_push!(self, fields; ("local", name));
                    let local = self.keyword("local")?;
                    self.vector(&[local, methods])?
                } else {
                    field_push!(self, fields; ("name", self.scalar(Literal::Nil)?));
                    self.vector(&[methods])?
                };
                field_push!(self, fields; ("children", children));
            }
        }
        self.map_in_task_slot(slot, fields)
    }
    pub(super) fn lowering(&mut self, hir: &Hir, depth: usize) -> Result<Value> {
        self.task(Task::Lowering(hir.clone()))
    }
    pub(super) fn lowering_record(&mut self, slot: Value, hir: &Hir, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        let (operation, children): (&str, Vec<&Hir>) = match &*hir.kind {
            Expression::Future { body, .. } => ("future", vec![body]),
            Expression::Await { value } => ("await", vec![value]),
            Expression::AsyncTry {
                body,
                handler,
                cleanup,
                ..
            } => (
                "async-try",
                std::iter::once(body.as_ref())
                    .chain(handler.iter().map(|h| h.as_ref()))
                    .chain(cleanup.iter().map(|h| h.as_ref()))
                    .collect(),
            ),
            Expression::Literal(_) => ("literal", vec![]),
            Expression::Local(_) => ("local", vec![]),
            Expression::Global(_) => ("global", vec![]),
            Expression::GlobalCell(_) => ("global-cell", vec![]),
            Expression::GlobalOrFallback { .. } => ("reader-global-fallback", vec![]),
            Expression::Bitwise { arguments, .. }
            | Expression::Comparison { arguments, .. }
            | Expression::Array { arguments, .. }
            | Expression::Nominal { arguments, .. }
            | Expression::Arithmetic { arguments, .. } => {
                ("native-operation", arguments.iter().collect())
            }
            Expression::NilTest(value) => ("nil-test", vec![value]),
            Expression::Throw(value) => ("throw", vec![value]),
            Expression::Assign { value, .. } => ("assign", vec![value]),
            Expression::Definition { initializer, .. } => (
                "definition",
                initializer.iter().map(|value| value.as_ref()).collect(),
            ),
            Expression::LetFn { bindings, body } => (
                "letfn", bindings.iter().map(|binding| &binding.value)
                    .chain(std::iter::once(body.as_ref())).collect(),
            ),
            Expression::Let { bindings, body } => (
                "let",
                bindings
                    .iter()
                    .map(|binding| &binding.value)
                    .chain(std::iter::once(body.as_ref()))
                    .collect(),
            ),
            Expression::Loop { bindings, body, .. } => (
                "loop",
                bindings
                    .iter()
                    .map(|binding| &binding.value)
                    .chain(std::iter::once(body.as_ref()))
                    .collect(),
            ),
            Expression::If {
                condition,
                consequent,
                alternative,
            } => ("if", vec![condition, consequent, alternative]),
            Expression::Do(values) => ("do", values.iter().collect()),
            Expression::Recur { arguments, .. } => ("recur", arguments.iter().collect()),
            Expression::Call { callee, arguments } => (
                "call",
                std::iter::once(callee.as_ref())
                    .chain(arguments.iter())
                    .collect(),
            ),
            Expression::Function { body, .. } => ("function", vec![body]),
            Expression::GeneralFunction { methods, .. } => (
                "function",
                methods.iter().map(|method| method.body.as_ref()).collect(),
            ),
            Expression::AsyncDynamicScope { bindings, body, .. } => (
                "async-dynamic-scope",
                bindings
                    .iter()
                    .map(|(_, value)| value)
                    .chain(std::iter::once(body.as_ref()))
                    .collect(),
            ),
            Expression::DynamicScope { bindings, body, .. } => (
                "dynamic-scope",
                bindings
                    .iter()
                    .map(|(_, value)| value)
                    .chain(std::iter::once(body.as_ref()))
                    .collect(),
            ),
            Expression::Try { regions } => (
                "try",
                regions.iter().map(|region| region.as_ref()).collect(),
            ),
        };
        let operation = self.keyword(operation)?;
        let mut entries = vec![("suss/operation", operation)];
        match &*hir.kind {
            Expression::Literal(value) if !matches!(value, Literal::Undefined) => {
                entries.push(("suss/value", self.scalar(value.clone())?))
            }
            Expression::Local(id) => entries.push(("suss/id", self.number(id.0)?)),
            Expression::Literal(Literal::Undefined) => {
                entries.push(("suss/undefined", self.flag(true)?))
            }
            Expression::Arithmetic { operator, .. } => {
                entries.push(("suss/native-operator", self.text(&format!("{operator:?}"))?))
            }
            Expression::Nominal { operation, .. } => entries.push((
                "suss/native-operator",
                self.text(&format!("{operation:?}"))?,
            )),
            Expression::Array { operation, .. } => entries.push((
                "suss/native-operator",
                self.text(&format!("{operation:?}"))?,
            )),
            Expression::Comparison { operation, .. } => entries.push((
                "suss/native-operator",
                self.text(&format!("{operation:?}"))?,
            )),
            Expression::Bitwise { operation, .. } => entries.push((
                "suss/native-operator",
                self.text(&format!("{operation:?}"))?,
            )),
            Expression::Loop { target, .. } | Expression::Recur { target, .. } => {
                entries.push(("suss/loop-id", self.number(target.0)?))
            }
            _ => {}
        }
        let children = children
            .into_iter()
            .map(|child| self.ast(child, depth + 1))
            .collect::<Result<Vec<_>>>()?;
        entries.push(("suss/children", self.vector(&children)?));
        self.map_in_task_slot(slot, entries)
    }
}
