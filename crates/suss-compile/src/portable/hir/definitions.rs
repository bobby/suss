use super::*;

impl Analyzer<'_> {
    pub(super) fn definition(&mut self, form: &Form, args: &[Form], once: bool) -> Result<Hir, Diagnostic> {
        if (once && args.len() != 2) || (!once && !(1..=3).contains(&args.len())) {
            return Err(fail(
                form.span.clone(),
                "Definition requires a name and optional initializer; defonce requires both",
            ));
        }
        let Kind::Symbol(name) = &args[0].kind else {
            return Err(fail(
                args[0].span.clone(),
                "Definition name must be a symbol",
            ));
        };
        let macro_enabled = metadata_flag(&args[0], "macro")?;
        let native_macro = macro_enabled && self.origin.as_ref().is_some_and(|origin| origin.native_owner().is_some());
        if macro_enabled && !native_macro && !self.origin.as_ref().is_some_and(|origin| origin.is_macro_definition()) {
            return Err(fail(
                args[0].span.clone(),
                "Definition const/macro attributes are not implemented yet",
            ));
        }
        let namespace = self.environment.current_namespace(self.phase).to_owned();
        if name
            .namespace
            .as_deref()
            .is_some_and(|ns| ns != namespace && !(namespace == "suss.core" && ns == "cljs.core"))
        {
            return Err(fail(
                args[0].span.clone(),
                "Cannot define a name in another namespace",
            ));
        }
        let global = self
            .environment
            .declare_cell(self.phase, &namespace, &name.name)
            .map_err(|mut error| {
                error.span = args[0].span.clone();
                error
            })?;
        self.environment.check_import_definition(&global).map_err(|mut error| {
            error.span = args[0].span.clone(); error
        })?;
        let constant = metadata_flag(&args[0], "const")?;
        let prior_constant = self.constant_definitions.get(&global)
            .map(|info| metadata_flag(&info.declaration, "const"))
            .transpose()?.unwrap_or(false);
        // Runtime execution of a conditional/nested def is not established by
        // analyzing it. Until that boundary can publish initialized constant
        // values, diagnose it instead of freezing an unexecuted initializer.
        if self.analysis_depth != 1 && (constant || prior_constant) {
            return Err(fail(args[0].span.clone(),
                "Nested definitions involving :const are not implemented yet"));
        }
        let init = if args.len() == 3 {
            if !matches!(args[1].kind, Kind::String(_)) {
                return Err(fail(
                    args[1].span.clone(),
                    "Definition docstring must be a string",
                ));
            }
            Some(&args[2])
        } else {
            args.get(1)
        };
        // Pinned ClojureScript analyzer.cljc2092–2172 (c4295f3) preserves
        // existing declaration data for a truthy :declared def without an
        // initializer. Initializer-bearing defs still publish their new
        // provisional record before analysis. This original implementation
        // retains the existing immutable revision, including source functions.
        let preserve_declaration = init.is_none()
            && self.environment.definition_info(&global).is_some()
            && metadata_flag(&args[0], "declared")?;
        let mut definition = super::super::resolve::DefinitionInfo {
            definition_form: form.clone(),
            analysis_completed: false,
            declaration: args[0].clone(),
            docstring: if args.len() == 3 {
                match &args[1].kind {
                    Kind::String(units) => Some(units.clone()),
                    _ => unreachable!(),
                }
            } else {
                None
            },
            origin: self.origin.clone(),
            initializer_form: init.cloned(),
            initializer: None,
            type_fields: None,
            type_is_record: false,
            once,
            constant: None,
        };
        // A var first defined dynamic (or ^:redef) stays live when redefined.
        let prior_dynamic = self.environment.definition_info(&global)
            .is_some_and(|info| Self::dynamic_metadata(&info.declaration));
        if !preserve_declaration {
            self.environment
                .record_definition(global.clone(), definition.clone());
        }
        if let Some(owner) = self.origin.as_ref().and_then(|origin| origin.native_owner()) {
            self.expander.intern_native_var(owner, &global, &definition.declaration,
                definition.docstring.as_deref())?;
        }
        // Register shipped core's direct link before analyzing the initializer,
        // so a self-recursive core function also calls its own definition.
        let dynamic = Self::dynamic_metadata(&args[0]) || prior_dynamic;
        if dynamic && self.privileged && self.environment.existing_core_link(&global).is_some() {
            // Earlier core references were direct-linked; a dynamic var must be live.
            return Err(fail(args[0].span.clone(), "A dynamic core var cannot be declared before its definition"));
        }
        let linked = self.core_link(&global, dynamic);
        // A top-level `fn` initializer links before its analysis, so the
        // function's own calls of the var are direct too (#360).
        // Shipped core is direct-linked by design, in every build (#360);
        // user code is in AOT builds.
        let link_base = !dynamic
            && if self.privileged {
                self.environment.core_image_links && global.namespace() == "suss.core"
            } else {
                self.environment.direct_linking && global.namespace() != "suss.core"
            };
        let early_link = (link_base && self.locals.is_empty() && init.is_some_and(fn_form))
            .then(|| self.environment.define_direct_link(&global));
        if let Some((_, definition)) = early_link {
            self.fragment_links.insert(definition);
        }
        let outer_once = self.in_once_initializer;
        self.in_once_initializer |= once;
        let depth = self.evaluation_depth;
        let evaluated = self.analysis_contexts.len() == depth + 1;
        if evaluated { self.evaluation_depth += 1; }
        let initializer = init
            .map(|init| {
                self.form_in_named(
                    init,
                    super::super::AnalysisContext::Expression,
                    false,
                    Some(&args[0]),
                )
                .map(Box::new)
            })
            .transpose();
        self.evaluation_depth = depth;
        self.in_once_initializer = outer_once;
        let initializer = initializer?;
        if constant && !initializer.as_deref().is_some_and(|value| match &*value.kind {
            Expression::Literal(_) => true,
            Expression::Global(global) => global.namespace() == "suss.internal.constants",
            _ => false,
        }) {
            return Err(fail(args[0].span.clone(),
                "Only scalar literal :const initializers are implemented yet"));
        }
        let constant_cell = constant.then(|| self.environment.constant_cell(self.phase));
        definition.constant = constant_cell.clone();
        // A nested initializer can declare this same global. Publish the outer
        // declaration and its initializer together when its analysis completes.
        definition.initializer = initializer.as_deref().cloned().map(std::sync::Arc::new);
        definition.analysis_completed = true;
        if let Some(cell) = &constant_cell {
            // Private source typing retains the initializer's original class
            // even after the public var receives a differently typed value.
            let mut revision = definition.clone();
            revision.constant = None;
            self.environment.record_definition(cell.clone(), revision);
        }
        if !preserve_declaration {
            self.environment
                .record_definition(global.clone(), definition);
        }
        if native_macro {
            // A native def with truthy :macro metadata is an ordinary real Var
            // transformer. Its root executes in this same Store; no isolated
            // source catalog entry or unused-parameter proof is manufactured.
            self.environment.record_native_macro_definition(self.phase, &namespace, &name.name,
                self.origin.as_ref().and_then(|origin| origin.native_owner()).expect("native macro origin"));
        }
        // Direct linking (#360): in an AOT build, a user var defined as a
        // function with no captures publishes its closure as a new link, and
        // later calls of the var call that definition, as Clojure's
        // direct-linked calls do. Dynamic and ^:redef vars stay live.
        let capture_free = initializer.as_deref().is_some_and(capture_free_function);
        if early_link.is_some() && !capture_free {
            return Err(fail(form.span.clone(), "A top-level fn initializer captured a local"));
        }
        let initializer = if link_base && capture_free {
            let (slot, definition) = match early_link {
                Some(link) => link,
                None => self.environment.define_direct_link(&global),
            };
            self.fragment_links.insert(definition);
            let link = link_pair(slot, definition);
            initializer.map(|initializer| {
                let value = self.fresh_binding(form, *initializer);
                let publish = self.nominal(form, Nominal::DirectLinkDefine(link), vec![self.local(form, value.id)]);
                let result = self.local(form, value.id);
                let body = self.do_hir(form, vec![publish, result]);
                Box::new(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: vec![],
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Let { bindings: vec![value], body: Box::new(body) }),
                })
            })
        } else {
            self.environment.end_direct_link(&global);
            initializer
        };
        // A plain defonce leaves existing eligibility intact, even on an
        // unbound declaration. A top-level declare behaves like def here.
        // Executed top-level definitions reset eligibility. Nested ordinary
        // defs publish metadata and a root without revoking it. A dynamic
        // declaration also marks its cell when the fragment interns names,
        // even if it occurs in a function that has not run yet.
        let dynamic = metadata_flag(&args[0], "dynamic")?;
        let bindable = if dynamic {
            if !evaluated {
                let enable = self.binding_flag(form, global.clone(), Bitwise::EnableBinding);
                self.dynamic_declarations.insert(global.clone(), enable);
            }
            Some(true)
        } else if !self.privileged && !once && evaluated {
            Some(false)
        } else {
            None
        };
        let native_vars = self.environment.resolve(self.phase, &suss_reader::Symbol::namespaced("suss.core", "make-binding-var"), form.span.clone())
            .ok().and_then(|binding| self.environment.existing_core_link(binding.global())).is_some();
        let result = if !self.privileged && native_vars {
            Some(Box::new(self.binding_var(form, &global, true)?))
        } else { None };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Definition {
                compiler_root: false, bindable,
                result,
                constant: constant_cell,
                global,
                name_metadata: args[0].metadata.clone(),
                name_span: args[0].span.clone(),
                docstring: if args.len() == 3 {
                    match &args[1].kind {
                        Kind::String(units) => Some(units.clone()),
                        _ => unreachable!(),
                    }
                } else {
                    None
                },
                initializer,
                once,
                linked,
            }),
        })
    }
}
