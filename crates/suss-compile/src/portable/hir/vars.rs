//! Stable native Vars whose compiled getters read the original live cell.
use super::*;
use suss_reader::Symbol;

impl Analyzer<'_> {
    pub(super) fn native_constant(
        &mut self,
        form: &Form,
        owner: u64,
        index: u64,
    ) -> Result<Hir, Diagnostic> {
        if self
            .origin
            .as_ref()
            .and_then(|origin| origin.native_owner())
            != Some(owner)
        {
            return Err(fail(
                form.span.clone(),
                "Native constant belongs to another compilation owner",
            ));
        }
        let direct = self.origin.as_ref().is_some_and(|origin| origin.native_direct_constants())
            && self.native_function_pools.len()==1;
        let cell = if direct { self.environment.native_value(self.phase,owner,index) } else {
            let pool=*self.native_function_pools.last().ok_or_else(|| fail(form.span.clone(),"Missing native function constant pool"))?;
            let site=self.environment.native_function_site(self.phase,owner,index,pool);
            let initializer=self.environment.native_function_initializer(&site);
            let callee=Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Global(initializer)) };
            self.native_pool_initializers.last_mut().unwrap().entry(site.clone()).or_insert_with(|| Hir {
                source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Call {callee: Box::new(callee), arguments: vec![]}) });
            site
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: vec![],
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(cell)),
        })
    }

    pub(super) fn initialize_native_pool(value: Hir, initializers: BTreeMap<Global,Hir>) -> Hir {
        if initializers.is_empty() { return value; }
        let mut items=initializers.into_values().collect::<Vec<_>>();
        Hir { source: value.source.clone(), span: value.span.clone(), metadata: value.metadata.clone(), ty: value.ty,
            kind: std::sync::Arc::new(Expression::Do({items.push(value);items})) }
    }

    pub(super) fn core_helper_call(
        &mut self,
        form: &Form,
        name: &str,
        arguments: Vec<Hir>,
    ) -> Result<Hir, Diagnostic> {
        let binding = self.environment.resolve(
            self.phase,
            &Symbol::namespaced("suss.core", name),
            form.span.clone(),
        )?;
        let global = self
            .environment
            .existing_core_link(binding.global())
            .ok_or_else(|| fail(form.span.clone(), "Operation requires shipped core"))?;
        let callee = Hir {
            source: None,
            span: form.span.clone(),
            metadata: vec![],
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(global)),
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: vec![],
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call {
                callee: Box::new(callee),
                arguments,
            }),
        })
    }

    fn quote_var_metadata(&mut self, metadata: &Form) -> Result<Hir, Diagnostic> {
        // This materializes compiler-owned data, never a user expression.
        // Use original core constructors/functions, without folding a user's
        // :const replacement of Keyword, PersistentVector or another core name.
        let privileged = std::mem::replace(&mut self.privileged, true);
        let constants = std::mem::take(&mut self.constant_definitions);
        let result = self.quote_data(metadata, 0);
        self.constant_definitions = constants;
        self.privileged = privileged;
        result
    }

    fn evaluate_var_metadata(&mut self, form: &Form) -> Result<Hir, Diagnostic> {
        self.expander.charge_expansion_work(1, form.span.clone())?;
        stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
            let items = match &form.kind {
                Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => items,
                Kind::Keyword(_) | Kind::Tagged { .. } => return self.quote_var_metadata(form),
                Kind::List(items) if items.is_empty() => return self.quote_var_metadata(form),
                Kind::List(items) if items.len() == 2 && matches!(&items[0].kind,
                    Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == "quote") =>
                    return self.quote_var_metadata(&items[1]),
                _ => return self.form(form),
            };
            // Evaluate expressions against the user's current bindings. Only
            // the compiler's literal containers use its original core roots.
            let values = items.iter().map(|item| self.evaluate_var_metadata(item))
                .collect::<Result<Vec<_>, _>>()?;
            let privileged = std::mem::replace(&mut self.privileged, true);
            let constants = std::mem::take(&mut self.constant_definitions);
            let result = match &form.kind {
                Kind::Vector(_) => self.vector_values(form, values),
                Kind::Map(_) => self.map_values(form, items, values),
                Kind::Set(_) => self.set_values(form, values),
                _ => unreachable!(),
            };
            self.constant_definitions = constants;
            self.privileged = privileged;
            result
        })
    }

    pub(super) fn has_native_vars(&self, form: &Form) -> bool {
        self.environment
            .resolve(self.phase, &Symbol::namespaced("suss.core", "make-binding-var"), form.span.clone())
            .ok()
            .and_then(|binding| self.environment.existing_core_link(binding.global()))
            .is_some()
    }

    pub(super) fn binding_var(
        &mut self,
        form: &Form,
        target: &Global,
        update: bool,
    ) -> Result<Hir, Diagnostic> {
        self.expander.charge_expansion_work(
            (target.namespace().len() + target.name().len()) as u64 + 1,
            form.span.clone(),
        )?;
        self.environment.check_wit_binding(target, form.span.clone())?;
        let cell = self.environment.var_cell(target)?;
        let node = |kind| Hir {
            source: None,
            span: form.span.clone(),
            metadata: vec![],
            ty: Type::Value,
            kind: std::sync::Arc::new(kind),
        };
        // Capture the actual cell, bypassing const substitution/direct links.
        // The runtime shares one getter body across all Vars, so AOT code stays bounded
        // per definition while dynamic bindings and root replacement stay live.
        let target_cell = node(Expression::GlobalCell(target.clone()));
        let getter = self.nominal(form, Nominal::BindingGetter, vec![target_cell]);
        let namespace = self.literal_form(
            form,
            Literal::String(target.namespace().encode_utf16().collect()),
        );
        let name = self.literal_form(
            form,
            Literal::String(target.name().encode_utf16().collect()),
        );
        let info = self.environment.definition_info(target).cloned();
        let mut pairs = info
            .as_ref()
            .map(|info| reader_metadata_pairs(&info.declaration))
            .transpose()?
            .unwrap_or_default();
        if let Some(doc) = info.as_ref().and_then(|info| info.docstring.as_ref()) {
            set_docstring(&mut pairs, doc.clone(), &form.span);
        }
        // Literal keys retain their identity while the metadata values run.
        // Avoid two extra core calls per ordinary definition when :macro is
        // provably absent; dynamic keys still use the original lookup path.
        let macro_absent = pairs.iter().step_by(2).all(|key| matches!(
            &key.kind, Kind::Keyword(key) if key.namespace.is_some() || key.name != "macro"
        ));
        let metadata_form = Form {
            span: form.span.clone(), metadata: vec![], kind: Kind::Map(pairs),
        };
        let metadata = if update {
            self.evaluate_var_metadata(&metadata_form)?
        } else { self.quote_var_metadata(&metadata_form)? };
        // Metadata construction can contain its own HIR bindings. Evaluate it
        // once and refer to the local in both the initial and update paths;
        // cloning executable HIR would duplicate binding identities/effects.
        let metadata = self.fresh_binding(form, metadata);
        let metadata_value = self.local(form, metadata.id);
        // A defonce can skip its entire initializer. Intern each nested
        // def's Var before the guard, but leave root and metadata effects
        // on the executed path. A skipped declaration then reads Unbound.
        let intern = update && self.in_once_initializer;
        let initial_metadata = if intern {
            self.literal_form(form, Literal::Nil)
        } else {
            metadata_value.clone()
        };
        let construction = self.core_helper_call(
            form,
            "make-binding-var",
            vec![getter, namespace, name, initial_metadata],
        )?;
        // Read-only requests (including a lexical binding) only need to
        // build the immutable metadata when first interning the Var.
        let mut metadata_bindings = vec![metadata];
        let construction = if update {
            construction
        } else {
            node(Expression::Let {
                bindings: std::mem::take(&mut metadata_bindings),
                body: Box::new(construction),
            })
        };
        let initialize = node(Expression::Definition {
            compiler_root: false, bindable: None,
            result: None,
            constant: None,
            global: cell.clone(),
            name_metadata: vec![],
            name_span: form.span.clone(),
            docstring: None,
            initializer: Some(Box::new(construction)),
            once: true,
            linked: None,
        });
        let read = node(Expression::Global(cell.clone()));
        let result = if update {
            // The canonical Var object stays stable while its getter observes
            // live root writes. Normalize and publish through that same object
            // without repeating the hidden-cell lookup after a helper call.
            let variable = self.fresh_binding(form, read);
            let read = self.local(form, variable.id);
            // Finish all user expressions and metadata normalization before
            // the one classified publication write. A source declaration's
            // final write is distinct from effects in its metadata expressions.
            let normalized = self.core_helper_call(form, "binding-var-metadata", vec![read.clone(), metadata_value.clone()])?;
            let normalized = self.fresh_binding(form, normalized);
            let normalized_value = self.local(form, normalized.id);
            let (macro_flag, arguments) = if macro_absent {
                (Some(false), vec![read, normalized_value])
            } else {
                let key = Form { span: form.span.clone(), metadata: vec![], kind: Kind::Keyword(suss_reader::Keyword::new("macro")) };
                let key = self.quote_var_metadata(&key)?;
                let macro_value = self.core_helper_call(form, "get", vec![metadata_value, key])?;
                let flag = self.core_helper_call(form, "boolean", vec![macro_value])?;
                (None, vec![read, normalized_value, flag])
            };
            let body = self.nominal(form, Nominal::VarMetadataDefine { staged: false, macro_flag }, arguments);
            node(Expression::Let { bindings: vec![variable, normalized], body: Box::new(body) })
        } else {
            read
        };
        let body = if intern {
            self.fragment_initializers.entry(cell).or_insert(initialize);
            result
        } else {
            self.do_hir(form, vec![initialize, result])
        };
        if !update { return Ok(body); }
        Ok(node(Expression::Let {
            bindings: metadata_bindings,
            body: Box::new(body),
        }))
    }
    /// Direct source loading constructs generic Vars, not canonical native
    /// root owners. Its own metadata remains authoritative. Entering the core
    /// namespace must not grant access to a compiler-owned getter's flag.
    pub(super) fn ordinary_var_macro_adapter(
        &mut self, form: &Form, operation: Nominal, mut operands: Vec<Hir>,
    ) -> Hir {
        let node = |kind, ty| Hir {
            source: None, span: form.span.clone(), metadata: form.metadata.clone(),
            ty, kind: std::sync::Arc::new(kind),
        };
        if operation == Nominal::BindingGetterMacro {
            // Evaluate the getter expression once before consulting the
            // generic Var's metadata; no native cell is read.
            operands.push(self.literal_form(form, Literal::Bool(true)));
            return node(Expression::Do(operands), Type::Bool);
        }
        debug_assert_eq!(operation, Nominal::BindingGetterMacroSet);
        // Match the private adapter's operand order and getter result without
        // writing a native flag. Even source named suss.core has no authority.
        let getter = self.fresh_binding(form, operands.remove(0));
        let mut result = self.local(form, getter.id);
        result.ty = getter.value.ty;
        let ty = result.ty;
        operands.push(result);
        let body = node(Expression::Do(operands), ty);
        node(Expression::Let { bindings: vec![getter], body: Box::new(body) }, ty)
    }

}
/// A definition's docstring replaces the `:doc` of its metadata.
pub(in crate::portable) fn set_docstring(pairs: &mut Vec<Form>, doc: Vec<u16>, span: &std::ops::Range<usize>) {
    if let Some(index) = pairs.iter().step_by(2).position(|key| matches!(&key.kind,
        Kind::Keyword(key) if key.namespace.is_none() && key.name == "doc")) { pairs.drain(index * 2..index * 2 + 2); }
    for kind in [Kind::Keyword(suss_reader::Keyword::new("doc")), Kind::String(doc)] {
        pairs.push(Form { span: span.clone(), metadata: vec![], kind });
    }
}
