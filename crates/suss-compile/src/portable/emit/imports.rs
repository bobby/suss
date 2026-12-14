use super::*;

pub(super) struct Imports {
    pub names: BTreeSet<&'static str>,
    pub globals: BTreeSet<crate::portable::resolve::Global>,
    pub rest_site_used: bool,
    pub throws: bool,
    pub descriptor_call_guard: bool,
}

pub(super) fn collect(ir: &IrFunction, bodies: &[&ClosureBody], futures: &[&FutureBody]) -> Imports {
    let all_functions = std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function));
    let mut names = BTreeSet::new();
    for body in bodies {
        if let Some(signature) = &body.primitive {
            for kind in &signature.parameters {
                match kind {
                    crate::portable::primitive::Kind::Long => { names.insert("number-cast-long"); },
                    crate::portable::primitive::Kind::Double => { names.insert("number-cast-double"); },
                    _ => {},
                }
            }
        }
    }
    // Whether a variadic fn here builds a rest seq (#466).
    let mut rest_site_used = false;
    let mut throws = !futures.is_empty();
    let mut descriptor_call_guard = false;
    if !futures.is_empty() { names.extend(r#async::IMPORTS.iter().copied()); }
    if futures.iter().any(|body| !body.continuation.backedges.is_empty()) { names.insert("async-task-yield"); }
    let mut globals = BTreeSet::new();
    for function in all_functions {
        for block in &function.blocks {
            throws |= matches!(&block.terminator, Terminator::Throw(_));
            for inst in &block.instructions {
                // A hinted array access throws for a wrong hint (#389).
                throws |= matches!(inst.operation, Operation::Nominal { operation: Nominal::PackedGet(_) | Nominal::PackedSet(_) | Nominal::CheckNumericCallee | Nominal::NumCheck, .. });
                match &inst.operation {
                    Operation::Await { .. } | Operation::MakeFuture { .. } => {}
                    Operation::DynamicScope {
                        roots, globals: targets, ..
                    } | Operation::AsyncDynamicEnter { roots, globals: targets, .. } => {
                        names.insert(if *roots { "root-redefs-invoke" } else { "dynamic-invoke" });
                        names.insert(if *roots { "root-redefs-push" } else { "dynamic-push" });
                        globals.extend(targets.iter().cloned());
                    }
                    Operation::Try { .. } => {
                        names.insert("try-invoke");
                    }
                    Operation::Literal(Literal::Number(_) | Literal::ObjectNumber(_)) => {
                        names.insert("number-box");
                    }
                    Operation::Literal(Literal::Ratio { .. }) => { names.insert("bigint-new"); names.insert("ratio-literal"); }
                    Operation::Literal(Literal::Decimal { .. }) => { names.insert("bigint-new"); names.insert("decimal-literal"); }
                    Operation::Literal(Literal::String(_)) => {}
                    Operation::Literal(Literal::BigInt { big_integer, .. }) => { names.insert("bigint-new"); if *big_integer { names.insert("integer-biginteger"); } }
                    Operation::GlobalCell(global) => {
                        globals.insert(global.clone());
                    }
                    Operation::GlobalRead(global) => {
                        globals.insert(global.clone());
                        names.insert("binding-read");
                    }
                    Operation::GlobalBound(global) => {
                        globals.insert(global.clone());
                        names.insert("binding-bound");
                    }
                    Operation::GlobalWrite { global, .. } => {
                        globals.insert(global.clone());
                        names.insert("binding-set");
                    }
                    Operation::MakeGeneralClosure { body, .. } => {
                        names.extend(["closure-source-name-initialize", "arity-throw"]);
                        names.extend(["apply-join", "apply-bounded-length", "apply-first", "apply-next", "apply-fixed-arguments"]);
                        names.extend(runtime_abi::ARITY_ERROR_EXPORTS);
                        if let Some(factory) = &body.rest_class {
                            globals.insert(factory.clone());
                            names.extend(["binding-get", "invoke", "object-array-new", "constructor-descriptor", "source-constructor-plan", "source-construct-from-plan",
                                "construct-site-admit", "owned-descriptor-prototype"]);
                            rest_site_used = true;
                        }
                    }
                    Operation::MakeClosure { .. } => {
                        names.extend(["closure-source-name-initialize", "arity-throw"]);
                        names.extend(["apply-join", "apply-fixed-arguments"]);
                        names.extend(runtime_abi::ARITY_ERROR_EXPORTS);
                    }
                    Operation::Call { operands, primitive } => {
                        match runtime_abi::CALL_EXPORTS.get(operands.len() - 1) {
                            Some(name) => { names.insert(name); }
                            None => { names.insert("call-spread"); }
                        }
                        if let Some(signature) = primitive.as_ref().and_then(|shape| shape.fixed(operands.len() - 1)) {
                            for kind in &signature.parameters {
                                match kind {
                                    crate::portable::primitive::Kind::Long => { names.insert("number-cast-long"); },
                                    crate::portable::primitive::Kind::Double => { names.insert("number-cast-double"); },
                                    _ => {},
                                }
                            }
                        }
                    },
                    Operation::Bitwise { operation, .. } => {
                        names.insert(operation.export());
                        if let Some(raw) = operation.raw_export() { names.insert(raw); }
                        if matches!(operation, crate::portable::hir::Bitwise::Cast | crate::portable::hir::Bitwise::Int | crate::portable::hir::Bitwise::IntPrimitive | crate::portable::hir::Bitwise::IntFloat) {
                            names.extend(runtime_abi::CAST_RAW_EXPORTS);
                        }
                    }
                    Operation::Comparison { operation, .. } => {
                        names.insert(operation.export());
                    }
                    Operation::Array { operation: ArrayOperation::Get, arguments } if arguments.len() == 2 => {
                        names.insert("array-get");
                        names.insert("packed-array-get-2");
                    }
                    Operation::Array { operation: ArrayOperation::Set, arguments } if arguments.len() == 3 => {
                        names.insert("array-set");
                        names.insert("packed-array-set-3");
                    }
                    Operation::Array { operation, .. } => {
                        names.insert(operation.export());
                    }
                    Operation::Nominal { operation, arguments } => match operation {
                        Nominal::IsNumber | Nominal::IsRatio | Nominal::IsDecimal | Nominal::IsMathContext | Nominal::IsBigInt | Nominal::IsBigInteger | Nominal::IsString | Nominal::Array => {}
                        Nominal::DecimalNew => { names.insert("decimal-from-integer"); }
                        Nominal::DecimalCoerce => { names.insert("decimal-coerce"); }
                        Nominal::IsKeyword => { names.insert("keyword-test"); }
                        Nominal::DirectLinkDefine(_) | Nominal::DirectLinkRead(_) | Nominal::DirectLinkSet(_)
                        | Nominal::KeywordCacheGet(_) | Nominal::KeywordCacheSet(_) | Nominal::KeywordCacheEmpty(_) => {}
                        Nominal::KeywordIntern => { names.insert("keyword-intern"); }
                        Nominal::CoerceString => { names.insert("coerce-string"); }
                        Nominal::DecimalContextNew => { names.insert("decimal-context-new"); }
                        Nominal::DecimalContextGetter => { names.insert("decimal-context-getter-install"); }
                        Nominal::ObjectCoerceString => { names.insert("object-coerce-string"); }
                        Nominal::ConcatString => { names.insert("string-concat"); }
                        Nominal::JoinStrings => { names.insert("string-join"); }
                        Nominal::StringAppendLong => { names.insert("string-append-long"); }
                        Nominal::StringHash => { names.insert("string-hash"); }
                        Nominal::VectorNth => { names.insert("vector-nth"); }
                        Nominal::ScalarVectorGuard => { names.insert("scalar-vector-guard"); }
                        Nominal::ScalarMapEntryGuard => { names.insert("scalar-map-entry-guard"); }
                        Nominal::MapEntryType => { names.insert("map-entry-type-register"); }
                        Nominal::ObjectArrayCopy(backward) => {
                            names.insert(if *backward { "object-array-copy-backward" } else { "object-array-copy-forward" });
                        }
                        Nominal::ArrayMapGet | Nominal::MapContains | Nominal::MapGetOr => { names.insert("map-lookup"); }
                        Nominal::MapAssoc => { names.insert("map-assoc"); }
                        Nominal::HashMapTypes => { names.insert("hash-map-type-register"); }
                        Nominal::ChunkTypes => { names.insert("chunk-types-register"); }
                        Nominal::ChunkLongSum => { names.insert("chunk-long-sum"); }
                        Nominal::TransientVectorTypes => { names.insert("transient-vector-types-register"); }
                        Nominal::TransientVectorAppend => { names.insert("transient-vector-append"); }
                        Nominal::TransientMapTypes => { names.insert("transient-map-types-register"); }
                        Nominal::TransientMapAssoc => { names.insert("transient-map-assoc"); }
                        Nominal::TransientMapConj => { names.insert("transient-map-conj"); }
                        Nominal::ChunkNth => { names.insert("chunk-nth"); }
                        Nominal::ChunkAppend => { names.insert("chunk-buffer-append"); }
                        Nominal::ChunkArray => { names.insert("chunk-array"); }
                        Nominal::ChunkOffset => { names.insert("chunk-offset"); }
                        Nominal::ChunkSeq => { names.insert("chunk-seq"); }
                        Nominal::LongCast => { names.insert("number-cast-long"); }
                        Nominal::ChunkIndexAdd => {},
                        Nominal::UncheckedLongCast => { names.insert("number-cast-unchecked-long"); }
                        Nominal::DoubleCast => { names.insert("number-cast-double"); }
                        Nominal::BoxDoubleObject => {},
                        Nominal::NumCheck => { names.insert("number-test"); names.insert("language-error-new"); },
                        Nominal::PackedGet(kind) => {
                            if *kind == 6 { names.insert("native-value-kind"); }
                            names.insert("packed-array-get-2");
                            names.insert("language-error-new");
                        }
                        Nominal::PackedSet(kind) => {
                            if *kind == 6 { names.insert("native-value-kind"); }
                            names.insert("packed-array-set-3");
                            names.insert("language-error-new");
                        }
                        Nominal::ValueAdd => { names.insert("value-add"); }
                        Nominal::IsBoolean | Nominal::IsUndefined => {}
                        Nominal::Identical => { names.insert("identical-value"); names.insert("native-identical-test"); }
                        Nominal::AllSmallIntegers | Nominal::IsLongValue | Nominal::IsObject | Nominal::IsDescriptor | Nominal::SameReference => {}
                        Nominal::NumberHash => { names.insert("number-hash"); }
                        Nominal::StringIndexOf => { names.insert("string-index-of"); }
                        Nominal::StringSlice => { names.insert("string-slice"); }
                        Nominal::StringFromUnit => { names.insert("string-from-unit"); }
                        Nominal::BindingDefined => { names.insert("binding-defined"); }
                        Nominal::BindingGetter => { names.insert("binding-getter"); }
                        Nominal::BindingGetterMacro => { names.insert("binding-getter-macro?"); }
                        Nominal::BindingGetterMacroSet => { names.insert("binding-getter-macro-set!"); }
                        Nominal::VarMetadataDefine { .. } => { names.insert("var-metadata-define"); }
                        Nominal::BindingSnapshot => { names.insert("binding-snapshot"); }
                        Nominal::BindingRootSet => { names.insert("binding-root-set"); }
                        Nominal::BindingRootDefine => { names.insert("binding-root-define"); }
                        Nominal::LanguageError => { names.insert("language-error-new"); }
                        Nominal::IsLanguageError => { names.insert("language-error-is"); }
                        Nominal::NativeObjectFactory => { names.insert("native-object-factory-function"); }
                        Nominal::IsNativeObject => { names.insert("native-object?"); }
                        Nominal::FixedArityFn => { names.insert("fn-fixed-arity?"); }
                        Nominal::ApplySequenceOps => { names.insert("apply-sequence-ops"); }
                        Nominal::ListFunction => { names.insert("list-function"); }
                        Nominal::ApplyCallee => { names.insert("apply-callee"); }
                        Nominal::ApplySpread => { names.insert("apply"); }
                        Nominal::ApplyToSeq => { names.insert("apply-to-seq"); }
                        Nominal::ApplyFixed => { names.insert("apply-fixed"); }
                        Nominal::IsTypeConstructor => { names.insert("class-value-is"); }
                        Nominal::ValueConstructor => { names.insert("value-constructor"); }
                        Nominal::NumericClass(_) => { names.insert("numeric-class-value"); }
                        Nominal::CheckNumericCallee => { descriptor_call_guard = true; }
                        Nominal::TypeName => { names.insert("class-value-name"); }
                        Nominal::DisplayLeaf => { names.insert("value-display-text"); }
                        Nominal::SourceFunctionName => { names.insert("closure-source-name"); }
                        Nominal::NativeObjectDefaultPrototype => { names.insert("native-object-default-prototype"); }
                        Nominal::CurrentThis => { names.insert("current-this"); }
                        Nominal::NativeObjectGet => { names.insert("native-object-property-get"); }
                        Nominal::NativeObjectSet => { names.insert("native-object-property-set"); }
                        Nominal::NativeObjectStrictSet => { names.insert("native-object-property-set-strict"); }
                        Nominal::ObjectSet => {
                            names.insert("object-method-set");
                        }
                        Nominal::ObjectInvoke if arguments.len() - 2 < runtime_abi::MAX_FIXED as usize => {
                            names.insert(object_method_invoke_name(arguments.len() - 2));
                        }
                        Nominal::ObjectInvoke => {
                            names.insert("object-method-invoke");
                        }
                        Nominal::CallableGet => {
                            names.insert("builtin-internal-get-guard");
                            names.insert("user-field-get-guard");
                            names.insert("callable-property-get");
                        }
                        Nominal::NamedGet => {
                            names.insert("builtin-internal-get-guard");
                            names.insert("user-field-get-guard");
                            names.insert("named-property-get");
                        }
                        Nominal::NamedSet => {
                            names.insert("builtin-internal-set-guard");
                            names.insert("user-field-set-guard");
                            names.insert("named-property-set");
                        }
                        Nominal::CoreNamedGet => {
                            names.insert("named-property-get");
                        }
                        Nominal::CoreNamedSet => {
                            names.insert("named-property-set");
                        }
                        Nominal::IsClosure => {}
                        Nominal::BindCallable => {
                            names.insert("callable-bind");
                        }
                        Nominal::CallableKeyRegister => {
                            names.insert("callable-key-register");
                        }
                        Nominal::LiveDispatcher => {
                            names.insert("protocol-live-dispatcher-new");
                        }
                        Nominal::IFnLiveDispatcher => {
                            names.insert("ifn-live-dispatcher-new");
                        }
                        Nominal::NativeMarker(_) => {
                            names.insert("protocol-native-marker-set");
                        }
                        Nominal::NativeSet(_) => {
                            names.insert("protocol-native-method-set");
                        }
                        Nominal::Descriptor(_) => {
                            names.insert("descriptor-new");
                        }
                        Nominal::CoreDescriptor => {
                            names.insert("descriptor-new-core");
                        }
                        Nominal::CoreStaticsDescriptor => {
                            names.insert("descriptor-new-core-statics");
                        }
                        Nominal::CoreClosedDescriptor => {
                            names.insert("descriptor-new-core-closed");
                        }
                        Nominal::CoreConstructibleDescriptor => {
                            names.insert("descriptor-new-core-constructible");
                        }
                        Nominal::BuiltinClassGuard => {
                            names.insert("builtin-extension-guard");
                        }
                        Nominal::BuiltinConstructGuard => {
                            names.insert("builtin-construct-guard");
                        }
                        Nominal::Protocol => {
                            names.insert("protocol-value-new");
                        }
                        Nominal::Class => {
                            names.insert("class-value-new");
                        }
                        Nominal::Construct => {
                            names.insert("constructor-descriptor");
                            names.insert("source-constructor-plan");
                            names.insert("source-construct-from-plan");
                            names.insert("construct-site-admit");
                            names.insert("owned-descriptor-prototype");
                        }
                        Nominal::SameNominalType => {
                            names.insert("object-same-descriptor");
                        }
                        Nominal::Instance => {
                            names.insert("instance-site-test");
                        }
                        Nominal::Field(_) => {
                            names.insert("object-field-get");
                        }
                        Nominal::FieldSet(_) => {
                            names.insert("object-field-set");
                        }
                        Nominal::Key(_) => {
                            names.insert("protocol-key");
                        }
                        Nominal::ObjectDescriptor => {
                            names.insert("object-descriptor");
                        }
                        Nominal::MethodGet => {
                            names.insert("protocol-class-method-get");
                        }
                        Nominal::NativeMethodGet => {
                            names.insert("protocol-native-kind");
                            names.insert("protocol-native-method");
                        }
                        Nominal::Dispatcher => {
                            names.insert("protocol-dispatcher-new");
                        }
                        Nominal::Marker => {
                            names.insert("constructor-descriptor");
                            names.insert("protocol-marker-set");
                        }
                        Nominal::Set => {
                            names.insert("constructor-descriptor");
                            names.insert("protocol-method-set");
                        }
                        Nominal::NativeSatisfies => {
                            names.insert("protocol-native-satisfies");
                        }
                        Nominal::Satisfies => {
                            names.insert("protocol-marker-satisfies");
                        }
                    },
                    Operation::Arithmetic {
                        operator,
                        arguments,
                        coercing,
                        primitive_overload,
                    } => {
                        names.insert(arithmetic_name(*operator, arguments, *coercing, *primitive_overload, function));
                    }
                    _ => {}
                }
            }
        }
    }
    Imports { names, globals, rest_site_used, throws, descriptor_call_guard }
}
