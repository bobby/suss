//! Emit the canonical transfer frame and its import and export operations.
use super::*;

impl Plan<'_> {
    pub fn module(&self) -> Vec<u8> {
        use Instruction::*;
        let mut types = runtime_abi::prelude();
        let mut imports = ImportSection::new();
        let helpers = [
            ("binding-get", vec![VALUE], vec![VALUE]),
            ("number-box", vec![ValType::F64], vec![VALUE]),
            ("invoke", vec![VALUE; 2], vec![VALUE]),
            ("language-error-new", vec![VALUE], vec![VALUE]),
            ("string-new", vec![ValType::I32], vec![VALUE]),
            (
                "string-set-unit",
                vec![VALUE, ValType::I32, ValType::I32],
                vec![ValType::I32],
            ),
            ("number-unbox", vec![VALUE], vec![ValType::F64]),
            ("bigint-from-u64", vec![ValType::I64], vec![VALUE]),
            ("bigint-fits-u64", vec![VALUE], vec![ValType::I32]),
            ("bigint-low-long", vec![VALUE], vec![ValType::I64]),
            ("string-length", vec![VALUE], vec![ValType::I32]),
            ("string-unit", vec![VALUE, ValType::I32], vec![ValType::I32]),
        ];
        for (name, params, results) in helpers {
            import(
                &mut types,
                &mut imports,
                "suss.runtime",
                name,
                params,
                results,
            );
        }
        import(
            &mut types,
            &mut imports,
            "suss.memory",
            "cabi_realloc",
            vec![ValType::I32; 4],
            vec![ValType::I32],
        );
        import(
            &mut types,
            &mut imports,
            "suss.memory",
            "release",
            vec![ValType::I32; 2],
            vec![],
        );
        for (name, params) in [
            ("object-array-new", vec![VALUE]),
            ("array-set", vec![VALUE; 3]),
            ("array-get", vec![VALUE; 2]),
            ("packed-array-length", vec![VALUE]),
        ] {
            import(
                &mut types,
                &mut imports,
                "suss.runtime",
                name,
                params,
                vec![VALUE],
            );
        }
        import(
            &mut types,
            &mut imports,
            "suss.async.schema",
            "eval",
            vec![],
            vec![VALUE],
        );
        if let Some(signature) = &self.import_signature {
            import(
                &mut types,
                &mut imports,
                "suss.canonical",
                "call",
                if self.transfer.is_some_and(|op| op.stream) {
                    vec![ValType::I32; 3]
                } else if self.transfer.is_some() {
                    vec![ValType::I32; 2]
                } else {
                    signature.params.iter().copied().map(core).collect()
                },
                vec![ValType::I32],
            );
        }
        let returned = HOST + u32::from(self.import_signature.is_some());
        let closure = returned + 1;
        let new = closure + 1;
        let imported = new + u32::from(self.writer());
        import(
            &mut types,
            &mut imports,
            "suss.canonical",
            "return",
            self.return_params.clone(),
            vec![],
        );
        import(
            &mut types,
            &mut imports,
            "suss.runtime",
            "closure-new",
            vec![
                VALUE,
                ValType::Ref(RefType {
                    nullable: false,
                    heap_type: HeapType::Concrete(runtime_abi::INVOKE),
                }),
                ValType::I32,
                ValType::I32,
            ],
            vec![VALUE],
        );
        if self.writer() {
            import(
                &mut types,
                &mut imports,
                "suss.canonical",
                "new",
                vec![],
                vec![ValType::I64],
            );
        }
        let capture = imported;
        if self.owned_import_result() {
            for (name, results) in [("async-owner-copy-begin", vec![]), ("async-owner-copy-end", vec![VALUE])] {
                import(&mut types, &mut imports, "suss.bindings.runtime", name, vec![], results);
            }
        }
        let imported = imported + 2 * u32::from(self.owned_import_result());
        let shared = self
            .resources
            .as_ref()
            .map(|plan| resources::Shared::wire(&mut types, &mut imports, imported, plan));
        let scope_first = imported + shared.as_ref().map_or(0, |shared| shared.import_count);
        let borrow_scope = self
            .borrowed_export
            .then(|| resources::BorrowFunctions::wire(&mut types, &mut imports, scope_first));
        let context_first = scope_first + if borrow_scope.is_some() { 3 } else { 0 };
        let context_codec = self
            .registry
            .has_error_contexts()
            .then(|| error_contexts::Codec::wire(&mut types, &mut imports, context_first));
        let first = context_first + 6 * u32::from(context_codec.is_some());
        let generic = first + FUNCTIONS;
        let codec = |node, operation| composite::function(generic, node, operation);
        let gather = composite::function(generic, self.registry.nodes.len(), 0);
        let raw_cleanup = gather + self.registry.nodes.len() as u32 * u32::from(shared.is_some());
        let source_cleanup = raw_cleanup
            + self.registry.nodes.len() as u32
                * u32::from(shared.is_some() || context_codec.is_some());
        let result_cleanup =
            source_cleanup + self.registry.nodes.len() as u32 * u32::from(shared.is_some());
        let pinned = self.writer() && context_codec.is_some();
        let pin = source_cleanup;
        let unpin = pin + self.registry.nodes.len() as u32;
        let resource_codec = self
            .resources
            .as_ref()
            .zip(shared.as_ref())
            .map(|(plan, shared)| resources::Codec {
                plan,
                resolve: self.registry.resolve,
                drop_calls: &shared.drop_calls,
                make_function: shared.make,
                make_borrow_function: shared.make_borrow,
                check_function: shared.check,
                state_type: shared.types.state,
                local_borrow_drop: shared.local_borrow_drop,
                async_borrow: self.borrowed_import,
            });
        let tag = signature(&mut types, vec![VALUE], vec![]);
        imports.import(
            "suss.runtime",
            "language-exception",
            EntityType::Tag(TagType {
                kind: TagKind::Exception,
                func_type_idx: tag,
            }),
        );
        imports.import(
            "suss.memory",
            "memory",
            EntityType::Memory(MemoryType {
                minimum: 1,
                maximum: Some(65536),
                memory64: false,
                shared: false,
                page_size_log2: None,
            }),
        );
        for (name, _) in runtime_abi::SENTINEL_EXPORTS {
            imports.import(
                "suss.runtime",
                name,
                EntityType::Global(GlobalType {
                    val_type: runtime_abi::sentinel_type(),
                    mutable: false,
                    shared: false,
                }),
            );
        }
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: VALUE,
                mutable: true,
                shared: false,
            },
            &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
        );
        let mut functions = FunctionSection::new();
        let mut code = CodeSection::new();
        let mut exports = ExportSection::new();
        if let Some(scope) = &borrow_scope {
            scope.export_aliases(&mut exports);
        }
        let declarations = [
            ("initialize", vec![], vec![]),
            ("project-arguments", vec![VALUE], vec![VALUE]),
            ("allocate-arguments", vec![VALUE], vec![ValType::I32]),
            ("call", vec![ValType::I32], vec![ValType::I32]),
            ("read-result", vec![ValType::I32], vec![VALUE]),
            ("release", vec![ValType::I32; 2], vec![]),
            ("lift-parameters", self.export_core_params(), vec![VALUE]),
            ("project-result", vec![VALUE], vec![VALUE]),
            ("return-result", vec![VALUE], vec![]),
        ];
        for (index, (name, params, results)) in declarations.into_iter().enumerate() {
            functions.function(signature(&mut types, params, results));
            exports.export(name, ExportKind::Func, first + index as u32);
        }
        let mut f = Function::new([]);
        if self.needs_schema() {
            emit(
                &mut f,
                &[
                    GlobalGet(ROOT),
                    RefIsNull,
                    If(BlockType::Empty),
                    Call(SCHEMA),
                    GlobalSet(ROOT),
                    End,
                ],
            );
        }
        f.instruction(&End);
        code.function(&f);

        let mut f = Function::new([(self.import_params.len() as u32 + 1, VALUE)]);
        f.instruction(&Call(first));
        emit(
            &mut f,
            &[
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                ArrayLen,
                I32Const(self.import_params.len() as i32),
                I32Ne,
                If(BlockType::Empty),
            ],
        );
        super::super::boundary_error_message(
            &mut f,
            self.import_params.len() as u32 + 1,
            "Async import requires its declared argument count",
        );
        f.instruction(&End);
        for (index, node) in self.import_params.iter().enumerate() {
            let local = index as u32 + 1;
            emit(
                &mut f,
                &[
                    LocalGet(0),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(index as i32),
                    ArrayGet(runtime_abi::ARGS),
                    LocalSet(local),
                ],
            );
            if let Some(transfer) = self.transfer.filter(|op| index == 0 && !op.writer && op.previous) {
                let codec = resource_codec.as_ref().expect("readable owner codec");
                let ordinal = codec
                    .plan
                    .owned_ordinal(codec.resolve, transfer.id)
                    .unwrap();
                emit(
                    &mut f,
                    &[
                        LocalGet(local),
                        I32Const(-1),
                        I32Const(1),
                        Call(codec.check_function),
                        StructGet {
                            struct_type_index: codec.state_type,
                            field_index: resources::TYPE,
                        },
                        I32Const(ordinal as i32),
                        I32Ne,
                        If(BlockType::Empty),
                        RefNull(HeapType::Abstract {
                            shared: false,
                            ty: AbstractHeapType::Eq,
                        }),
                        Return,
                        End,
                    ],
                );
            }
            if self.reading_stream() && index == 1 {
                composite::schema_call(&mut f, ROOT, self.registry.nodes.len(), false, local);
            } else if self.writer() && self.project_writer(&mut f, index, local) {
                // Selector or unit placeholder already on the stack.
            } else if self.projection(*node) {
                composite::schema_call(&mut f, ROOT, *node, true, local);
            } else {
                f.instruction(&LocalGet(local));
            }
            emit(
                &mut f,
                &[LocalTee(local), Call(codec(*node, composite::VALIDATE))],
            );
        }
        if shared.is_some() {
            let queue = self.import_params.len() as u32 + 1;
            emit(
                &mut f,
                &[
                    runtime_abi::sentinel_value(runtime_abi::NIL),
                    LocalSet(queue),
                ],
            );
            for (index, node) in self.import_params.iter().enumerate() {
                emit(
                    &mut f,
                    &[
                        LocalGet(index as u32 + 1),
                        LocalGet(queue),
                        Call(gather + *node as u32),
                        LocalSet(queue),
                    ],
                );
            }
        }
        for index in 0..self.import_params.len() {
            f.instruction(&LocalGet(index as u32 + 1));
        }
        if shared.is_some() {
            f.instruction(&LocalGet(self.import_params.len() as u32 + 1));
        }
        emit(
            &mut f,
            &[
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: self.import_params.len() as u32 + u32::from(shared.is_some()),
                },
                End,
            ],
        );
        code.function(&f);

        if let Some(import_frame) = &self.import_frame {
            let mut f = Function::new([(1, ValType::I32)]);
            allocate(&mut f, import_frame.size, import_frame.align, 1);
            if let Some(offset) = import_frame.copied_offset {
                pointer(&mut f, 1, offset);
                emit(
                    &mut f,
                    &[
                        I32Const(0),
                        I32Store(MemArg {
                            offset: 0,
                            align: 2,
                            memory_index: 0,
                        }),
                    ],
                );
            }
            for (index, node) in self.import_params.iter().enumerate() {
                emit(
                    &mut f,
                    &[
                        LocalGet(0),
                        RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                        I32Const(index as i32),
                        ArrayGet(runtime_abi::ARGS),
                    ],
                );
                pointer(&mut f, 1, import_frame.parameters.offset(index));
                f.instruction(&Call(codec(*node, composite::WRITE)));
            }
            if let Some(shared) = &shared {
                // Serialization is complete. The carrier checks every reservation
                // again, then commits the entire move queue before canonical call.
                emit(
                    &mut f,
                    &[
                        LocalGet(0),
                        RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                        I32Const(self.import_params.len() as i32),
                        ArrayGet(runtime_abi::ARGS),
                    ],
                );
                if self.borrowed_import {
                    // Reserve loans before handoff; the journal retains the
                    // projected arguments until canonical subtask retirement.
                    f.instruction(&Call(shared.acquire_borrows));
                    emit(
                        &mut f,
                        &[
                            LocalGet(0),
                            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                            I32Const(self.import_params.len() as i32),
                            ArrayGet(runtime_abi::ARGS),
                        ],
                    );
                }
                f.instruction(&Call(shared.commit));
            }
            if pinned {
                self.visit_arguments(&mut f, 0, pin);
            }
            emit(&mut f, &[LocalGet(1), End]);
            code.function(&f);

            if self.writer() {
                self.start_write(&mut code, new);
            } else if self.reading_stream() {
                self.start_read(&mut code);
            } else {
                let mut f = Function::new([]);
                if self
                    .import_signature
                    .as_ref()
                    .expect("import frame has signature")
                    .indirect_params
                {
                    f.instruction(&LocalGet(0));
                } else {
                    for (index, node) in self.import_params.iter().enumerate() {
                        pointer(&mut f, 0, import_frame.parameters.offset(index));
                        f.instruction(&Call(codec(*node, composite::LOAD_FLAT)));
                    }
                }
                if self.import_result.is_some() {
                    pointer(&mut f, 0, import_frame.result_offset);
                } else if self.transfer.is_some() {
                    // A unit future still takes a pointer. No memory is accessed.
                    f.instruction(&I32Const(0));
                }
                emit(&mut f, &[Call(HOST), End]);
                code.function(&f);
            }
            let mut f = Function::new(if import_frame.copied_offset.is_some() {
                vec![(1, VALUE)]
            } else {
                vec![]
            });
            if let Some(node) = self.import_result {
                if self.owned_import_result() {
                    f.instruction(&Call(capture));
                }
                pointer(&mut f, 0, import_frame.result_offset);
                f.instruction(&Call(codec(node, composite::COPY)));
                if let Some(offset) = import_frame.copied_offset.filter(|_| !self.writer()) {
                    f.instruction(&LocalSet(1));
                    pointer(&mut f, 0, offset);
                    emit(
                        &mut f,
                        &[
                            I32Const(1),
                            I32Store(MemArg {
                                offset: 0,
                                align: 2,
                                memory_index: 0,
                            }),
                            LocalGet(1),
                        ],
                    );
                    // Plain context futures retain ordinary shared Ready values.
                    // Only owning-resource results install the single-claim lease.
                    if self.owned_import_result() {
                        emit(
                            &mut f,
                            &[
                                LocalGet(1),
                                RefFunc(result_cleanup),
                                I32Const(0),
                                I32Const(0),
                                Call(closure),
                                Call(capture + 1),
                                ArrayNewFixed {
                                    array_type_index: runtime_abi::ARGS,
                                    array_size: 3,
                                },
                            ],
                        );
                    }
                }
            } else {
                f.instruction(&runtime_abi::sentinel_value(runtime_abi::NIL));
            }
            f.instruction(&End);
            code.function(&f);

            let mut f = Function::new([(u32::from(self.writing_stream()), ValType::I32)]);
            if self.writing_stream() {
                self.release_chunk(&mut f, raw_cleanup);
            } else if self.writer() {
                self.release_write(&mut f, raw_cleanup);
            } else if let Some(node) = self.import_result {
                emit(
                    &mut f,
                    &[LocalGet(1), I32Const(2), I32Eq, If(BlockType::Empty)],
                );
                if let Some(offset) = import_frame.copied_offset {
                    pointer(&mut f, 0, offset);
                    emit(
                        &mut f,
                        &[
                            I32Load(MemArg {
                                offset: 0,
                                align: 2,
                                memory_index: 0,
                            }),
                            I32Eqz,
                            If(BlockType::Empty),
                        ],
                    );
                    pointer(&mut f, 0, import_frame.result_offset);
                    f.instruction(&Call(raw_cleanup + node as u32));
                    pointer(&mut f, 0, offset);
                    emit(
                        &mut f,
                        &[
                            I32Const(2),
                            I32Store(MemArg {
                                offset: 0,
                                align: 2,
                                memory_index: 0,
                            }),
                            End,
                        ],
                    );
                }
                pointer(&mut f, 0, import_frame.result_offset);
                f.instruction(&Call(codec(node, composite::FREE)));
                f.instruction(&End);
            }
            for (index, node) in self.import_params.iter().enumerate() {
                pointer(&mut f, 0, import_frame.parameters.offset(index));
                f.instruction(&Call(codec(*node, composite::FREE)));
            }
            release(&mut f, 0, import_frame.size);
            f.instruction(&End);

            code.function(&f);
        } else {
            // Preserve private codec function indices without fabricating a
            // host call or frame. Import-only operations cannot execute here.
            for _ in 0..4 {
                let mut f = Function::new([]);
                emit(&mut f, &[Unreachable, End]);
                code.function(&f);
            }
        }

        let count = self.export_core_params().len() as u32;
        let mut f = Function::new([(1, ValType::I32), (1, VALUE)]);
        if self.export_signature.indirect_params {
            emit(&mut f, &[LocalGet(0), LocalSet(count)]);
        } else {
            allocate(
                &mut f,
                self.export_frame.size,
                self.export_frame.align,
                count,
            );
            let mut argument = 0;
            for (index, node) in self.export_params.iter().enumerate() {
                for _ in &self.registry.nodes[*node].flat {
                    f.instruction(&LocalGet(argument));
                    argument += 1;
                }
                pointer(&mut f, count, self.export_frame.parameters.offset(index));
                f.instruction(&Call(codec(*node, composite::STORE_FLAT)));
            }
        }
        emit(
            &mut f,
            &[
                I32Const(self.export_params.len() as i32),
                ArrayNewDefault(runtime_abi::ARGS),
                LocalSet(count + 1),
            ],
        );
        for (index, node) in self.export_params.iter().enumerate() {
            emit(
                &mut f,
                &[
                    LocalGet(count + 1),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(index as i32),
                ],
            );
            pointer(&mut f, count, self.export_frame.parameters.offset(index));
            emit(
                &mut f,
                &[
                    Call(codec(*node, composite::COPY)),
                    ArraySet(runtime_abi::ARGS),
                ],
            );
        }
        for (index, node) in self.export_params.iter().enumerate() {
            pointer(&mut f, count, self.export_frame.parameters.offset(index));
            f.instruction(&Call(codec(*node, composite::FREE)));
        }
        release(&mut f, count, self.export_frame.size);
        emit(&mut f, &[LocalGet(count + 1), End]);
        code.function(&f);

        let export_owned = self
            .export_result
            .is_some_and(|node| self.registry.contains_owned(node));
        let mut f = Function::new([(1, VALUE)]);
        if let Some(node) = self.export_result {
            if self.projection(node) {
                composite::schema_call(&mut f, ROOT, node, true, 0);
            } else {
                f.instruction(&LocalGet(0));
            }
            emit(
                &mut f,
                &[
                    LocalTee(1),
                    Call(codec(node, composite::VALIDATE)),
                    LocalGet(1),
                ],
            );
            if export_owned {
                emit(
                    &mut f,
                    &[
                        LocalGet(1),
                        runtime_abi::sentinel_value(runtime_abi::NIL),
                        Call(gather + node as u32),
                        ArrayNewFixed {
                            array_type_index: runtime_abi::ARGS,
                            array_size: 2,
                        },
                    ],
                );
            }
        } else {
            f.instruction(&runtime_abi::sentinel_value(runtime_abi::NIL));
        }
        f.instruction(&End);
        code.function(&f);

        let mut f = Function::new([(1, ValType::I32)]);
        if let Some(node) = self.export_result {
            let layout = &self.registry.nodes[node];
            allocate(&mut f, layout.size, layout.align, 1);
            f.instruction(&LocalGet(0));
            if export_owned {
                emit(
                    &mut f,
                    &[
                        RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                        I32Const(0),
                        ArrayGet(runtime_abi::ARGS),
                    ],
                );
            }
            emit(&mut f, &[LocalGet(1), Call(codec(node, composite::WRITE))]);
            if export_owned {
                emit(
                    &mut f,
                    &[
                        LocalGet(0),
                        RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                        I32Const(1),
                        ArrayGet(runtime_abi::ARGS),
                        Call(shared.as_ref().unwrap().commit),
                    ],
                );
            }
            f.instruction(&LocalGet(1));
            if !self.return_indirect {
                f.instruction(&Call(codec(node, composite::LOAD_FLAT)));
            }
            emit(
                &mut f,
                &[
                    Call(returned),
                    LocalGet(1),
                    Call(codec(node, composite::FREE)),
                ],
            );
            release(&mut f, 1, layout.size);
        } else {
            f.instruction(&Call(returned));
        }
        f.instruction(&End);
        code.function(&f);

        self.registry.emit(
            &mut types,
            &mut functions,
            &mut code,
            generic,
            ROOT,
            0,
            resource_codec.as_ref(),
            context_codec.as_ref(),
        );
        if let Some(shared) = &shared {
            self.registry.emit_resource_arguments(
                &mut functions,
                &mut code,
                shared.types.gather,
                gather,
                shared.reserve,
                resource_codec.as_ref().unwrap(),
            );
        }
        if shared.is_some() || context_codec.is_some() {
            let ty = shared
                .as_ref()
                .map(|s| s.types.drop)
                .unwrap_or_else(|| signature(&mut types, vec![ValType::I32], vec![]));
            self.registry.emit_result_cleanup(
                &mut functions,
                &mut code,
                ty,
                raw_cleanup,
                resource_codec.as_ref(),
                context_codec
                    .as_ref()
                    .filter(|_| !self.writer())
                    .map(|c| c.discard),
            );
        }
        if let Some(shared) = &shared {
            if pinned {
                let context = context_codec.unwrap();
                for (base, action) in [(pin, context.pin), (unpin, context.unpin)] {
                    self.registry.emit_source_visit(
                        &mut functions,
                        &mut code,
                        shared.types.close,
                        base,
                        None,
                        Some(action),
                    );
                }
            } else {
                self.registry.emit_source_visit(
                    &mut functions,
                    &mut code,
                    shared.types.close,
                    source_cleanup,
                    Some(shared.close),
                    context_codec.as_ref().map(|c| c.close),
                );
            }
            if let Some(node) = self.import_result.filter(|_| self.owned_import_result()) {
                functions.function(runtime_abi::INVOKE);
                let mut f = Function::new([]);
                if self.projection(node) {
                    composite::schema_call(&mut f, ROOT, node, true, 0);
                } else {
                    f.instruction(&LocalGet(0));
                }
                emit(
                    &mut f,
                    &[
                        Call(source_cleanup + node as u32),
                        runtime_abi::sentinel_value(runtime_abi::NIL),
                        End,
                    ],
                );
                code.function(&f);
            }
        }
        if self.reading_stream() {
            self.read_receipt(&mut types,&mut functions,&mut code,&mut exports,first,shared.as_ref().unwrap());
        }
        if self.writer() {
            self.writer_exports(
                &mut types,
                &mut functions,
                &mut code,
                &mut exports,
                first,
                shared.as_ref().unwrap(),
                pinned.then_some(unpin),
            );
        }
        if self.borrowed_import {
            let shared = shared.as_ref().expect("borrowed imports have a carrier");
            let function = first + functions.len();
            functions.function(signature(&mut types, vec![VALUE], vec![]));
            exports.export("release-borrows", ExportKind::Func, function);
            let mut f = Function::new([]);
            emit(
                &mut f,
                &[
                    LocalGet(0),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
                    I32Const(self.import_params.len() as i32),
                    ArrayGet(runtime_abi::ARGS),
                    Call(shared.release_borrows),
                    End,
                ],
            );
            code.function(&f);
        }
        let mut elements = ElementSection::new();
        if let Some(shared) = &shared {
            elements.declared(Elements::Functions(std::borrow::Cow::Borrowed(
                &shared.drop_calls,
            )));
            if let Some(drop) = shared.local_borrow_drop {
                elements.declared(Elements::Functions(std::borrow::Cow::Borrowed(&[drop])));
            }
            if self.owned_import_result() {
                elements.declared(Elements::Functions(std::borrow::Cow::Borrowed(&[
                    result_cleanup,
                ])));
            }
        }
        let mut module = Module::new();
        module
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(&globals)
            .section(&exports);
        if !elements.is_empty() {
            module.section(&elements);
        }
        module.section(&code);
        module.finish()
    }
}
