use super::*;

impl Analyzer<'_> {
    // Object method names use the pinned hyphen-to-underscore munging.
    // Raw named property reads/writes deliberately retain their current boundary.
    // Other munging characters still receive the existing explicit diagnostic.
    pub(super) fn object_method_name(form: &Form, name: &str) -> Result<String, Diagnostic> {
        Self::property_name(form, &format!(".-{}", name.replace('-', "_")))
    }
    pub(super) fn property_name(form: &Form, operator: &str) -> Result<String, Diagnostic> {
        // Host field/method spellings use the pinned compiler's empty-reserved
        // munge policy; source type declarations use its default reserved set.
        let units = crate::portable::compiler_names::munge_name_with_reserved(
            &operator[2..].encode_utf16().collect::<Vec<_>>(), |_| false);
        let name = String::from_utf16(&units).map_err(|_| fail(
            form.span.clone(), "Property name contains invalid UTF16"))?;
        if !name
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c == b'$')
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
        {
            return Err(fail(
                form.span.clone(),
                "Computed or munged property names are not implemented yet",
            ));
        }
        Ok(name)
    }
    pub(super) fn list(
        &mut self,
        form: &Form,
        items: &[Form],
        context: super::super::AnalysisContext,
        tail: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        let Kind::Symbol(symbol) = &items[0].kind else {
            // `(:k m)` and `(:k m not-found)` are core's `get`, as Clojure's
            // Keyword.invoke is (#442): the keyword is a constant, so the
            // operands still evaluate once, in order. Core itself keeps the
            // keyword call, since it may invoke keywords before get exists.
            if !self.privileged
                && matches!(items[0].kind, Kind::Keyword(_) | Kind::AutoKeyword(_))
                && (2..=3).contains(&items.len())
            {
                let mut call = form.clone();
                let get = Form {
                    span: items[0].span.clone(),
                    metadata: vec![],
                    kind: Kind::Symbol(suss_reader::Symbol { namespace: Some("suss.core".into()), name: "get".into() }),
                };
                let mut rewritten = vec![get, items[1].clone(), items[0].clone()];
                rewritten.extend(items[2..].iter().cloned());
                call.kind = Kind::List(rewritten);
                let Kind::List(rewritten) = &call.kind else { unreachable!() };
                return self.list(&call, rewritten, context, tail, name_hint);
            }
            return self.call(form, items);
        };
        let args = &items[1..];
        let bare = symbol.namespace.is_none();
        if bare
            && symbol.name == "this-as"
            && !self.locals.contains_key("this-as")
            && !self.fields.contains_key("this-as")
        {
            if args.len() < 2 {
                return Err(fail(form.span.clone(), "this-as requires a binding and body"));
            }
            let Kind::Symbol(name) = &args[0].kind else {
                return Err(fail(args[0].span.clone(), "this-as binding must be a symbol"));
            };
            if name.namespace.is_some() || name.name == "&" {
                return Err(fail(args[0].span.clone(), "this-as binding must be unqualified"));
            }
            let outer = self.locals.clone();
            let current = self.nominal(form, Nominal::CurrentThis, Vec::new());
            let id = BindingId(self.next);
            self.next += 1;
            self.insert_local(
                &args[0],
                id,
                Type::Value,
                LocalKind::Let,
                Some(current.clone()),
            );
            let source_binding = self.locals[&name.name].clone();
            let body = self.analyzed_body(
                &args[1..],
                form.span.clone(),
                context.returning(),
                tail,
            );
            self.locals = outer;
            let body = Box::new(body?);
            *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                std::sync::Arc::new(SourceNode::Bindings {
                    is_loop: false,
                    is_letfn: false,
                    bindings: vec![source_binding].into(),
                    body: std::sync::Arc::new(body.as_ref().clone()),
                }),
            );
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: body.ty,
                kind: std::sync::Arc::new(Expression::Let {
                    bindings: vec![Binding {
                        id,
                        name: name.name.clone(),
                        metadata: args[0].metadata.clone(),
                        span: args[0].span.clone(),
                        value: current,
                    }],
                    body,
                }),
            });
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap")
            && symbol.name == "direct-protocol-call"
        {
            return self.direct_protocol_call(form, args);
        }
        if symbol.namespace.as_deref() == Some("suss.async") {
            if symbol.name == "future*" {
                let suspendable = std::mem::replace(&mut self.suspendable, true);
                let target = self.target.take();
                let locals = self.locals.clone();
                let body = self.analyzed_body(
                    args,
                    form.span.clone(),
                    super::super::AnalysisContext::Return,
                    false,
                );
                self.suspendable = suspendable;
                self.target = target;
                self.locals = locals;
                let body = body?;
                let mut captures = BTreeSet::new();
                free_bindings(&body, &BTreeSet::new(), &mut captures);
                *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                    std::sync::Arc::new(SourceNode::Future(std::sync::Arc::new(body.clone()))),
                );
                return Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Future {
                        captures: captures.into_iter().collect(),
                        body: Box::new(body),
                    }),
                });
            }
            if symbol.name == "await*" {
                if !self.suspendable {
                    return Err(fail(
                        form.span.clone(),
                        "await is legal only inside a future body",
                    ));
                }
                if args.len() != 1 {
                    return Err(fail(
                        form.span.clone(),
                        "await requires exactly one operand",
                    ));
                }
                let value = self.form(&args[0])?;
                *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                    std::sync::Arc::new(SourceNode::Await(std::sync::Arc::new(value.clone()))),
                );
                return Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Await {
                        value: Box::new(value),
                    }),
                });
            }
        }
        if symbol.namespace.as_deref() == Some("suss.compiler") && symbol.name == "cell-defined?" {
            if args.len() != 1 {
                return Err(fail(
                    form.span.clone(),
                    "Compiler cell-defined? requires one qualified symbol",
                ));
            }
            let Kind::Symbol(target) = &args[0].kind else {
                return Err(fail(
                    args[0].span.clone(),
                    "Compiler cell-defined? requires a qualified symbol, not an evaluated value",
                ));
            };
            let Some(namespace) = target.namespace.as_deref() else {
                return Err(fail(
                    args[0].span.clone(),
                    "Compiler cell-defined? requires an explicit namespace identity",
                ));
            };
            // resolve filters reader/internal reservations. Reject before the
            // fallback can promote a ReaderCell through declare_cell; only an
            // actual source declaration may make that identity public.
            if self
                .environment
                .is_hidden_cell(self.phase, namespace, &target.name)
            {
                return Err(fail(
                    args[0].span.clone(),
                    "Compiler-owned cells are not source publication targets",
                ));
            }
            // Existing aliases/refers resolve through the ordinary phase catalog.
            // A fresh generated type can query a real unbound cell only in the
            // current, already declared namespace; no arbitrary namespace or
            // source declaration facts are fabricated for an existence probe.
            let global = match self
                .environment
                .resolve(self.phase, target, args[0].span.clone())
            {
                Ok(ResolvedBinding::Cell(global)) => global,
                Ok(_) => {
                    return Err(fail(
                        args[0].span.clone(),
                        "Compiler cell-defined? requires a source cell, not a compiler bootstrap binding",
                    ));
                }
                Err(_) if namespace == self.environment.current_namespace(self.phase) => self
                    .environment
                    .declare_cell(self.phase, namespace, &target.name)?,
                Err(error) => return Err(error),
            };
            if self
                .environment
                .is_hidden_cell(self.phase, global.namespace(), global.name())
            {
                return Err(fail(
                    args[0].span.clone(),
                    "Compiler-owned cells are not source publication targets",
                ));
            }
            let cell = Hir {
                source: None,
                span: args[0].span.clone(),
                metadata: Vec::new(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::GlobalCell(global)),
            };
            return Ok(self.nominal(form, Nominal::BindingDefined, vec![cell]));
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap") {
            // JVM core callbacks can read a public Var once per invocation
            // (get-in's reduce1 get). Read its public cell without constructing
            // a native Var, so ordinary source loading needs no shipped links.
            if symbol.name == "public-core-value" {
                if !self.privileged && self.environment.current_namespace(self.phase) != "suss.core" {
                    return Err(fail(form.span.clone(), "Public core value adapter requires compiled core"));
                }
                if args.len() != 1 {
                    return Err(fail(form.span.clone(), "Public core value adapter requires one core symbol"));
                }
                let Kind::Symbol(target) = &args[0].kind else {
                    return Err(fail(args[0].span.clone(), "Public core value adapter requires a symbol"));
                };
                let binding = self.environment.resolve(self.phase, target, args[0].span.clone())?;
                let ResolvedBinding::Cell(global) = binding else {
                    return Err(fail(args[0].span.clone(), "Public core value adapter requires a defined public core cell"));
                };
                let metadata = match self.environment.definition_info(&global) {
                    Some(info) => reader_metadata_pairs(&info.declaration)?,
                    None => Vec::new(),
                };
                let private = metadata.chunks_exact(2).any(|pair| {
                    matches!(&pair[0].kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "private")
                        && !matches!(pair[1].kind, Kind::Nil | Kind::Bool(false))
                });
                if global.namespace() != "suss.core" || private || super::super::bootstrap::is_core_private(global.name()) {
                    return Err(fail(args[0].span.clone(), "Public core value adapter requires a public core cell"));
                }
                return Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Global(global)),
                });
            }
            if symbol.name=="decimal-context-getter-install" && !self.privileged
                && self.environment.current_namespace(self.phase)!="suss.core" {
                return Err(fail(form.span.clone(),"Math context installation requires compiled core"));
            }
            let long_bits = match symbol.name.as_str() {
                "long-bit-and" => Some(Bitwise::And),
                "long-bit-or" => Some(Bitwise::Or),
                "long-bit-xor" => Some(Bitwise::Xor),
                "long-bit-shift-left" => Some(Bitwise::Left),
                "long-unsigned-bit-shift-right" => Some(Bitwise::Unsigned),
                _ => None,
            };
            if let Some(operation) = long_bits {
                if !self.privileged && self.environment.current_namespace(self.phase) != "suss.core" {
                    return Err(fail(form.span.clone(), "Private long bit adapters require compiled core"));
                }
                return self.selected_bitwise_form(form, args, operation);
            }
            if matches!(symbol.name.as_str(), "long-add" | "long-less" | "chunk-index-add") {
                if !self.privileged && self.environment.current_namespace(self.phase) != "suss.core" {
                    return Err(fail(form.span.clone(), "Private chunk adapters require compiled core"));
                }
                if args.len() != 2 {
                    return Err(fail(form.span.clone(), format!("{} requires two operands", symbol.name)));
                }
                // These core loop counters and offsets are longs. Keep their
                // addition and comparison in the existing checked raw route,
                // rather than core's legacy coercing/boxed operations.
                let mut arguments = Vec::new();
                for argument in args {
                    let value = self.form(argument)?;
                    arguments.push(self.nominal(argument, Nominal::LongCast, vec![value]));
                }
                if symbol.name == "chunk-index-add" && self.privileged {
                    // Only owned chunk loops use this: i starts at zero and
                    // advances while i<size; a compacted output j<=i. Admitted
                    // chunk offsets plus i are bounded by immutable storage.
                    // Ordinary source-core loading keeps checked addition.
                    return Ok(self.nominal(form, Nominal::ChunkIndexAdd, arguments));
                }
                if symbol.name == "long-less" {
                    return Ok(Hir { source: None, span: form.span.clone(),
                        metadata: form.metadata.clone(), ty: Type::Bool,
                        kind: std::sync::Arc::new(Expression::Comparison {
                            operation: Comparison::NumberLess, arguments,
                        }) });
                }
                return Ok(Hir { source: None, span: form.span.clone(),
                    metadata: form.metadata.clone(), ty: Type::Number,
                    kind: std::sync::Arc::new(Expression::Arithmetic {
                        operator: Arithmetic::Add, arguments, coercing: false,
                        primitive_overloads: vec![],
                    }) });
            }
            let operation = match symbol.name.as_str() {
                "apply-sequence-ops!" => Some(Nominal::ApplySequenceOps),
                "list-function" => Some(Nominal::ListFunction),
                "apply-callee" => Some(Nominal::ApplyCallee),
                "apply-spread" => Some(Nominal::ApplySpread),
                "apply-to-seq" => Some(Nominal::ApplyToSeq),
                "apply-fixed" => Some(Nominal::ApplyFixed),
                "number?" => Some(Nominal::IsNumber),
                "ratio?" => Some(Nominal::IsRatio),
                "decimal?" => Some(Nominal::IsDecimal),
                "math-context?" => Some(Nominal::IsMathContext),
                "decimal-from-integer" => Some(Nominal::DecimalNew),
                "as-decimal" => Some(Nominal::DecimalCoerce),
                "math-context-new" => Some(Nominal::DecimalContextNew),
                "binding-getter-macro?" => Some(Nominal::BindingGetterMacro),
                "binding-getter-macro-set!" => Some(Nominal::BindingGetterMacroSet),
                "decimal-context-getter-install" => Some(Nominal::DecimalContextGetter),
                "bigint?" => Some(Nominal::IsBigInt),
                "biginteger?" => Some(Nominal::IsBigInteger),
                "keyword?" => Some(Nominal::IsKeyword),
                // Reference identity alone, as for interned keywords (#442).
                "same-reference?" => Some(Nominal::SameReference),
                "string?" => Some(Nominal::IsString),
                "boolean?" => Some(Nominal::IsBoolean),
                "undefined?" => Some(Nominal::IsUndefined),
                "value-add" => Some(Nominal::ValueAdd),
                "object-factory" => Some(Nominal::NativeObjectFactory),
                "native-object?" => Some(Nominal::IsNativeObject),
                "fixed-arity-fn?" => Some(Nominal::FixedArityFn),
                "same-nominal-type?" => Some(Nominal::SameNominalType),
                "type-constructor?" => Some(Nominal::IsTypeConstructor),
                "value-constructor" => Some(Nominal::ValueConstructor),
                "type-name" => Some(Nominal::TypeName),
                "display-leaf" => Some(Nominal::DisplayLeaf),
                "function-name" => Some(Nominal::SourceFunctionName),
                "object-default-prototype" => Some(Nominal::NativeObjectDefaultPrototype),
                "coerce-string" => Some(Nominal::CoerceString),
                "object-coerce-string" => Some(Nominal::ObjectCoerceString),
                "concat-string" => Some(Nominal::ConcatString),
                "join-strings" => Some(Nominal::JoinStrings),
                "string-hash" => Some(Nominal::StringHash),
                "vector-nth" => Some(Nominal::VectorNth),
                "object-array-copy-forward" => Some(Nominal::ObjectArrayCopy(false)),
                "object-array-copy-backward" => Some(Nominal::ObjectArrayCopy(true)),
                "map-get" => Some(Nominal::ArrayMapGet),
                "map-contains" => Some(Nominal::MapContains),
                "map-get-or" => Some(Nominal::MapGetOr),
                "map-entry-type!" => Some(Nominal::MapEntryType),
                "hash-map-types!" => Some(Nominal::HashMapTypes),
                "chunk-types!" => Some(Nominal::ChunkTypes),
                "chunk-long-sum" => Some(Nominal::ChunkLongSum),
                "transient-vector-types!" => Some(Nominal::TransientVectorTypes),
                "transient-map-types!" => Some(Nominal::TransientMapTypes),
                "transient-map-assoc" => Some(Nominal::TransientMapAssoc),
                "transient-map-conj" => Some(Nominal::TransientMapConj),
                "transient-vector-append" => Some(Nominal::TransientVectorAppend),
                "chunk-nth" => Some(Nominal::ChunkNth),
                "chunk-append" => Some(Nominal::ChunkAppend),
                "chunk-array" => Some(Nominal::ChunkArray),
                "chunk-offset" => Some(Nominal::ChunkOffset),
                "chunk-seq" => Some(Nominal::ChunkSeq),
                // Core's early definitions precede its public long var.
                "long-cast" => Some(Nominal::LongCast),
                "string-index-of" => Some(Nominal::StringIndexOf),
                "string-slice" => Some(Nominal::StringSlice),
                "string-from-unit" => Some(Nominal::StringFromUnit),
                "error" => Some(Nominal::LanguageError),
                "error?" => Some(Nominal::IsLanguageError),
                "object-get" => Some(Nominal::NativeObjectGet),
                "object-set" => Some(Nominal::NativeObjectSet),
                "object-set-strict" => Some(Nominal::NativeObjectStrictSet),
                _ => None,
            };
            if let Some(operation) = operation {
                let chunk = matches!(operation, Nominal::ChunkLongSum | Nominal::ChunkTypes | Nominal::ChunkNth | Nominal::ChunkAppend
                    | Nominal::ChunkArray | Nominal::ChunkOffset | Nominal::ChunkSeq);
                let ordinary_core = !self.privileged
                    && self.environment.current_namespace(self.phase) == "suss.core";
                let var_macro = matches!(operation, Nominal::BindingGetterMacro | Nominal::BindingGetterMacroSet);
                if var_macro && !self.privileged && !ordinary_core {
                    return Err(fail(form.span.clone(), "Var macro flags require compiled core"));
                }
                let transient_vector = matches!(operation, Nominal::TransientVectorTypes | Nominal::TransientVectorAppend);
                let transient_map = matches!(operation, Nominal::TransientMapTypes | Nominal::TransientMapAssoc | Nominal::TransientMapConj);
                if transient_map && !self.privileged && !ordinary_core {
                    return Err(fail(form.span.clone(), "Private transient map adapters require compiled core"));
                }
                if transient_vector && !self.privileged && !ordinary_core {
                    return Err(fail(form.span.clone(), "Private transient vector adapters require compiled core"));
                }
                if (chunk || operation == Nominal::LongCast) && !self.privileged && !ordinary_core {
                    return Err(fail(form.span.clone(), "Private chunk adapters require compiled core"));
                }
                if matches!(operation, Nominal::ApplySequenceOps | Nominal::ApplyCallee
                    | Nominal::ApplySpread | Nominal::ApplyToSeq | Nominal::ApplyFixed | Nominal::ListFunction)
                    && !self.privileged && self.environment.current_namespace(self.phase) != "suss.core" {
                    return Err(fail(form.span.clone(), "Private apply adapters require compiled core"));
                }
                if !operation.valid(&vec![Type::Value; args.len()]) {
                    return Err(fail(
                        form.span.clone(),
                        "Invalid private native object adapter arity",
                    ));
                }
                let mut operands = args
                    .iter()
                    .map(|argument| self.form(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                if var_macro && ordinary_core {
                    return Ok(self.ordinary_var_macro_adapter(form, operation, operands));
                }
                if (chunk || transient_vector || transient_map) && ordinary_core {
                    // Direct source loading keeps user-extensible descriptors.
                    // It cannot register them as canonical or access native
                    // storage, even when its namespace is suss.core. Evaluate
                    // operands in order, then take the existing source fallback.
                    let value = if matches!(operation, Nominal::ChunkTypes | Nominal::TransientVectorTypes | Nominal::TransientMapTypes) { Literal::Nil } else { Literal::Undefined };
                    operands.push(self.literal_form(form, value));
                    return Ok(Hir { source: None, span: form.span.clone(),
                        metadata: form.metadata.clone(), ty: Type::Value,
                        kind: std::sync::Arc::new(Expression::Do(operands)) });
                }
                return Ok(self.nominal(form, operation, operands));
            }
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap") {
            let operation = match symbol.name.as_str() {
                "f64-coerce" => Some(Bitwise::F64Coerce),
                "f64-word0" => Some(Bitwise::F64Word0),
                "f64-word4" => Some(Bitwise::F64Word4),
                "f64-floor" => Some(Bitwise::F64Floor),
                "f64-ceil" => Some(Bitwise::F64Ceil),
                "f64-finite" => Some(Bitwise::F64Finite),
                "f64-safe-integer" => Some(Bitwise::F64SafeInteger),
                "f64-time-clip" => Some(Bitwise::F64TimeClip),
                "random-double" => Some(Bitwise::RandomDouble),
                "evaluate-form" => Some(Bitwise::EvaluateForm),
                "namespace-interns" => Some(Bitwise::NamespaceInterns),
                "hash-unencoded-chars" => Some(Bitwise::HashUnencodedChars),
                "binding-getter-unbound-init!" => Some(Bitwise::BindingGetterUnboundInit),
                "binding-getter-root-set!" => Some(Bitwise::BindingGetterRootSet),
                "binding-getter-root-get" => Some(Bitwise::BindingGetterRootGet),
                "safe-integer-remainder" => Some(Bitwise::SafeIntegerRemainder),
                "f64-remainder" => Some(Bitwise::F64Remainder),
                "identity-uid" => Some(Bitwise::IdentityUid),
                "quot" => Some(Bitwise::Quot),
                "rem" => Some(Bitwise::Rem),
                "abs" => Some(Bitwise::Abs),
                "unchecked-add" => Some(Bitwise::UncheckedAdd),
                "unchecked-subtract" => Some(Bitwise::UncheckedSubtract),
                "unchecked-multiply" => Some(Bitwise::UncheckedMultiply),
                "unchecked-negate" => Some(Bitwise::UncheckedNegate),
                "promote-add" => Some(Bitwise::PromoteAdd),
                "promote-subtract" => Some(Bitwise::PromoteSubtract),
                "promote-multiply" => Some(Bitwise::PromoteMultiply),
                "promote-negate" => Some(Bitwise::PromoteNegate),
                "ratio" => Some(Bitwise::MakeRatio),
                "ratio-numerator" => Some(Bitwise::RatioNumerator),
                "ratio-denominator" => Some(Bitwise::RatioDenominator),
                "ratio-integer" => Some(Bitwise::RatioInteger),
                "as-bigint" => Some(Bitwise::ToBigInt),
                "as-biginteger" => Some(Bitwise::ToBigInteger),
                "max" => Some(Bitwise::Max),
                "min" => Some(Bitwise::Min),
                "long?" => Some(Bitwise::LongTest),
                "double?" => Some(Bitwise::DoubleTest),
                "to-long" => Some(Bitwise::ToLong),
                "range-count" => Some(Bitwise::RangeCount),
                "parse-long" => Some(Bitwise::ParseLong),
                "parse-decimal-long" => Some(Bitwise::ParseDecimalLong),
                "hash-number" => Some(Bitwise::HashNumber),
                "case-number-hash" => Some(Bitwise::CaseNumberHash),
                "equiv" => Some(Bitwise::Equiv),
                "cast" => Some(Bitwise::Cast),
                "int-value" => Some(Bitwise::IntValue),
                "packed-array" => Some(Bitwise::PackedNew),
                "packed-store" => Some(Bitwise::PackedStore),
                "packed-array?" => Some(Bitwise::PackedTest),
                "object-array?" => Some(Bitwise::ObjectsTest),
                "vector-type!" => Some(Bitwise::VectorType),
                "array-map-type!" => Some(Bitwise::ArrayMapType),
                "vector-count" => Some(Bitwise::VectorCount),
                "packed-copy" => Some(Bitwise::PackedCopy),
                "bit-count" => Some(Bitwise::BitCount),
                _ => None,
            };
            if let Some(operation) = operation {
                return self.bitwise_form(form, args, operation);
            }
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap")
            && matches!(symbol.name.as_str(), "case-hash<" | "case-hash=" | "case-identical")
        {
            if args.len() != 2 { return Err(fail(form.span.clone(), "Wrong private case comparison arity")); }
            let operation = match symbol.name.as_str() {
                "case-hash<" => Comparison::NumberLess,
                "case-hash=" => Comparison::CaseEqual,
                _ => Comparison::StrictEqual,
            };
            // These compiler-authored comparisons keep their selected operation;
            // source numeric rewriting must not turn keyword identity into =.
            let arguments = args.iter().map(|arg| self.form(arg)).collect::<Result<Vec<_>, _>>()?;
            return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
                ty: Type::Bool, kind: std::sync::Arc::new(Expression::Comparison { operation, arguments }) });
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap")
            && matches!(symbol.name.as_str(), "case-hash-code" | "case-equiv")
        {
            let (name, arity) = if symbol.name == "case-equiv" { ("=", 2) } else { ("case-hash-code", 1) };
            if args.len() != arity {
                return Err(fail(form.span.clone(), "Wrong private case helper arity"));
            }
            // A compiler-authored call to shipped core's fixed definition,
            // never a user-resolvable cell or the live public equality var.
            let binding = self.environment.resolve(self.phase,
                &suss_reader::Symbol::namespaced("suss.core", name), form.span.clone())?;
            let global = self.environment.existing_core_link(binding.global())
                .ok_or_else(|| fail(form.span.clone(), "Private case helper requires shipped core"))?;
            let callee = Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Global(global)) };
            let arguments = args.iter().map(|arg| self.form(arg)).collect::<Result<Vec<_>, _>>()?;
            return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
                ty: Type::Value, kind: std::sync::Arc::new(Expression::Call { callee: Box::new(callee), arguments }) });
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap") && symbol.name == "nil?" {
            if args.len() != 1 {
                return Err(fail(
                    form.span.clone(),
                    "Bootstrap nil? requires one operand",
                ));
            }
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Bool,
                kind: std::sync::Arc::new(Expression::NilTest(Box::new(self.form(&args[0])?))),
            });
        }
        if bare && symbol.name.starts_with(".-") {
            if args.len() != 1 || matches!(args[0].kind, Kind::Nil) {
                return Err(fail(
                    form.span.clone(),
                    "Named property read requires one non-literal-nil owner",
                ));
            }
            let key = Self::property_name(form, &symbol.name)?;
            let owner = self.form(&args[0])?;
            let key = self.literal_form(form, Literal::String(key.encode_utf16().collect()));
            return self.callable_named_get(form, owner, key, &symbol.name[2..]);
        }
        if bare && symbol.name.starts_with('.') && !symbol.name.starts_with(".-") {
            let Some(owner) = args.first() else {
                return Err(fail(form.span.clone(), "Method call requires a receiver"));
            };
            let key = Self::object_method_name(form, &symbol.name[1..])?;
            let owner_value = self.form(owner)?;
            let owner_binding = self.fresh_binding(owner, owner_value);
            let owner_read = self.local(owner, owner_binding.id);
            let key = self.literal_form(form, Literal::String(key.encode_utf16().collect()));
            let lookup =
                self.callable_named_get(form, owner_read.clone(), key, &symbol.name[1..])?;
            let method_binding = self.fresh_binding(form, lookup);
            let mut arguments = vec![self.local(form, method_binding.id), owner_read];
            for arg in &args[1..] {
                arguments.push(self.form(arg)?);
            }
            let body = self.nominal(form, Nominal::ObjectInvoke, arguments);
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Let {
                    bindings: vec![owner_binding, method_binding],
                    body: Box::new(body),
                }),
            });
        }
        if symbol.name.ends_with('.') && symbol.name.len() > 1 {
            let mut constructor = items[0].clone();
            let Kind::Symbol(name) = &mut constructor.kind else {
                unreachable!()
            };
            name.name.pop();
            // Pinned macroexpand-1 rewrites Foo. to genuine (new Foo ...)
            // syntax before analysis. Keep that source record, not the lowered
            // descriptor call or the original shorthand invocation.
            constructor.metadata.clear();
            let mut parts = vec![
                Form {
                    kind: Kind::Symbol(suss_reader::Symbol::new("new")),
                    span: items[0].span.clone(),
                    metadata: vec![],
                },
                constructor,
            ];
            parts.extend_from_slice(args);
            let mut expanded = form.clone();
            expanded.kind = Kind::List(parts);
            // This fixed rewrite cannot recurse through another trailing dot;
            // preserve the existing source-depth bound like let/loop rewrites.
            return stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
                self.expand_or_analyze(&expanded, context, tail, name_hint)
            });
        }
        if bare && symbol.name == "new" {
            if args.is_empty() {
                return Err(fail(form.span.clone(), "new requires a constructor"));
            }
            let arguments = args
                .iter()
                .map(|argument| self.form(argument))
                .collect::<Result<Vec<_>, _>>()?;
            *self.source_nodes.last_mut().expect("source node fact slot") =
                Some(std::sync::Arc::new(SourceNode::Construct {
                    class: std::sync::Arc::new(arguments[0].clone()),
                    arguments: arguments[1..].to_vec().into(),
                }));
            // A keyword is interned: constructing one gives the keyword of
            // that name (#361).
            // Core reads the type through its direct-link cell.
            let keyword = matches!(&*arguments[0].kind, Expression::Global(global)
                if matches!(global.namespace(), "suss.core" | "suss.internal.core-link") && global.name() == "Keyword");
            let mut construction = self.nominal(form, Nominal::Construct, arguments);
            if keyword {
                construction = self.nominal(form, Nominal::KeywordIntern, vec![construction]);
            }
            if self.privileged {
                return Ok(construction);
            }
            return Ok(self.nominal(form, Nominal::BuiltinConstructGuard, vec![construction]));
        }
        if symbol.namespace.as_deref() == Some("suss.bootstrap") && symbol.name == "quote-form" {
            if args.len() != 1 {
                return Err(fail(
                    form.span.clone(),
                    "quote-form requires exactly one operand",
                ));
            }
            return self.quote_form_data(&args[0]);
        }
        if bare && symbol.name == "quote" {
            if args.len() != 1 {
                return Err(fail(
                    form.span.clone(),
                    "quote requires exactly one operand",
                ));
            }
            return self.quote_data(&args[0], 0);
        }
        // Only true special forms bypass lexical and namespace resolution.
        let resolved = if bare
            && matches!(
                symbol.name.as_str(),
                "if" | "do" | "fn*" | "def" | "var" | "let*" | "letfn*" | "loop*" | "recur" | "throw" | "try" | "set!"
            ) {
            None
        } else {
            if bare
                && (self.locals.contains_key(&symbol.name)
                    || self.fields.contains_key(&symbol.name))
            {
                return self.call(form, items);
            }
            Some(
                if let Some(binding) = self.environment.resolve_bootstrap_macro(self.phase, symbol)
                {
                    binding
                } else {
                    self.environment
                        .resolve(self.phase, symbol, items[0].span.clone())?
                },
            )
        };
        if let Some(ResolvedBinding::BootstrapControl { operation, .. }) = &resolved {
            return self.control_form(form, args, *operation, context, tail);
        }
        if (2..=3).contains(&args.len()) && self.linked_core_call(&resolved, "get") {
            let operation = if args.len() == 3 { Nominal::MapGetOr } else { Nominal::ArrayMapGet };
            return self.lookup_call(form, items, operation, args.len(), None);
        }
        // assoc replaces a hash map's value inline (#443); a new key, or
        // anything else, is core's.
        if args.len() == 3 && self.linked_core_call(&resolved, "assoc") {
            return self.lookup_call(form, items, Nominal::MapAssoc, 3, None);
        }
        if args.len() == 2 && self.linked_core_call(&resolved, "contains?") {
            return self.lookup_call(form, items, Nominal::MapContains, 2, None);
        }
        // nth and first read a vector's element inline (#433); its undefined
        // answer, out of range or not a vector, is core's to give.
        // Clojure's nth has :inline metadata: a vector hit ignores root
        // rebinding in sessions too. Admit the shipped core definition, while
        // unknown/user definitions and lexical shadows retain their live call.
        let inline_nth = self.linked_core_call(&resolved, "nth")
            || matches!(&resolved, Some(ResolvedBinding::Cell(global))
                if global.namespace() == "suss.core" && global.name() == "nth"
                    && self.privileged_definition(global));
        if (2..=3).contains(&args.len()) && inline_nth {
            return self.lookup_call(form, items, Nominal::VectorNth, 2, None);
        }
        if args.len() == 1 && self.linked_core_call(&resolved, "first") {
            let zero = Form { span: form.span.clone(), metadata: vec![], kind: Kind::Long(0) };
            return self.lookup_call(form, items, Nominal::VectorNth, 1, Some(zero));
        }
        // `(= :k y)` in direct-linked user code (#360, #361): core's `=`
        // answers `(identical? x y)` when x is a keyword, as Clojure's
        // Keyword equality is identity, so a keyword literal first operand
        // compiles to that test. Only the first: `(= y :k)` asks y.
        if self.environment.direct_linking
            && !self.privileged
            && args.len() == 2
            && matches!(args[0].kind, Kind::Keyword(_) | Kind::AutoKeyword(_))
            && matches!(&resolved, Some(ResolvedBinding::Cell(global))
                if global.namespace() == "suss.core" && global.name() == "=")
        {
            let callee = self.form(&items[0])?;
            let arguments = args.iter().map(|arg| self.form(arg)).collect::<Result<Vec<_>, _>>()?;
            *self.source_nodes.last_mut().expect("source node fact slot") =
                Some(std::sync::Arc::new(SourceNode::Invoke {
                    callee: std::sync::Arc::new(callee),
                    arguments: arguments.clone().into(),
                }));
            return Ok(self.nominal(form, Nominal::SameReference, arguments));
        }
        // JVM core's promoting arithmetic is inline at arity >=2, unary -',
        // and inc'/dec'. Zero/unary +'/ *' remain ordinary function calls.
        // Resolve the actual core cell so lexical/user shadowing stays live.
        let inline_core = |name: &str| self.linked_core_call(&resolved, name)
            || matches!(&resolved, Some(ResolvedBinding::Cell(global))
                if global.namespace() == "suss.core" && global.name() == name && self.privileged_definition(global));
        if inline_core("num") && args.len() != 1 {
            return Err(fail(form.span.clone(),
                format!("Wrong number of args ({}) passed to: num inline", args.len())));
        }
        let promoting = if inline_core("+'") && args.len() >= 2 { Some(Bitwise::PromoteAdd) }
            else if inline_core("*'") && args.len() >= 2 { Some(Bitwise::PromoteMultiply) }
            else if inline_core("-'") && !args.is_empty() {
                Some(if args.len() == 1 { Bitwise::PromoteNegate } else { Bitwise::PromoteSubtract })
            } else if inline_core("inc'") && args.len() == 1 { Some(Bitwise::PromoteAdd) }
            else if inline_core("dec'") && args.len() == 1 { Some(Bitwise::PromoteSubtract) }
            else { None };
        if let Some(operation) = promoting {
            if args.len() > 256 { return Err(fail(form.span.clone(), "Promoting arithmetic expansion limit exceeded")); }
            let callee = self.form(&items[0])?;
            let arguments = args.iter().map(|arg| self.form(arg)).collect::<Result<Vec<_>,_>>()?;
            *self.source_nodes.last_mut().expect("source node fact slot") = Some(std::sync::Arc::new(SourceNode::Invoke {
                callee: std::sync::Arc::new(callee), arguments: arguments.clone().into(),
            }));
            // Clojure's nary-inline nests the operations. A failure in an
            // earlier pair precedes evaluation of later arguments; aliases
            // remain ordinary calls and evaluate all their operands first.
            let mut operands = arguments;
            if args.len() == 1 && operation != Bitwise::PromoteNegate {
                operands.push(self.literal_form(form, Literal::Long(1)));
            }
            let mut values = operands.into_iter();
            let first = values.next().expect("nonempty promoting operation");
            let body = if operation == Bitwise::PromoteNegate {
                Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Number,
                    kind: std::sync::Arc::new(Expression::Bitwise { operation, arguments: vec![first] }) }
            } else {
                values.fold(first, |left, right| Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Number,
                    kind: std::sync::Arc::new(Expression::Bitwise { operation, arguments: vec![left, right] }) })
            };
            return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(), ty: Type::Number,
                kind: body.kind.clone() });
        }
        // `(= x y)` and `(hash x)` on longs in i31 range (#387). Core's `=`
        // answers equiv for two numbers, and two i31 longs are equiv exactly
        // when identical; core's `hash` of a number is `number-hash`, as `=`
        // ignores IEquiv on numbers. So both test their operands inline and
        // call core only for anything else.
        if args.len() == 2 && self.linked_core_call(&resolved, "=") {
            // Two i31s are equal exactly when they're the same reference.
            return self.small_integer_call(form, items, |this, form, locals| this.nominal(form, Nominal::SameReference, locals));
        }
        if (2..=8).contains(&args.len()) && self.linked_core_call(&resolved, "str") {
            return self.str_call(form, items);
        }
        if args.len() == 1 && self.linked_core_call(&resolved, "hash") {
            // Core's `hash` always returns an integer (`hash-combine`'s
            // `bit-xor`s, literals or `number-hash`), so its result is cast
            // to a long and the hash joins raw.
            return self.typed_small_integer_call(
                form,
                items,
                |this, form, locals| this.nominal(form, Nominal::NumberHash, locals),
                Some(Nominal::LongCast),
            );
        }
        // A protocol method call dispatches at its own site (#378), as
        // Clojure's compiler emits a class test and an interface call at each
        // protocol call site rather than relying on the protocol fn's cache.
        if let Some(protocol) = self.protocol_call_site(&resolved, args.len()) {
            return self.protocol_site_call(form, items, &protocol);
        }
        if let Some(ResolvedBinding::BootstrapBitwise { operation, .. }) = &resolved {
            if !self.privileged && matches!(operation, Bitwise::Clear | Bitwise::Flip | Bitwise::Set | Bitwise::Test) {
                let callee = self.form(&items[0])?;
                let arguments = args.iter().map(|arg| self.form(arg)).collect::<Result<Vec<_>, _>>()?;
                *self.source_nodes.last_mut().expect("source node fact slot") =
                    Some(std::sync::Arc::new(SourceNode::Invoke {
                        callee: std::sync::Arc::new(callee.clone()), arguments: arguments.clone().into(),
                    }));
                return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
                    ty: Type::Value, kind: std::sync::Arc::new(Expression::Call { callee: Box::new(callee), arguments }) });
            }
            return self.bitwise_form(form, args, *operation);
        }
        if let Some(ResolvedBinding::BootstrapComparison { operation, .. }) = &resolved {
            return self.comparison_form(form, args, *operation);
        }
        if let Some(ResolvedBinding::BootstrapArray { operation, .. }) = &resolved {
            return self.array_form(form, args, *operation);
        }
        if let Some(ResolvedBinding::Nominal {
            form: nominal_form, ..
        }) = &resolved
        {
            return self.nominal_form(form, args, *nominal_form);
        }
        if bare && symbol.name == "set!" {
            if args.len() != 2 {
                return Err(fail(form.span.clone(), "set! requires a var and value"));
            }
            if let Kind::List(target) = &args[0].kind {
                if let Some(Form {
                    kind: Kind::Symbol(name),
                    ..
                }) = target.first()
                {
                    if name.namespace.is_none() && name.name.starts_with(".-") {
                        if target.len() != 2 || matches!(target[1].kind, Kind::Nil) {
                            return Err(fail(
                                args[0].span.clone(),
                                "Named property assignment requires one non-literal-nil owner",
                            ));
                        }
                        let key = Self::property_name(&args[0], &name.name)?;
                        let owner = self.form(&target[1])?;
                        let key = self
                            .literal_form(&args[0], Literal::String(key.encode_utf16().collect()));
                        let value = self.form(&args[1])?;
                        return Ok(self.nominal(form, Nominal::NamedSet, vec![owner, key, value]));
                    }
                }
            }
            if let Kind::Symbol(name) = &args[0].kind {
                if name.namespace.is_none() && !self.locals.contains_key(&name.name) {
                    if let Some(mut field) = self.fields.get(&name.name).cloned() {
                        if !field.mutable {
                            return Err(fail(
                                args[0].span.clone(),
                                "Cannot assign a local or immutable field",
                            ));
                        }
                        let Expression::Nominal {
                            operation,
                            mut arguments,
                        } = field.access.take_kind()
                        else {
                            unreachable!()
                        };
                        arguments.push(self.form(&args[1])?);
                        let setter = match operation {
                            Nominal::Field(index) => Nominal::FieldSet(index),
                            Nominal::NamedGet => Nominal::NamedSet,
                            Nominal::CoreNamedGet => Nominal::CoreNamedSet,
                            _ => unreachable!(),
                        };
                        return Ok(self.nominal(form, setter, arguments));
                    }
                }
            }
            let global = self.assignment_target(&args[0])?;
            let target = self.form(&args[0])?;
            let value = self.form(&args[1])?;
            *self.source_nodes.last_mut().expect("source node fact slot") =
                Some(std::sync::Arc::new(SourceNode::Assign {
                    target: std::sync::Arc::new(target),
                    value: std::sync::Arc::new(value.clone()),
                }));
            let linked = self.core_reference_link(&global);
            // `set!` of a direct-linked var writes its slot too (#360).
            let value = match self.environment.direct_slot(&global)
                .filter(|_| self.environment.direct_linking && !self.privileged && global.namespace() != "suss.core")
            {
                Some(slot) => {
                    let binding = self.fresh_binding(form, value);
                    let write = self.nominal(form, Nominal::DirectLinkSet(slot), vec![self.local(form, binding.id)]);
                    let result = self.local(form, binding.id);
                    let body = self.do_hir(form, vec![write, result]);
                    Hir {
                        source: None,
                        span: form.span.clone(),
                        metadata: vec![],
                        ty: Type::Value,
                        kind: std::sync::Arc::new(Expression::Let { bindings: vec![binding], body: Box::new(body) }),
                    }
                }
                None => value,
            };
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Assign {
                    global,
                    value: Box::new(value),
                    linked,
                }),
            });
        }
        if let Some(ResolvedBinding::BootstrapBinding(global)) = &resolved {
            return self.dynamic_scope(form, args, context, global.name() == "with-redefs");
        }
        if bare && symbol.name == "throw" {
            if args.len() != 1 {
                return Err(fail(
                    form.span.clone(),
                    "throw requires exactly one operand",
                ));
            }
            let exception = self.form(&args[0])?;
            *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                std::sync::Arc::new(SourceNode::Throw(std::sync::Arc::new(exception.clone()))),
            );
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Throw(Box::new(exception))),
            });
        }
        if bare && symbol.name == "try" {
            return self.try_form(form, args, context);
        }
        if bare && symbol.name == "recur" {
            let Some((target, arity)) = self.target else {
                return Err(fail(
                    form.span.clone(),
                    "recur requires an enclosing loop or function",
                ));
            };
            if !tail {
                return Err(fail(form.span.clone(), "recur must be in tail position"));
            }
            if args.len() != arity {
                return Err(fail(
                    form.span.clone(),
                    format!(
                        "recur arity mismatch: expected {arity}, received {}",
                        args.len()
                    ),
                ));
            }
            let arguments = args
                .iter()
                .map(|arg| self.form(arg))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some((_, recurred)) = self
                .method_recurrence
                .iter_mut()
                .rev()
                .find(|(id, _)| *id == target)
            {
                *recurred = true;
            }
            *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                std::sync::Arc::new(SourceNode::Recur(arguments.clone().into())),
            );
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Recur { target, arguments }),
            });
        }
        if bare && symbol.name == "var" {
            if args.len() != 1 { return Err(fail(form.span.clone(), "var requires exactly one symbol")); }
            let Kind::Symbol(target) = &args[0].kind else { return Err(fail(args[0].span.clone(), "var requires a symbol")); };
            let mut resolved = self.environment.resolve(self.phase, target, args[0].span.clone()).map(|binding| binding.global().clone());
            if resolved.is_err() {
                if let Some(owner) = self.environment.native_compilation_owner {
                    self.expander.charge_expansion_work((target.namespace.as_ref().map_or(0, String::len) + target.name.len() + self.environment.current_namespace(self.phase).len()) as u64 * 4 + 1, form.span.clone())?;
                    for global in self.environment.macro_var_candidates(self.phase, target) {
                        self.expander.charge_expansion_work((global.namespace().len() + global.name().len()) as u64 + 1, form.span.clone())?;
                        if let Some(actual_owner) = self.expander.intern_source_macro_var(owner, &global, form.span.clone())? {
                            self.environment.declare_cell(self.phase, global.namespace(), global.name())?;
                            self.environment.record_native_macro_definition(self.phase, global.namespace(), global.name(), actual_owner);
                            resolved = self.environment.resolve(self.phase, &suss_reader::Symbol::namespaced(global.namespace(), global.name()), args[0].span.clone()).map(|binding| binding.global().clone());
                            break;
                        }
                    }
                }
            }
            let global = resolved?;
            return self.binding_var(form, &global, false);
        }
        if bare && symbol.name == "def" {
            if args.len() == 1 && context != super::super::AnalysisContext::Statement
                && self.environment.resolve(self.phase, &suss_reader::Symbol::namespaced("suss.core", "make-binding-var"), form.span.clone()).is_err() {
                return Err(fail(
                    form.span.clone(),
                    "Initializerless def expression results are not certified yet; use a declaration statement",
                ));
            }
            return self.definition(form, args, false);
        }
        if matches!(resolved, Some(ResolvedBinding::BootstrapDefonce(_))) {
            return self.definition(form, args, true);
        }
        if (bare && symbol.name == "fn*")
            || matches!(resolved, Some(ResolvedBinding::BootstrapFn(_)))
        {
            let value = self.function(
                form,
                args,
                matches!(resolved, Some(ResolvedBinding::BootstrapFn(_))),
                name_hint,
            )?;
            return self.attach_function_metadata(form, value);
        }
        let (kind, ty) = match (bare, symbol.name.as_str()) {
            (true, "letfn*") => return self.recursive_functions(form, args, context, tail),
            (true, "do") => {
                let mut body = self.body(args, form.span.clone(), context, tail)?;
                let Expression::Do(children) = &*body.kind else {
                    unreachable!()
                };
                let (statements, result) = if let Some((result, statements)) = children.split_last()
                {
                    (statements.to_vec(), result.clone())
                } else {
                    let nil = Form {
                        kind: Kind::Nil,
                        span: form.span.clone(),
                        metadata: vec![],
                    };
                    (vec![], self.form_in(&nil, context, tail)?)
                };
                *self.source_nodes.last_mut().expect("source node fact slot") =
                    Some(std::sync::Arc::new(SourceNode::Do {
                        statements: statements.into(),
                        result: std::sync::Arc::new(result),
                    }));
                (body.take_kind(), body.ty)
            }
            (true, "if") => {
                if !(2..=3).contains(&args.len()) {
                    return Err(fail(form.span.clone(), "if requires two or three operands"));
                }
                let condition = Box::new(self.form(&args[0])?);
                let consequent = Box::new(self.form_in(&args[1], context, tail)?);
                let alternative = Box::new(if args.len() == 3 {
                    self.form_in(&args[2], context, tail)?
                } else {
                    let nil = Form {
                        kind: Kind::Nil,
                        span: form.span.clone(),
                        metadata: vec![],
                    };
                    self.form_in(&nil, context, tail)?
                });
                let ty = if consequent.ty == alternative.ty {
                    consequent.ty
                } else {
                    Type::Value
                };
                *self.source_nodes.last_mut().expect("source node fact slot") =
                    Some(std::sync::Arc::new(SourceNode::If {
                        condition: std::sync::Arc::new(condition.as_ref().clone()),
                        consequent: std::sync::Arc::new(consequent.as_ref().clone()),
                        alternative: std::sync::Arc::new(alternative.as_ref().clone()),
                    }));
                (
                    Expression::If {
                        condition,
                        consequent,
                        alternative,
                    },
                    ty,
                )
            }
            _ if bare && matches!(symbol.name.as_str(), "let*" | "loop*") => {
                let is_loop = symbol.name == "loop*";
                if args.is_empty() {
                    return Err(fail(form.span.clone(), "let requires a binding vector"));
                }
                let Kind::Vector(entries) = &args[0].kind else {
                    return Err(fail(args[0].span.clone(), "let bindings must be a vector"));
                };
                if entries.len() % 2 != 0 {
                    return Err(fail(args[0].span.clone(), "let binding has no initializer"));
                }
                let outer = self.locals.clone();
                let mut bindings = Vec::new();
                let mut source_bindings = Vec::new();
                for pair in entries.chunks_exact(2) {
                    let Kind::Symbol(name) = &pair[0].kind else {
                        return Err(fail(
                            pair[0].span.clone(),
                            "Binding destructuring is not lowered yet",
                        ));
                    };
                    if name.namespace.is_some() || name.name == "&" {
                        return Err(fail(
                            pair[0].span.clone(),
                            "Binding name must be unqualified",
                        ));
                    }
                    // Only the pending compiler-generated catch alias may share
                    // its physical payload ID. Consume the original declaration
                    // before entering the body; ordinary nested lets stay distinct.
                    let alias = if !is_loop {
                        self.catch_aliases
                            .iter()
                            .position(|(declaration, hidden)| {
                                declaration == &pair[0] && pair[1].kind == hidden.declaration.kind
                            })
                            .map(|index| self.catch_aliases.remove(index).1)
                    } else {
                        None
                    };
                    let value = self.form(&pair[1])?;
                    let id = if let Some(hidden) = &alias {
                        hidden.id
                    } else {
                        let id = BindingId(self.next);
                        self.next += 1;
                        id
                    };
                    self.insert_local(
                        &pair[0],
                        id,
                        if is_loop { Type::Value } else { value.ty },
                        if alias.is_some() {
                            LocalKind::Catch
                        } else if is_loop {
                            LocalKind::Loop
                        } else {
                            LocalKind::Let
                        },
                        Some(value.clone()),
                    );
                    if let Some(hidden) = &alias {
                        std::sync::Arc::make_mut(&mut self.locals)
                            .get_mut(&name.name)
                            .expect("catch alias")
                            .source_role = SourceRole::CatchBinding {
                            hidden: hidden.clone(),
                            access: self.local(&pair[1], hidden.id),
                        };
                    }
                    source_bindings.push(self.locals[&name.name].clone());
                    if alias.is_none() {
                        bindings.push(Binding {
                            id,
                            name: name.name.clone(),
                            metadata: pair[0].metadata.clone(),
                            span: pair[0].span.clone(),
                            value,
                        });
                    }
                }
                let target = LoopId(self.next_loop);
                let outer_target = self.target;
                if is_loop {
                    self.next_loop += 1;
                    self.target = Some((target, bindings.len()));
                }
                // Pinned analyze-let-body explicitly analyzes a synthetic do
                // in this lexical scope. This is its genuine source analysis,
                // not a body reconstructed from the physical Do expression.
                let body = Box::new(self.analyzed_body(
                    &args[1..],
                    form.span.clone(),
                    context.returning(),
                    is_loop || tail,
                )?);
                *self.source_nodes.last_mut().expect("source node fact slot") =
                    Some(std::sync::Arc::new(SourceNode::Bindings {
                        is_loop,
                        is_letfn: false,
                        bindings: source_bindings.into(),
                        body: std::sync::Arc::new(body.as_ref().clone()),
                    }));
                self.target = outer_target;
                self.locals = outer;
                let ty = body.ty;
                (
                    if is_loop {
                        Expression::Loop {
                            target,
                            bindings,
                            body,
                        }
                    } else {
                        Expression::Let { bindings, body }
                    },
                    ty,
                )
            }
            _ => {
                // `reduced?` compiles inline, as its Clojure :inline definition
                // does (#457): an `instance?` site on core's Reduced, so a
                // reduction step tests its result without a call. Another
                // arity stays a call, which raises the arity error.
                let core_var = match &resolved {
                    Some(ResolvedBinding::Cell(global)) if args.len() == 1 => {
                        let var = global.core_var_of_link().unwrap_or_else(|| global.clone());
                        (var.namespace() == "suss.core").then(|| var.name().to_string())
                    }
                    _ => None,
                };
                // So do core's numeric coercions, which are :inline in Clojure
                // too (#448): a raw long or double, with the checks of each
                // one's cast.
                let cast = match core_var.as_deref() {
                    Some("long") => Some(Nominal::LongCast),
                    Some("double" | "unchecked-double") => Some(Nominal::DoubleCast),
                    Some("unchecked-long") => Some(Nominal::UncheckedLongCast),
                    _ => None,
                };
                if core_var.as_deref() == Some("char") {
                    let argument = self.form(&args[0])?;
                    let selector = self.literal_form(form, Literal::Long(16));
                    let unit = Hir { source: None, span: form.span.clone(), metadata: Vec::new(),
                        ty: Bitwise::Cast.result(), kind: std::sync::Arc::new(Expression::Bitwise {
                            operation: Bitwise::Cast, arguments: vec![argument, selector],
                        }) };
                    return Ok(self.nominal(form, Nominal::StringFromUnit, vec![unit]));
                }
                if let Some(cast) = cast {
                    let argument = self.form(&args[0])?;
                    return Ok(self.nominal(form, cast, vec![argument]));
                }
                if core_var.as_deref() == Some("reduced?") {
                    let reduced = Form {
                        kind: Kind::Symbol(suss_reader::Symbol {
                            namespace: Some("suss.core".into()),
                            name: "Reduced".into(),
                        }),
                        span: items[0].span.clone(),
                        metadata: vec![],
                    };
                    let arguments = vec![self.form(&reduced)?, self.form(&args[0])?];
                    return Ok(self.nominal(form, Nominal::Instance, arguments));
                }
                if let Some(ResolvedBinding::Core { export, .. }) = &resolved {
                    // `nil?` and `identical?` compile inline (#356), as their
                    // Clojure :inline definitions do, so a call compiled before
                    // a redefinition of the var keeps the core test. Clojure
                    // inlines no other predicate; `true?`, `number?` and the
                    // like stay live calls. Another arity stays a call, which
                    // raises the arity error.
                    // The shipped core image is direct-linked (#360), so its own
                    // calls of `number?` and `string?` take the core test
                    // inline too, as a static call would (#361).
                    let core_image = self.privileged && self.environment.core_image_links;
                    let predicate = match (*export, args.len()) {
                        ("predicate-nil", 1) => Some(None),
                        ("predicate-identical", 2) => Some(Some(Nominal::Identical)),
                        ("predicate-number", 1) if core_image => Some(Some(Nominal::IsNumber)),
                        ("predicate-string", 1) if core_image => Some(Some(Nominal::IsString)),
                        _ => None,
                    };
                    // aclone is :inline in Clojure, so one array's copy is
                    // the runtime's directly, not a call of its closure (#443).
                    if *export == "array-clone-function" && args.len() == 1 {
                        return Ok(Hir {
                            source: None,
                            span: form.span.clone(),
                            metadata: form.metadata.clone(),
                            ty: Type::Value,
                            kind: std::sync::Arc::new(Expression::Array {
                                operation: ArrayOperation::Clone,
                                arguments: vec![self.form(&args[0])?],
                            }),
                        });
                    }
                    if let Some(predicate) = predicate {
                        let callee = self.form(&items[0])?;
                        let arguments = args
                            .iter()
                            .map(|arg| self.form(arg))
                            .collect::<Result<Vec<_>, _>>()?;
                        *self.source_nodes.last_mut().expect("source node fact slot") =
                            Some(std::sync::Arc::new(SourceNode::Invoke {
                                callee: std::sync::Arc::new(callee),
                                arguments: arguments.clone().into(),
                            }));
                        return Ok(match predicate {
                            Some(operation) => self.nominal(form, operation, arguments),
                            None => Hir {
                                source: None,
                                span: form.span.clone(),
                                metadata: form.metadata.clone(),
                                ty: Type::Bool,
                                kind: std::sync::Arc::new(Expression::NilTest(Box::new(
                                    arguments.into_iter().next().expect("one operand"),
                                ))),
                            },
                        });
                    }
                }
                let Some(ResolvedBinding::Arithmetic { operator, .. }) = resolved else {
                    return self.call(form, items);
                };
                if args.is_empty() && matches!(operator, Arithmetic::Subtract | Arithmetic::Divide)
                {
                    // No inline method exists for this arity. Keep a call,
                    // whose shared arity-error entry runs when invoked, as
                    // in Clojure (including inside a primitive-return fn).
                    return self.call(form, items);
                }
                let callee = self.form(&items[0])?;
                let arguments = args
                    .iter()
                    .map(|arg| self.form(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                *self.source_nodes.last_mut().expect("source node fact slot") =
                    Some(std::sync::Arc::new(SourceNode::Invoke {
                        callee: std::sync::Arc::new(callee),
                        arguments: arguments.clone().into(),
                    }));
                let types = arguments.iter().map(|arg| arg.ty).collect::<Vec<_>>();
                let ty = arithmetic_type(operator, &types, self.coercing_operands()).ok_or_else(|| {
                    let operand = arguments
                        .iter()
                        .find(|arg| matches!(arg.ty, Type::Closure(_)))
                        .unwrap();
                    fail(
                        operand.span.clone(),
                        "Arithmetic object coercions are not lowered yet",
                    )
                })?;
                (
                    Expression::Arithmetic {
                        operator,
                        arguments,
                        coercing: self.coercing_operands(),
                        primitive_overloads: vec![],
                    },
                    ty,
                )
            }
        };
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty,
            kind: std::sync::Arc::new(kind),
        })
    }
}
