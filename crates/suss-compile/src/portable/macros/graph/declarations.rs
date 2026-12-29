use super::*;

impl<'a, 'store> AnalysisGraph<'a, 'store> {
    // Copyright (c) Rich Hickey. All rights reserved.
    // The use and distribution terms for this software are covered by the
    // Eclipse Public License 1.0 (http://opensource.org/licenses/eclipse-1.0.php)
    // which can be found in the file epl-v10.html at the root of this distribution.
    // By using this software in any fashion, you are agreeing to be bound by
    // the terms of this license. You must not remove this notice.
    // SPDX-License-Identifier: EPL-1.0
    // Declaration field policy adapts cljs/analyzer.cljc parse :def (2022–2199)
    // and source-info (745–756), pinned c4295f303100bbf5afac449242d30bca1126f1a1.
    // Source SHA-256: 297802c627474434f1ef868e31f5f9913c290a4e80c509a40c704dced95bbf47.
    // Native graph recipes, immutable record identities and provenance checks
    // are original; no JVM AST or runtime namespace object is fabricated.
    pub(super) fn declaration(
        &mut self,
        global: &portable::resolve::Global,
        info: Option<&Arc<portable::resolve::DefinitionInfo>>,
        depth: usize,
    ) -> Result<Value> {
        Self::depth(depth)?;
        // Own each revision so addresses cannot be recycled within this graph.
        // Global identity also distinguishes plain catalog entries without facts.
        let key = (
            global.clone(),
            info.map_or(0, |info| Arc::as_ptr(info) as usize),
        );
        self.charge(global.namespace().len().saturating_add(global.name().len()).saturating_add(1))?;
        if let Some((_, value)) = self.declarations.get(&key) {
            return Ok(*value);
        }
        let tracing = std::env::var_os("SUSS_METADATA_FUEL_TRACE").is_some();
        let trace = |session: &SessionHost<'_>, stage: &str| -> Result<()> {
            if tracing {
                eprintln!("metadata-declaration {}/{} {stage}: {}", global.namespace(), global.name(), session.operation_fuel_remaining()?);
            }
            Ok(())
        };
        trace(self.session, "start")?;
        let name = self.symbol(&format!("{}/{}", global.namespace(), global.name()))?;
        let mut fields = vec![("name", name)];
        if let Some(info) = info {
            // Preserve the transport guard before requesting reader enrichment.
            // An oversized metadata value must not reach source snapshots or
            // guest construction merely because only selected fields are read.
            validate_form_data(&info.definition_form, &mut |units| {
                self.session.charge_host_work(units)
            })?;
            validate_form_data(&info.declaration, &mut |units| {
                self.session.charge_host_work(units)
            })?;
            trace(self.session, "guarded")?;
            let mut declaration = if let Some(origin) = &info.origin {
                origin
                    .macro_form_data_metered(&info.declaration, &mut |units| {
                        charge_origin_work(self.session, info.declaration.span.clone(), units)
                    })
                    .map_err(SessionError::Compile)?
            } else {
                self.clone_form(&info.declaration)?
            };
            trace(self.session, "declaration-origin")?;
            // declare adds semantic metadata to an original source symbol. Only
            // recover positions through the verified original declaration form,
            // never by trusting a generated symbol's reused byte span alone.
            if let (Some(origin), Kind::List(items)) = (&info.origin, &info.definition_form.kind) {
                if items.first().is_some_and(|head| {
                    matches!(&head.kind, Kind::Symbol(symbol)
                    if symbol.namespace.is_none() && symbol.name == "declare")
                }) {
                    if let Some(original) = items[1..].iter().find(|name| {
                        name.kind == info.declaration.kind && name.span == info.declaration.span
                    }) {
                        let mut original = origin
                            .macro_form_data_metered(original, &mut |units| {
                                charge_origin_work(self.session, original.span.clone(), units)
                            })
                            .map_err(SessionError::Compile)?;
                        declaration.metadata = std::mem::take(&mut original.metadata);
                        for metadata in &info.declaration.metadata {
                            declaration.metadata.push(self.clone_form(metadata)?);
                        }
                    }
                }
            }
            let metadata =
                crate::portable_macro_data::normalized_reader_metadata(self.session, &declaration)?;
            let property = |name: &str| {
                metadata.chunks_exact(2).find_map(|pair| {
                    matches!(&pair[0].kind, Kind::Keyword(key)
                    if key.namespace.is_none() && key.name == name)
                    .then_some(&pair[1])
                })
            };
            let truthy = |form: &Form| !matches!(form.kind, Kind::Nil | Kind::Bool(false));
            if let Some(count) = info.type_fields {
                fields.extend([
                    ("type", self.flag(true)?),
                    ("num-fields", self.number(count)?),
                    ("record", self.flag(info.type_is_record)?),
                ]);
            }
            // Namespace declaration records do not have the :ns field of a
            // resolved var AST. Preserve observed raw metadata in either stage.
            for field in [
                "name",
                "ns",
                "private",
                "dynamic",
                "doc",
                "declared",
                "tag",
                "ret-tag",
                "fn-var",
                "variadic?",
                "max-fixed-arity",
                "method-params",
                "arglists",
                "arglists-meta",
                "export",
                "type",
                "num-fields",
                "record",
            ] {
                if let Some(value) = property(field) {
                    fields.retain(|(name, _)| *name != field);
                    fields.push((field, self.form(value, depth + 1)?));
                }
            }
            let provisional = !info.analysis_completed
                || (info.initializer_form.is_some() && property("declared").is_some_and(truthy));
            if !provisional {
                let mut meta = Form {
                    span: 0..0,
                    metadata: vec![],
                    kind: Kind::Map(metadata.chunks_exact(2).filter(|pair| !matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "test")).flat_map(|pair| pair.iter().cloned()).collect()),
                };
                if global.namespace() == "suss.core" {
                    let Kind::Map(items) = &mut meta.kind else {
                        unreachable!()
                    };
                    let mut pairs = items.chunks_exact(2)
                        .filter(|pair| !matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "file"))
                        .flat_map(|pair| pair.iter().cloned()).collect::<Vec<_>>();
                    pairs.extend([
                        Form {
                            span: 0..0,
                            metadata: vec![],
                            kind: Kind::Keyword(suss_reader::Keyword::new("file")),
                        },
                        Form {
                            span: 0..0,
                            metadata: vec![],
                            kind: Kind::String("cljs/core.cljs".encode_utf16().collect()),
                        },
                    ]);
                    *items = pairs;
                }
                fields.push(("meta", self.form(&meta, depth + 1)?));
            } else if let Some(value) = property("meta") {
                fields.push(("meta", self.form(value, depth + 1)?));
            }
            trace(self.session, "metadata")?;
            if let Some(origin) = &info.origin {
                let (span, metadata) = origin
                    .macro_form_root_metadata_metered(&info.definition_form, &mut |units| {
                        charge_origin_work(self.session, info.definition_form.span.clone(), units)
                    })
                    .map_err(SessionError::Compile)?;
                // Normalization reads metadata only. This local carrier is not
                // quoted or exposed as a replacement definition form.
                let definition = Form { span, metadata, kind: Kind::Nil };
                let position =
                    crate::portable_macro_data::normalized_reader_metadata(self.session, &definition)?;
                for field in ["line", "column", "file"] {
                    if let Some(value) = position.chunks_exact(2).find_map(|pair| {
                        matches!(&pair[0].kind, Kind::Keyword(key)
                            if key.namespace.is_none() && key.name == field)
                        .then_some(&pair[1])
                    }) {
                        fields.push((field, self.form(value, depth + 1)?));
                    }
                }
            }
            trace(self.session, "definition-origin")?;
            if global.namespace() == "suss.core" {
                fields.retain(|(name, _)| *name != "file");
                fields.push((
                    "file",
                    self.scalar(Literal::String("cljs/core.cljs".encode_utf16().collect()))?,
                ));
            }
            let source = info
                .initializer
                .as_ref()
                .and_then(|init| init.source.as_ref());
            let callable = source.and_then(|source| source.callable.as_ref());
            // parse-def chooses a callable return independently of dynamic
            // var-reference inference. False hints fall through just like nil.
            let completed_tag = if info.type_fields.is_some() {
                hir::declaration_tag(info).map_err(SessionError::Compile)?
            } else if provisional {
                None
            } else if callable.is_some() {
                property("tag")
                    .filter(|tag| truthy(tag))
                    .cloned()
                    .or_else(|| {
                        source
                            .and_then(|source| source.tags.inferred_return.as_ref())
                            .and_then(|tag| tag.clone())
                    })
            } else if property("tag").is_some_and(|tag| matches!(tag.kind, Kind::Bool(false))) {
                if property("dynamic").is_some_and(truthy) {
                    Some(Form {
                        span: 0..0,
                        metadata: vec![],
                        kind: Kind::Symbol(suss_reader::Symbol::new("any")),
                    })
                } else {
                    source.and_then(|source| source.tags.inferred.clone())
                }
            } else {
                hir::declaration_tag(info)
                    .map_err(|error| SessionError::Host(wasmtime::Error::msg(error.message)))?
            };
            if self.sources {
                let (definition, initializer_recipe) = self.definition_with_initializer(
                    &info.definition_form, info.initializer_form.as_ref(), depth + 1,
                )?;
                if tracing && info.initializer_form.is_some() {
                    eprintln!("metadata-initializer {}/{} reused={}", global.namespace(), global.name(), initializer_recipe.is_some());
                }
                fields.push(("suss/definition-form", definition));
                fields.push(("suss/declaration", self.form(&info.declaration, depth + 1)?));
                if let Some(form) = &info.initializer_form {
                    let value = match initializer_recipe {
                        Some(value) => value,
                        None => self.form(form, depth + 1)?,
                    };
                    fields.push(("suss/initializer-form", value));
                }
            }
            fields.push((
                "suss/analysis-completed",
                self.flag(info.analysis_completed)?,
            ));
            fields.push(("suss/defonce", self.flag(info.once)?));
            fields.push((
                "suss/initializer-recorded",
                self.flag(info.initializer.is_some())?,
            ));
            if !provisional && let Some(doc) = &info.docstring {
                fields.retain(|(name, _)| *name != "doc");
                fields.push(("doc", self.scalar(Literal::String(doc.clone()))?));
            }
            if let Some(callable) = callable {
                if self.sources {
                    fields.push(("suss/source-function", self.callable(callable)?));
                }
                const FUNCTION_FIELDS: [&str; 6] = [
                    "fn-var",
                    "variadic?",
                    "max-fixed-arity",
                    "method-params",
                    "arglists",
                    "arglists-meta",
                ];
                if property("declared").is_some_and(truthy) {
                    // The pinned analyzer leaves this initializer's provisional
                    // symbol metadata in the catalog. Completed source callable
                    // facts above remain a separate Suss extension.
                    // The raw selected fields were already copied above, even
                    // without a source callable in a provisional initializer.
                } else if let Some(top) =
                    property("top-fn").filter(|form| !matches!(form.kind, Kind::Nil))
                {
                    // if-some distinguishes nil from an empty map. The map
                    // replaces the computed arity/arglist group and can also
                    // override fn-var; retain selected field presence and data.
                    let pairs: Vec<(&Form, &Form)> = match &top.kind {
                        Kind::Map(items) => items
                            .chunks_exact(2)
                            .map(|pair| (&pair[0], &pair[1]))
                            .collect(),
                        // Pinned merge conjoins a direct vector as one entry.
                        Kind::Vector(items) if items.len() == 2 => {
                            vec![(&items[0], &items[1])]
                        }
                        // Empty seqable values conjoin no entries. Nonempty
                        // reader sequences cannot contain JVM Map$Entry values.
                        Kind::List(items) | Kind::Set(items) if items.is_empty() => vec![],
                        Kind::String(units) if units.is_empty() => vec![],
                        _ => {
                            return Err(SessionError::Host(wasmtime::Error::msg(
                                "Function declaration top-fn requires mergeable reader data",
                            )));
                        }
                    };
                    let macro_flag = property("macro").is_some_and(truthy);
                    fields.retain(|(name, _)| *name != "fn-var");
                    fields.push(("fn-var", self.flag(!macro_flag)?));
                    for field in [
                        "name",
                        "ns",
                        "tag",
                        "ret-tag",
                        "fn-var",
                        "variadic?",
                        "max-fixed-arity",
                        "method-params",
                        "arglists",
                        "arglists-meta",
                        "private",
                        "dynamic",
                        "doc",
                        "declared",
                        "line",
                        "column",
                        "file",
                        "meta",
                    ] {
                        if let Some(form) = pairs.iter().rev().find_map(|(key, value)| {
                            matches!(&key.kind, Kind::Keyword(key)
                                if key.namespace.is_none() && key.name == field)
                            .then_some(*value)
                        }) {
                            fields.retain(|(name, _)| *name != field);
                            fields.push((field, self.form(form, depth + 1)?));
                        }
                    }
                } else {
                    // Normal callable defaults replace the selected raw group.
                    // Empty top-fn instead leaves its five raw arity fields.
                    fields.retain(|(name, _)| !FUNCTION_FIELDS.contains(name));
                    let macro_flag = property("macro")
                        .is_some_and(|value| !matches!(value.kind, Kind::Nil | Kind::Bool(false)));
                    fields.push(("fn-var", self.flag(!macro_flag)?));
                    fields.push(("variadic?", self.flag(callable.variadic())?));
                    let fixed = callable.max_fixed_arity().ok_or_else(|| {
                        SessionError::Host(wasmtime::Error::msg(
                            "Invalid source function declaration",
                        ))
                    })?;
                    fields.push(("max-fixed-arity", self.number(fixed)?));
                    // Preserve every analyzed source signature, including duplicate
                    // arities. Emitted dispatch methods are a separate contract.
                    let mut methods = Vec::new();
                    for method in &callable.methods {
                        let parameters = method
                            .parameters
                            .iter()
                            .map(|parameter| self.symbol(&parameter.name))
                            .collect::<Result<Vec<_>>>()?;
                        methods.push(self.vector(&parameters)?);
                    }
                    self.charge(0)?;
                    fields.push(("method-params", self.recipe(Recipe::List(methods))?));
                    // The pinned analyzer retains the reader value of :arglists,
                    // including its quote, and maps meta over that value's elements.
                    let arglists = property("arglists");
                    let argument_data = if let Some(form) = arglists {
                        self.form(form, depth + 1)?
                    } else {
                        self.scalar(Literal::Nil)?
                    };
                    fields.push(("arglists", argument_data));
                    let mut argument_metadata = Vec::new();
                    if let Some(form) = arglists {
                        let items = match &form.kind {
                            Kind::List(items) | Kind::Vector(items) | Kind::Set(items) => {
                                items.as_slice()
                            }
                            // Map sequence entries and UTF-16 character values have
                            // no metadata, unlike original reader collection items.
                            Kind::Map(items) => {
                                for _ in 0..items.len() / 2 {
                                    argument_metadata.push(self.scalar(Literal::Nil)?);
                                }
                                &[]
                            }
                            Kind::String(units) => {
                                for _ in units {
                                    argument_metadata.push(self.scalar(Literal::Nil)?);
                                }
                                &[]
                            }
                            Kind::Nil => &[],
                            _ => {
                                return Err(SessionError::Host(wasmtime::Error::msg(
                                    "Function declaration arglists requires seqable reader data",
                                )));
                            }
                        };
                        for item in items {
                            let pairs =
                                crate::portable_macro_data::normalized_reader_metadata(self.session, item)?;
                            let value = if pairs.is_empty() {
                                self.scalar(Literal::Nil)?
                            } else {
                                self.form(
                                    &Form {
                                        span: item.span.clone(),
                                        metadata: vec![],
                                        kind: Kind::Map(pairs),
                                    },
                                    depth + 1,
                                )?
                            };
                            argument_metadata.push(value);
                        }
                    }
                    self.charge(0)?;
                    fields.push((
                        "arglists-meta",
                        self.recipe(Recipe::List(argument_metadata))?,
                    ));
                }
            }
            if !provisional
                && property("declared").is_some_and(truthy)
                && let Some(arglists) = property("arglists").filter(|value| truthy(value))
            {
                // Fresh forward declaration metadata supplies method data, not
                // an analyzed initializer or an executable source callable.
                // Match parse-def's second over the retained reader value.
                let nil = || Form {
                    span: 0..0,
                    metadata: vec![],
                    kind: Kind::Nil,
                };
                let parameters = match &arglists.kind {
                    Kind::List(items) | Kind::Vector(items) | Kind::Set(items) => {
                        items.get(1).cloned().unwrap_or_else(nil)
                    }
                    Kind::Map(items) => {
                        items.chunks_exact(2).nth(1).map_or_else(nil, |pair| Form {
                            span: 0..0,
                            metadata: vec![],
                            kind: Kind::Vector(pair.to_vec()),
                        })
                    }
                    Kind::String(units) => units.get(1).map_or_else(nil, |unit| Form {
                        span: 0..0,
                        metadata: vec![],
                        kind: Kind::String(vec![*unit]),
                    }),
                    _ => {
                        return Err(SessionError::Host(wasmtime::Error::msg(
                            "Declared argument lists require seqable reader data",
                        )));
                    }
                };
                fields
                    .retain(|(name, _)| !matches!(*name, "declared" | "fn-var" | "method-params"));
                fields.push(("declared", self.flag(true)?));
                fields.push(("fn-var", self.flag(true)?));
                fields.push(("method-params", self.form(&parameters, depth + 1)?));
            }
            if let Some(tag) = completed_tag {
                let field = if callable.is_some() { "ret-tag" } else { "tag" };
                fields.retain(|(name, _)| *name != field);
                fields.push((field, self.form(&tag, depth + 1)?));
            }
        }
        // Share the final metadata value of this captured declaration revision,
        // including a top-fn overlay. Reader occurrences remain independently
        // constructed elsewhere; resolved var copies reuse this catalog value
        // within this build.
        if let Some((_, meta)) = fields.iter_mut().find(|(name, _)| *name == "meta") {
            self.charge(0)?;
            *meta = self.recipe(Recipe::Alias(*meta))?;
        }
        let value = self.map(fields)?;
        trace(self.session, "finished")?;
        self.declarations.insert(key, (info.cloned(), value));
        Ok(value)
    }
}
