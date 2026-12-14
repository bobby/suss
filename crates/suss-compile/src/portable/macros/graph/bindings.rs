use super::*;

impl<'a, 'store> AnalysisGraph<'a, 'store> {
    pub(super) fn local(&mut self, binding: &LocalBinding, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        // Same declaration can have distinct receiver/argument roles or lowered
        // IDs. Keep that adaptation in the key; retain the identity owner.
        let role = match &binding.source_role {
            SourceRole::Plain => "plain".into(),
            SourceRole::FunctionName { variadic, methods } => format!(
                "function:{variadic}:{}",
                methods
                    .as_ref()
                    .map_or(0, |methods| Arc::as_ptr(methods) as usize)
            ),
            SourceRole::PrivateCatch { .. } => "private-catch".into(),
            SourceRole::CatchBinding { .. } => "catch-alias".into(),
            SourceRole::MethodArgument { index, rest } => format!("method-arg:{index}:{rest}"),
            SourceRole::MethodThis { .. } => "method-this".into(),
        };
        // Recursive declarations have a genuine predeclaration snapshot and
        // a later initializer snapshot with the same lexical identity.
        let role = if binding.kind == hir::LocalKind::LetFn {
            format!("{role}:init:{}", binding.initializer.as_ref().map_or(0, |value| Arc::as_ptr(value) as usize))
        } else { role };
        let key = (Arc::as_ptr(&binding.identity) as usize, binding.id.0, role);
        self.charge(key.2.len().saturating_add(1))?;
        if let Some((_, value)) = self.locals.get(&key) {
            return Ok(value.clone());
        }
        let value = self.task(Task::Local(binding.clone()))?;
        self.locals.insert(key, (binding.clone(), value));
        Ok(value)
    }
    pub(super) fn local_record(&mut self, slot: Value, binding: &LocalBinding, depth: usize) -> Result<Value> {
        let name = self.form(&binding.declaration, depth + 1)?;
        let kind = self.keyword(match binding.source_kind() {
            hir::LocalKind::Let => "let",
            hir::LocalKind::LetFn => "letfn",
            hir::LocalKind::Loop => "loop",
            hir::LocalKind::Argument { .. } => "arg",
            hir::LocalKind::FunctionName => "fn",
            hir::LocalKind::Catch => "catch",
        })?;
        let id = self.number(binding.id.0)?;
        let mut entries = field_entries!(self; [
            ("name", name.clone()),
            ("form", name),
            ("local", kind),
            ("suss/id", id),
        ]);
        if let Some(tag) = hir::local_tag(binding)
            .map_err(|error| SessionError::Host(wasmtime::Error::msg(error.message)))?
        {
            field_push!(self, entries; ("tag", self.form(&tag, depth + 1)?));
        } else if binding.initializer.is_some()
            || matches!(binding.source_kind(), hir::LocalKind::Argument { .. })
        {
            field_push!(self, entries; ("tag", self.scalar(Literal::Nil)?));
        }
        if !matches!(binding.source_role, SourceRole::PrivateCatch { .. }) {
            field_push!(self, entries; ("op", self.keyword("binding")?));
            field_push!(self, entries; ("binding-form?", self.flag(true)?));
        }
        let position = binding
            .origin
            .as_ref()
            .map(|origin| symbol_position(self.session, origin, &binding.declaration))
            .transpose()?
            .flatten();
        if let Some(position) = position {
            field_push!(self, entries; ("line", self.number(position.line)?));
            field_push!(self, entries; ("column", self.number(position.column)?));
        }
        if let hir::LocalKind::Argument { index, rest } = binding.source_kind() {
            field_push!(self, entries; ("arg-id", self.number(index)?));
            field_push!(self, entries; ("suss/rest-parameter", self.flag(rest)?));
        }
        if let SourceRole::FunctionName { variadic, methods } = &binding.source_role {
            field_push!(self, entries; ("suss/variadic", self.flag(*variadic)?));
            if let Some(methods) = methods {
                field_push!(self, entries; ("fn-var", self.flag(true)?));
                field_push!(self, entries; ("variadic?", self.flag(*variadic)?));
                field_push!(self, entries; ("max-fixed-arity", self.number(methods.max_fixed_arity())?));
                let mut parameters = Vec::new();
                for method in &methods.methods {
                    let bindings = method
                        .parameters
                        .iter()
                        .map(|parameter| self.local(parameter, depth + 1))
                        .collect::<Result<Vec<_>>>()?;
                    parameters.push(self.vector(&bindings)?);
                }
                field_push!(self, entries; ("method-params", self.recipe(Recipe::List(parameters))?));
            }
        }
        if let Some(initializer) = &binding.initializer {
            field_push!(self, entries; ("init", self.ast(initializer, depth + 1)?));
            let init_key = "init";
            let init = self.keyword(init_key)?;
            field_push!(self, entries; ("children", self.vector(&[init])?));
        }
        if let Some(shadow) = &binding.shadow {
            field_push!(self, entries; ("shadow", self.local(shadow, depth + 1)?));
        } else if let Some(field) = &binding.shadow_field {
            field_push!(self, entries; ("shadow", self.field(field, depth + 1)?));
        }
        if matches!(binding.source_kind(), hir::LocalKind::Argument { .. }) {
            let shadow = if let Some((_, shadow)) = entries.iter().find(|(key, _)| *key == "shadow")
            {
                *shadow
            } else {
                let nil = self.scalar(Literal::Nil)?;
                field_push!(self, entries; ("shadow", nil));
                nil
            };
            let mut env = field_entries!(self; [("context", self.context(binding.declaration_context)?)]);
            for key in ["line", "column"] {
                if let Some((_, value)) = entries.iter().find(|(name, _)| *name == key) {
                    field_push!(self, env; (key, *value));
                }
            }
            let shadow_key = "shadow";
            let info = field_map!(self; [("name", entries[0].1), (shadow_key, shadow)])?;
            field_push!(self, entries; ("env", self.map(env)?));
            field_push!(self, entries; ("info", info));
        }
        if let SourceRole::MethodThis {
            type_declaration,
            namespace,
            protocol_receiver,
            argument,
            access,
            ..
        } = &binding.source_role
        {
            field_push!(self, entries; ("suss/type-declaration",
                self.form(type_declaration, depth + 1)?,
            ));
            field_push!(self, entries; ("suss/declaration-namespace", self.symbol(namespace)?));
            field_push!(self, entries; ("suss/protocol-receiver", self.flag(*protocol_receiver)?));
            field_push!(self, entries; ("suss/receiver-access", self.lowering(access, depth + 1)?));
            if let Some(argument) = argument {
                field_push!(self, entries; ("shadow", self.local(argument, depth + 1)?));
            }
        }
        if let SourceRole::CatchBinding { hidden, access } = &binding.source_role {
            field_push!(self, entries; ("suss/private-payload", self.local(hidden, depth + 1)?));
            field_push!(self, entries; ("suss/payload-access", self.lowering(access, depth + 1)?));
        }
        let context = self.context(binding.declaration_context)?;
        field_push!(self, entries; ("suss/declaration-context", context));
        self.map_in_task_slot(slot, entries)
    }
    pub(super) fn field(&mut self, field: &FieldBinding, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        let key = Arc::as_ptr(&field.identity) as usize;
        self.charge(1)?;
        if let Some((_, value)) = self.fields.get(&key) {
            return Ok(value.clone());
        }
        let value = self.task(Task::Field(field.clone()))?;
        self.fields.insert(key, (field.clone(), value));
        Ok(value)
    }
    pub(super) fn field_record(&mut self, slot: Value, field: &FieldBinding, depth: usize) -> Result<Value> {
        let name = self.form(&field.declaration, depth + 1)?;
        let kind = self.keyword("field")?;
        let is_field = self.flag(true)?;
        let index = self.number(field.index)?;
        let access = self.lowering(&field.access, depth + 1)?;
        let mut entries = field_entries!(self; [
            ("name", name),
            ("local", kind),
            ("field", is_field),
            ("suss/index", index),
            ("suss/access", access),
        ]);
        // Pinned parse-type retains raw nullable flags, independently of the
        // lowered mutability boolean. Unique source fields have no shadow;
        // duplicate declarations are rejected by the compiler before this path.
        let metadata =
            crate::portable_macro_data::normalized_reader_metadata(self.session, &field.declaration)?;
        // c4295f3 analyzer.cljc3619-3628 parse-type: literal keys;
        // metadata-derived values still use the original reader Form route.
        for key in ["mutable", "unsynchronized-mutable", "volatile-mutable", "tag"] {
            let value = metadata.chunks_exact(2).find_map(|pair| {
                matches!(&pair[0].kind, Kind::Keyword(k) if k.namespace.is_none() && k.name == key)
                    .then_some(&pair[1])
            });
            let value = if let Some(value) = value {
                self.form(value, depth + 1)?
            } else {
                self.scalar(Literal::Nil)?
            };
            field_push!(self, entries; (key, value));
        }
        field_push!(self, entries; ("shadow", self.scalar(Literal::Nil)?));
        let position = field
            .origin
            .as_ref()
            .map(|origin| symbol_position(self.session, origin, &field.declaration))
            .transpose()?
            .flatten();
        if let Some(position) = position {
            field_push!(self, entries; ("line", self.number(position.line)?));
            field_push!(self, entries; ("column", self.number(position.column)?));
        }
        self.map_in_task_slot(slot, entries)
    }
    pub(super) fn scope(&mut self, scope: &Arc<FunctionScope>, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        let key = Arc::as_ptr(scope) as usize;
        self.charge(1)?;
        if let Some((_, value)) = self.scopes.get(&key) {
            return Ok(value.clone());
        }
        let value = self.task(Task::Scope(scope.clone()))?;
        self.scopes.insert(key, (scope.clone(), value));
        Ok(value)
    }
    pub(super) fn scope_record(
        &mut self,
        slot: Value,
        scope: &Arc<FunctionScope>,
        depth: usize,
    ) -> Result<Value> {
        let name = self.form(&scope.declaration, depth + 1)?;
        let kind = self.keyword("fn")?;
        let parents = scope
            .parents
            .iter()
            .map(|scope| self.scope(scope, depth + 1))
            .collect::<Result<Vec<_>>>()?;
        let parents = self.vector(&parents)?;
        let env = self.environment(
            &scope.namespace_snapshot,
            &scope.scope,
            &scope.locals,
            &scope.fields,
            &scope.parents,
            scope.declaration_context,
            depth + 1,
        )?;
        let explicit = self.flag(scope.self_binding.is_some())?;
        let phase = self.keyword(match scope.phase {
            portable::resolve::Phase::Runtime => "runtime",
            portable::resolve::Phase::Macro => "macro",
        })?;
        // c4295f3 analyzer.cljc2285-2297 fn-name-var.
        let mut info = field_entries!(self; [
            ("fn-self-name", self.flag(true)?),
            ("ns", self.symbol(&scope.namespace)?),
            ("fn-scope", parents),
            ("suss/explicit-self", explicit),
            ("suss/function-form",
                self.form(&scope.function_form, depth + 1)?,
            ),
            ("suss/phase", phase),
        ]);
        if let Some(shadow) = &scope.shadow {
            field_push!(self, info; ("shadow", self.local(shadow, depth + 1)?));
        } else if let Some(shadow) = &scope.shadow_field {
            field_push!(self, info; ("shadow", self.field(shadow, depth + 1)?));
        } else {
            field_push!(self, info; ("shadow", self.scalar(Literal::Nil)?));
        }
        let info = self.map(info)?;
        let mut entries = field_entries!(self; [
            ("op", self.keyword("binding")?),
            ("form", name),
            ("name", name),
            ("local", kind),
            ("env", env),
            ("info", info),
        ]);
        let metadata =
            crate::portable_macro_data::normalized_reader_metadata(self.session, &scope.declaration)?;
        if let Some(tag) = metadata.chunks_exact(2).find_map(|pair| {
            matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "tag")
                .then_some(&pair[1])
        }).filter(|tag| !matches!(tag.kind, Kind::Nil)) {
            field_push!(self, entries; ("ret-tag", self.form(tag, depth + 1)?));
        }
        self.map_in_task_slot(slot, entries)
    }
}
