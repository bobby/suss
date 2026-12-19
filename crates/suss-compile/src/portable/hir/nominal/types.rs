//! Lower source and bootstrap types, records, and reified instances.
use super::*;

impl Analyzer<'_> {
    fn type_declaration(&mut self, form: &Form, name: &Form, declared_fields: usize, record: bool) -> Result<(Hir, Global), Diagnostic> {
        // parse-type preserves prior declaration fields independently of the
        // ordinary def/:declared rule. Capture that revision before def can
        // replace it, selecting only this namespace's actual declaration.
        let previous_type_info = if let Kind::Symbol(name) = &name.kind {
            self.environment.namespace_scope(self.phase).declarations.into_iter()
                .find(|(global, _)| global.name() == name.name)
                .map(|(_, info)| info.clone())
        } else { None };
        // Declare the source identity before method analysis, for self type references.
        let declaration = self.definition(form, &[name.clone()], false)?;
        let Expression::Definition {
            global: class_global,
            ..
        } = &*declaration.kind
        else {
            unreachable!()
        };
        let class_global = class_global.clone();
        // Pinned parse-type (analyzer.cljc3614–3649) publishes constructor
        // source facts before analyzing methods. Do not infer these from the
        // later native descriptor/closure storage.
        // A truthy :declared ordinary def can preserve an older revision.
        // A source type has its own current declaration and must not recover
        // its tag/metadata/origin from that ordinary-def preservation rule.
        let mut type_info = previous_type_info.unwrap_or_else(|| {
            self.environment.definition_info(&class_global)
                .expect("declared source type").clone()
        });
        let previous = reader_metadata_pairs(&type_info.declaration)?;
        let mut metadata = previous.chunks_exact(2).filter(|pair| {
            // parse-type replaces these defaults before applying current
            // metadata; unrelated preserved declaration fields stay intact.
            !matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none()
                && matches!(key.name.as_str(), "tag" | "type" | "num-fields" | "record"))
        }).flat_map(|pair| pair.iter().cloned()).collect::<Vec<_>>();
        for pair in reader_metadata_pairs(name)?.chunks_exact(2) {
            let mut retained = Vec::new();
            for old in metadata.chunks_exact(2) {
                if old[0].kind != pair[0].kind { retained.extend_from_slice(old); }
            }
            retained.extend_from_slice(pair);
            metadata = retained;
        }
        type_info.declaration = name.clone();
        type_info.declaration.metadata = if metadata.is_empty() { vec![] } else {
            vec![Form { kind: Kind::Map(metadata), span: 0..0, metadata: vec![] }]
        };
        type_info.definition_form = form.clone();
        type_info.origin = self.origin.clone();
        type_info.type_fields = Some(declared_fields);
        type_info.type_is_record = record;
        type_info.analysis_completed = true;
        self.environment.record_definition(class_global.clone(), type_info);
        Ok((declaration, class_global))
    }
    /// Pinned analyzer parse-type and compiler :defrecord/:deftype retain the
    /// declared fields separately from physical record storage. Protocol-mask
    /// data stays in the source form; native protocol descriptors implement the
    /// complete method/marker table instead of JavaScript mask properties.
    pub(super) fn source_type_definition(&mut self, form: &Form, args: &[Form], record: bool) -> Result<Hir, Diagnostic> {
        if args.len() != 4 {
            return Err(fail(form.span.clone(), "Intrinsic type declaration requires name, fields, masks and body"));
        }
        let Kind::Vector(declared) = &args[1].kind else {
            return Err(fail(args[1].span.clone(), "Intrinsic type declaration requires a field vector"));
        };
        let mut fields = declared.clone();
        if record {
            for name in ["__meta", "__extmap", "__hash"] {
                fields.push(Form {
                    span: 0..0,
                    kind: Kind::Symbol(suss_reader::Symbol::new(name)),
                    metadata: if name == "__hash" {
                        vec![Form { span: 0..0, metadata: Vec::new(),
                            kind: Kind::Keyword(suss_reader::Keyword::new("mutable")) }]
                    } else { Vec::new() },
                });
            }
        }
        let (schema, mutable) = self.type_schema(&fields)?;
        let (declaration, global) = self.type_declaration(form, &args[0], declared.len(), record)?;
        let printed = class_name(global.namespace(), global.name());
        let descriptor = self.type_descriptor(form, Some(global.name()), printed, schema, mutable);
        let class = self.nominal(form, Nominal::Class, vec![descriptor]);
        let class = self.fresh_binding(form, class);
        let class_value = self.local(form, class.id);
        let mut definition = declaration;
        let Expression::Definition { initializer, .. } = definition.kind_mut() else { unreachable!() };
        *initializer = Some(Box::new(class_value.clone()));

        // The constructor is published before the body executes. Analysis
        // replaces enclosing locals, then restores them even when body analysis
        // fails. Nested intrinsic declarations keep their own field contexts.
        let outer_locals = std::mem::take(&mut self.locals);
        let outer_fields = std::mem::take(&mut self.fields);
        self.type_body_fields.push((global, args[0].clone(), fields, class.id));
        let body = self.form_in(&args[3], crate::portable::AnalysisContext::Statement, false);
        self.type_body_fields.pop();
        self.locals = outer_locals;
        self.fields = outer_fields;
        let body = self.do_hir(form, vec![definition, body?, class_value]);
        Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
            ty: Type::Value, kind: std::sync::Arc::new(Expression::Let { bindings: vec![class], body: Box::new(body) }) })
    }

    pub(super) fn type_definition(&mut self, form: &Form, args: &[Form]) -> Result<Hir, Diagnostic> {
        if args.len() < 2 {
            return Err(fail(
                form.span.clone(),
                "deftype requires a name and field vector",
            ));
        }
        let Kind::Vector(fields) = &args[1].kind else {
            return Err(fail(
                args[1].span.clone(),
                "deftype requires a field vector",
            ));
        };
        let (schema, mutable) = self.type_schema(fields)?;
        let (declaration, class_global) = self.type_declaration(form, &args[0], fields.len(), false)?;
        let Kind::Symbol(symbol) = &args[0].kind else {
            unreachable!()
        };
        let arrow_name = Form {
            span: args[0].span.clone(),
            metadata: Vec::new(),
            kind: Kind::Symbol(suss_reader::Symbol {
                namespace: symbol.namespace.clone(),
                name: format!("->{}", symbol.name),
            }),
        };
        // Own generated constructor references are available during method analysis.
        self.definition(form, &[arrow_name.clone()], false)?;
        let printed = class_name(class_global.namespace(), class_global.name());
        let descriptor = self.type_descriptor(form, Some(&symbol.name), printed, schema, mutable);
        let class = self.nominal(form, Nominal::Class, vec![descriptor]);
        let binding = self.fresh_binding(form, class);
        let class_value = self.local(form, binding.id);
        // Pinned analyzer.cljc parse-type3614–3649 replaces enclosing locals;
        // deftype* methods use namespace globals and their own fields/parameters.
        // extend-type is a runtime expression and keeps its enclosing captures.
        let outer_locals = std::mem::take(&mut self.locals);
        let outer_fields = std::mem::take(&mut self.fields);
        let impls = self.with_default_to_string(&args[2..]);
        let extensions =
            self.protocol_extensions(form, &impls, class_value.clone(), fields, MethodContext::Inline, &args[0]);
        self.locals = outer_locals;
        self.fields = outer_fields;
        let mut effects = extensions?;
        effects.push(class_value);
        let body = self.do_hir(form, effects);
        let initialization = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings: vec![binding],
                body: Box::new(body),
            }),
        };
        let class_binding = self.fresh_binding(form, initialization);
        let class_value = self.local(form, class_binding.id);
        let mut definition = declaration;
        let Expression::Definition {
            initializer: target,
            ..
        } = definition.kind_mut()
        else {
            unreachable!()
        };
        *target = Some(Box::new(class_value.clone()));
        let mut parameters = Vec::new();
        // An old factory still constructs the class it was created for,
        // even after another declaration replaces the global type name.
        let mut arguments = vec![class_value.clone()];
        for field in fields {
            let Kind::Symbol(symbol) = &field.kind else {
                unreachable!()
            };
            let id = BindingId(self.next);
            self.next += 1;
            parameters.push(Parameter {
                id,
                name: symbol.name.clone(),
                metadata: field.metadata.clone(),
                span: field.span.clone(),
            });
            arguments.push(self.local(field, id));
        }
        // Core never calls the generated factories of its own types, so they
        // keep the user construction guard (#279).
        let mut construction = self.nominal(form, Nominal::Construct, arguments);
        if self.privileged {
            construction = self.nominal(form, Nominal::BuiltinConstructGuard, vec![construction]);
        }
        let arrow = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Closure(parameters.len()),
            kind: std::sync::Arc::new(Expression::Function {
                parameters,
                captures: vec![class_binding.id],
                body: Box::new(construction),
                once: None,
            }),
        };
        let arrow = self.nominal_definition(form, &arrow_name, arrow)?;
        let body = self.do_hir(form, vec![definition, arrow, class_value]);
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings: vec![class_binding],
                body: Box::new(body),
            }),
        })
    }
    /// Pinned reify (core.cljc1355–1418) lowers to a per-site anonymous type:
    /// every visible lexical binding and the site's own field-visible names
    /// become instance fields with a trailing meta field, exactly the macro's
    /// `~@locals ~meta-sym` field vector. The class publishes once behind the
    /// exists?/defonce guard; each evaluation constructs a fresh instance from
    /// the current binding values, so one site yields one class identity while
    /// distinct sites yield distinct types.
    pub(super) fn reify_definition(&mut self, form: &Form, args: &[Form]) -> Result<Hir, Diagnostic> {
        // The macro's (keys (:locals &env)) covers every visible local plus the
        // fields of an enclosing type method; locals shadow same-named fields.
        let mut fields: Vec<(String, Hir)> = self
            .fields
            .iter()
            .map(|(name, field)| {
                (name.clone(), field.access.clone())
            })
            .collect::<Vec<_>>();
        fields.sort_by_key(|(_, access)| match &*access.kind {
            Expression::Nominal {
                operation: Nominal::Field(index),
                ..
            } => *index,
            _ => usize::MAX,
        });
        let mut captures: Vec<(String, Hir)> = Vec::new();
        let mut locals: Vec<(String, BindingId)> = self
            .locals
            .iter()
            .map(|(name, binding)| (name.clone(), binding.id))
            .collect();
        locals.sort_by_key(|(_, id)| id.0);
        for (name, id) in locals {
            if fields.iter().any(|(captured, _)| captured == &name) {
                fields.retain(|(captured, _)| captured != &name);
            }
            captures.push((name, self.local(form, id)));
        }
        let mut captured: Vec<(String, Hir)> = fields;
        captured.append(&mut captures);
        // Synthetic names cannot shadow a captured field, or the synthesized
        // meta methods would read their own parameters instead of storage.
        let mut synthetic = |stem: &str| -> String {
            let mut name = stem.to_string();
            while captured.iter().any(|(field, _)| field == &name) {
                name.push('$');
            }
            name
        };
        let meta_name = synthetic("__reify_meta");
        let this_name = synthetic("__reify_this");
        let new_meta_name = synthetic("__reify_new_meta");
        let symbol = |name: &str, namespace: Option<&str>| Form {
            kind: Kind::Symbol(suss_reader::Symbol {
                namespace: namespace.map(str::to_owned),
                name: name.to_owned(),
            }),
            span: form.span.clone(),
            metadata: Vec::new(),
        };
        let list = |items: Vec<Form>| Form {
            kind: Kind::List(items),
            span: form.span.clone(),
            metadata: Vec::new(),
        };
        let vector = |items: Vec<Form>| Form {
            kind: Kind::Vector(items),
            span: form.span.clone(),
            metadata: Vec::new(),
        };
        // Field vector: every captured binding plus the meta field, matching
        // the pinned deftype field declarations for this anonymous site type.
        let mut field_forms: Vec<Form> = captured
            .iter()
            .map(|(name, _)| symbol(name, None))
            .collect();
        field_forms.push(symbol(&meta_name, None));
        let mut schema = Vec::new();
        for field in &field_forms {
            Self::field_mutable(field)?;
            let Kind::Symbol(field_symbol) = &field.kind else {
                unreachable!()
            };
            schema.push(self.literal_form(
                field,
                Literal::String(crate::portable::compiler_names::munge_name(
                    &field_symbol.name.encode_utf16().collect::<Vec<_>>(),
                )),
            ));
        }
        // The macro prepends IWithMeta/IMeta methods before user implementations;
        // -with-meta reconstructs through the receiver's own constructor so the
        // anonymous class identity is preserved, reading this instance's fields.
        let mut reconstruction = vec![
            symbol("new", None),
            list(vec![
                symbol("value-constructor", Some("suss.bootstrap")),
                symbol(&this_name, None),
            ]),
        ];
        for (name, _) in &captured {
            reconstruction.push(symbol(name, None));
        }
        reconstruction.push(symbol(&new_meta_name, None));
        let mut impls = vec![
            symbol("IWithMeta", Some("suss.core")),
            list(vec![
                symbol("-with-meta", None),
                vector(vec![
                    symbol(&this_name, None),
                    symbol(&new_meta_name, None),
                ]),
                list(reconstruction),
            ]),
            symbol("IMeta", Some("suss.core")),
            list(vec![
                symbol("-meta", None),
                vector(vec![symbol(&this_name, None)]),
                symbol(&meta_name, None),
            ]),
        ];
        impls.extend_from_slice(args);
        let impls = self.with_default_to_string(&impls);
        // Analysis identity for this site: the analyzer binding counter at the
        // form plus the current source generation. Both are deterministic for
        // one compilation, and a fresh registration advances the generation so
        // re-analyzing the same source publishes a distinct class.
        let site = self.next;
        let generation = self.environment.source_generation();
        let cell = self
            .environment
            .reify_class_key(self.phase, generation, site);
        let type_declaration = symbol(cell.name(), Some("suss.internal.reify"));
        // Clojure names a reify class after its enclosing scope; Suss uses the
        // namespace and the analysis site.
        let printed = format!(
            "{}$reify__{site}",
            self.environment.current_namespace(self.phase).replace('-', "_")
        );
        let descriptor = self.type_descriptor(form, None, printed, schema, Vec::new());
        let class = self.nominal(form, Nominal::Class, vec![descriptor]);
        let binding = self.fresh_binding(form, class);
        let class_value = self.local(form, binding.id);
        // Pinned deftype* methods replace enclosing locals; captured bindings
        // are fields here, so method bodies must resolve them as field reads.
        let outer_locals = std::mem::take(&mut self.locals);
        let outer_fields = std::mem::take(&mut self.fields);
        let extensions =
            self.protocol_extensions(form, &impls, class_value.clone(), &field_forms, MethodContext::Inline, &type_declaration);
        self.locals = outer_locals;
        self.fields = outer_fields;
        let mut effects = extensions?;
        // Publish once per analysis, then read the cell so every evaluation of
        // this site constructs from the same anonymous class value.
        effects.push(class_value);
        let initialization = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Let {
                bindings: vec![binding],
                body: Box::new(self.do_hir(form, effects)),
            }),
        };
        let publication = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Definition { compiler_root: false, bindable: None, result: None, constant: None,
                global: cell.clone(),
                name_metadata: Vec::new(),
                name_span: form.span.clone(),
                docstring: None,
                initializer: Some(Box::new(initialization)),
                once: true,
                // An internal reify publication cell, not a core definition.
                linked: None,
            }),
        };
        // The macro transfers this form's own reader metadata to the created
        // object, emitting nil when the elided metadata is empty.
        let meta = match crate::portable::hir::quotes::analyzed_metadata_pairs(form)? {
            entries if entries.is_empty() => self.literal_form(form, Literal::Nil),
            entries => self.form(&Form {
                kind: Kind::Map(entries),
                span: form.span.clone(),
                metadata: Vec::new(),
            })?,
        };
        let mut arguments = vec![Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(cell)),
        }];
        for (_, read) in &captured {
            arguments.push(read.clone());
        }
        arguments.push(meta);
        let construction = self.nominal(form, Nominal::Construct, arguments);
        Ok(self.do_hir(form, vec![publication, construction]))
    }
}
