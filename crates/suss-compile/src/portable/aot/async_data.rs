//! Owned ordinary-data transfers for the canonical asynchronous journal.
//! The source projection and recursive codecs are shared with synchronous AOT.
use super::{
    Diagnostic, HELPERS, Resolve, VALUE, composite, error, error_contexts, parameters, resources,
};
use crate::runtime_abi;
use wasm_encoder::*;
use wit_parser::{
    FunctionKind,
    abi::{AbiVariant, WasmSignature, WasmType},
};

pub(crate) const RESOURCE_MODULE: &str = resources::SHARED_MODULE;
const SCHEMA: u32 = 18;
const HOST: u32 = 19;
const FUNCTIONS: u32 = 9;
const ROOT: u32 = runtime_abi::SENTINEL_EXPORTS.len() as u32;

struct Frame {
    parameters: parameters::Layout,
    result_offset: u32,
    copied_offset: Option<u32>,
    size: u32,
    align: u32,
}
fn aligned(value: u32, align: u32) -> Result<u32, Diagnostic> {
    value
        .checked_add(align - 1)
        .map(|v| v & !(align - 1))
        .ok_or_else(|| error("Async transfer exceeds memory32"))
}
impl Frame {
    fn new(
        registry: &composite::Registry,
        function: &wit_parser::Function,
        result: bool,
    ) -> Result<Self, Diagnostic> {
        let parameters = parameters::Layout::new(registry.resolve, function)?;
        let mut align = function
            .params
            .iter()
            .map(|p| registry.nodes[registry.index(p.ty)].align)
            .max()
            .unwrap_or(1);
        let (result_offset, size) = if let Some(ty) = function.result.filter(|_| result) {
            let node = &registry.nodes[registry.index(ty)];
            align = align.max(node.align);
            let offset = aligned(parameters.size, node.align)?;
            let size = offset
                .checked_add(node.size)
                .ok_or_else(|| error("Async result frame exceeds memory32"))?;
            (offset, size)
        } else {
            (parameters.size, parameters.size)
        };
        let (copied_offset, size) = if function.result.filter(|_| result)
            .is_some_and(|ty| registry.needs_result_cleanup(registry.index(ty))) {
            align = align.max(4);
            let offset = aligned(size, 4)?;
            (
                Some(offset),
                offset
                    .checked_add(4)
                    .ok_or_else(|| error("Async ownership frame exceeds memory32"))?,
            )
        } else {
            (None, size)
        };
        Ok(Self {
            parameters,
            result_offset,
            copied_offset,
            size: size.max(1),
            align,
        })
    }
}
pub(crate) struct Plan<'a> {
    registry: composite::Registry<'a>,
    resources: Option<resources::Plan>,
    import_params: Vec<usize>,
    import_result: Option<usize>,
    export_params: Vec<usize>,
    export_result: Option<usize>,
    import_frame: Option<Frame>,
    export_frame: Frame,
    import_signature: Option<WasmSignature>,
    pub export_signature: WasmSignature,
    return_params: Vec<ValType>,
    return_indirect: bool,
    borrowed_import: bool,
    borrowed_export: bool,
}
/// Imported methods borrow their receiver through the canonical pending-call
/// lifetime; complete provider and schema validation precedes source expansion.
pub(crate) fn import_kind(kind: &FunctionKind) -> bool {
    matches!(kind, FunctionKind::AsyncFreestanding | FunctionKind::AsyncStatic(_) | FunctionKind::AsyncMethod(_))
}
pub(crate) fn check(resolve: &Resolve, function: &wit_parser::Function) -> Result<(), Diagnostic> {
    if !import_kind(&function.kind) {
        return Err(error(
            "Pending async data transport requires an asynchronous freestanding function or imported resource static function",
        ));
    }
    check_values(resolve, function)
}
pub(crate) fn check_values(
    resolve: &Resolve,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    let mut registry = composite::Registry::new(resolve);
    for ty in function.params.iter().map(|p| p.ty).chain(function.result) { registry.add(ty)?; }
    Ok(())
}
pub(crate) fn check_in_world(
    resolve: &Resolve,
    world: wit_parser::WorldId,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    if !import_kind(&function.kind) {
        return Err(error(
            "Pending async data transport requires an asynchronous freestanding function or imported resource static function",
        ));
    }
    check_values_in_world(resolve, world, function)
}
pub(crate) fn check_export_in_world(
    resolve: &Resolve,
    world: wit_parser::WorldId,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    if !matches!(
        function.kind,
        FunctionKind::AsyncFreestanding
            | FunctionKind::AsyncStatic(_)
            | FunctionKind::AsyncMethod(_)
    ) {
        return Err(error(
            "Async resource exports need their scoped ownership adapter",
        ));
    }
    check_values_in_world(resolve, world, function)
}
pub(crate) fn check_values_in_world(
    resolve: &Resolve,
    world: wit_parser::WorldId,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    let plan = resources::Plan::selected(resolve, world)?;
    let mut registry = composite::Registry::new(resolve);
    if plan.is_some() { registry = registry.permit_resources(); }
    for ty in function.params.iter().map(|p| p.ty).chain(function.result) { registry.add(ty)?; }
    Ok(())
}
/// Validate schema-only world declarations before any user Macro preparation.
pub(crate) fn check_declarations(
    resolve: &Resolve,
    world: wit_parser::WorldId,
) -> Result<(), Diagnostic> {
    let resources = super::resources::Plan::selected(resolve, world)?;
    // Imported and local definitions share the installed resource carrier.
    // The assembler defines local identities/destructors before their use;
    // codecs retain the same ordinary recursive value layouts.
    let mut registry = composite::Registry::new(resolve);
    if resources.is_some() { registry = registry.permit_resources(); }
    for item in resolve.worlds[world]
        .imports
        .values()
        .chain(resolve.worlds[world].exports.values())
    {
        let declarations = match item {
            wit_parser::WorldItem::Type { id, .. } => vec![*id],
            wit_parser::WorldItem::Interface { id, .. } => {
                resolve.interfaces[*id].types.values().copied().collect()
            }
            wit_parser::WorldItem::Function(_) => vec![],
        };
        for id in declarations {
            if resources.as_ref().is_some_and(|plan| plan.declaration(resolve, id)) {
                continue;
            }
            if matches!(resolve.types[id].kind, wit_parser::TypeDefKind::Resource) {
                return Err(error(
                    "Async resource declarations need their ownership adapter",
                ));
            }
            registry.add(wit_parser::Type::Id(id))?;
        }
    }
    Ok(())
}
impl<'a> Plan<'a> {
    pub fn new(
        resolve: &'a Resolve,
        import: &wit_parser::Function,
        export: &wit_parser::Function,
    ) -> Result<Self, Diagnostic> {
        Self::with_resources(resolve, import, export, None)
    }
    /// Resource signatures share the installed carrier and complete move queue.
    /// Resource and ordinary frames keep the same canonical data layouts.
    pub fn with_resources(
        resolve: &'a Resolve,
        import: &wit_parser::Function,
        export: &wit_parser::Function,
        resources: Option<resources::Plan>,
    ) -> Result<Self, Diagnostic> {
        Self::build(resolve, Some(import), export, resources)
    }
    /// A genuine export codec: no canonical host call or import transfer frame.
    pub fn export_only(
        resolve: &'a Resolve,
        export: &wit_parser::Function,
        resources: Option<resources::Plan>,
    ) -> Result<Self, Diagnostic> {
        Self::build(resolve, None, export, resources)
    }
    fn build(
        resolve: &'a Resolve,
        import: Option<&wit_parser::Function>,
        export: &wit_parser::Function,
        resources: Option<resources::Plan>,
    ) -> Result<Self, Diagnostic> {
        if import.is_some_and(|import| !import_kind(&import.kind)) {
            return Err(error(
                "Pending async data transport requires an asynchronous freestanding function or imported resource static function",
            ));
        }
        // For synchronous-only public exports this signature supplies the
        // import codec's shared value layout; its export helpers stay unused.
        // Selected-world assembly validates function kinds independently.
        let mut registry = composite::Registry::new(resolve);
        if resources.is_some() { registry = registry.permit_resources(); }
        let mut add =
            |function: &wit_parser::Function| -> Result<(Vec<usize>, Option<usize>), Diagnostic> {
                let params = function
                    .params
                    .iter()
                    .map(|p| registry.add(p.ty))
                    .collect::<Result<Vec<_>, _>>()?;
                let result = function.result.map(|ty| registry.add(ty)).transpose()?;
                Ok((params, result))
            };
        let (import_params, import_result) = import.map(&mut add).transpose()?.unwrap_or_default();
        let (export_params, export_result) = add(export)?;
        for node in &registry.nodes {
            if let composite::Shape::Resource { id, .. } | composite::Shape::Future { id, .. } = node.shape {
                if !resources
                    .as_ref()
                    .is_some_and(|plan| plan.owned_ordinal(resolve, id).is_some())
                {
                    return Err(error(
                        "Async resource value has no selected canonical provider",
                    ));
                }
            }
        }
        let borrowed_import = resources.as_ref().is_some_and(|plan| {
            import.is_some_and(|import| plan.borrowed_parameters(resolve, import))
        });
        let borrowed_export = export.kind.is_async()
            && resources
                .as_ref()
                .is_some_and(|plan| plan.borrowed_parameters(resolve, export));
        let resources = resources.filter(|_| {
            registry
                .nodes
                .iter()
                .any(|node| matches!(node.shape, composite::Shape::Resource { .. } | composite::Shape::Future { .. }))
        });
        let import_frame = import
            .map(|import| Frame::new(&registry, import, true))
            .transpose()?;
        let export_frame = Frame::new(&registry, export, false)?;
        // task.return is the synchronous canonical lowering of one parameter
        // with the export's result type (pinned wasmparser/wit-parser0.258.0).
        let flat = export
            .result
            .map(|ty| composite::flat(resolve, ty))
            .unwrap_or_default();
        let return_indirect = flat.len() > Resolve::MAX_FLAT_PARAMS;
        let return_params = if return_indirect {
            vec![ValType::I32]
        } else {
            flat
        };
        Ok(Self {
            registry,
            resources,
            import_params,
            import_result,
            export_params,
            export_result,
            import_frame,
            export_frame,
            import_signature: import.map(|import| resolve.wasm_signature(AbiVariant::GuestImportAsync, import)),
            export_signature: resolve.wasm_signature(AbiVariant::GuestExportAsync, export),
            return_params,
            return_indirect,
            borrowed_import,
            borrowed_export,
        })
    }
    fn projection(&self, node: usize) -> bool {
        self.registry.nodes[node].symbols.is_some()
            || !matches!(
                self.registry.nodes[node].shape,
                composite::Shape::Scalar(_) | composite::Shape::String
            )
    }
    pub fn uses_resources(&self) -> bool { self.resources.is_some() }
    pub fn borrowed_import_parameters(&self) -> bool { self.borrowed_import }
    pub fn borrowed_export_parameters(&self) -> bool { self.borrowed_export }
    pub fn owned_import_result(&self) -> bool {
        self.import_result.is_some_and(|node| self.registry.contains_owned(node))
    }
    fn needs_schema(&self) -> bool {
        (0..self.registry.nodes.len()).any(|node| self.projection(node))
    }
    pub fn schema_source(&self) -> String {
        if self.needs_schema() {
            self.registry.source()
        } else {
            "nil".into()
        }
    }
    pub fn export_core_params(&self) -> Vec<ValType> {
        self.export_signature
            .params
            .iter()
            .copied()
            .map(core)
            .collect()
    }

    pub fn uses_error_contexts(&self) -> bool {
        self.registry.has_error_contexts()
    }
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
                signature
                    .params
                    .iter()
                    .copied()
                    .map(core)
                    .collect(),
                vec![ValType::I32],
            );
        }
        let returned = HOST + u32::from(self.import_signature.is_some());
        let closure = returned + 1;
        let imported = closure + 1;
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
        let first = context_first + 4 * u32::from(context_codec.is_some());
        let generic = first + FUNCTIONS;
        let codec = |node, operation| composite::function(generic, node, operation);
        let gather = composite::function(generic, self.registry.nodes.len(), 0);
        let raw_cleanup = gather + self.registry.nodes.len() as u32 * u32::from(shared.is_some());
        let source_cleanup = raw_cleanup + self.registry.nodes.len() as u32
            * u32::from(shared.is_some() || context_codec.is_some());
        let result_cleanup = source_cleanup + self.registry.nodes.len() as u32 * u32::from(shared.is_some());
        let resource_codec = self.resources.as_ref().zip(shared.as_ref()).map(|(plan, shared)| resources::Codec {
            plan, resolve: self.registry.resolve, drop_calls: &shared.drop_calls,
            make_function: shared.make, make_borrow_function: shared.make_borrow,
            check_function: shared.check, state_type: shared.types.state,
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
        if let Some(scope) = &borrow_scope { scope.export_aliases(&mut exports); }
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
        super::boundary_error_message(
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
            if self.projection(*node) {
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
        if shared.is_some() { f.instruction(&LocalGet(self.import_params.len() as u32 + 1)); }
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
            emit(&mut f, &[LocalGet(1), End]);
            code.function(&f);

            let mut f = Function::new([]);
            if self.import_signature.as_ref().expect("import frame has signature").indirect_params {
                f.instruction(&LocalGet(0));
            } else {
                for (index, node) in self.import_params.iter().enumerate() {
                    pointer(&mut f, 0, import_frame.parameters.offset(index));
                    f.instruction(&Call(codec(*node, composite::LOAD_FLAT)));
                }
            }
            if self.import_result.is_some() {
                pointer(&mut f, 0, import_frame.result_offset);
            }
            emit(&mut f, &[Call(HOST), End]);
            code.function(&f);

            let mut f = Function::new(if import_frame.copied_offset.is_some() { vec![(1, VALUE)] } else { vec![] });
            if let Some(node) = self.import_result {
                pointer(&mut f, 0, import_frame.result_offset);
                f.instruction(&Call(codec(node, composite::COPY)));
                if let Some(offset) = import_frame.copied_offset {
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
                        emit(&mut f, &[
                            LocalGet(1),
                            RefFunc(result_cleanup),
                            I32Const(0),
                            I32Const(0),
                            Call(closure),
                            ArrayNewFixed {
                                array_type_index: runtime_abi::ARGS,
                                array_size: 2,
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

            let mut f = Function::new([]);
            if let Some(node) = self.import_result {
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
                    f.instruction(&Call(
                        raw_cleanup + node as u32,
                    ));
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

        let export_owned = self.export_result.is_some_and(|node| self.registry.contains_owned(node));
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
            let ty = shared.as_ref().map(|s| s.types.drop)
                .unwrap_or_else(|| signature(&mut types, vec![ValType::I32], vec![]));
            self.registry.emit_result_cleanup(
                &mut functions, &mut code, ty, raw_cleanup,
                resource_codec.as_ref(), context_codec.as_ref(),
            );
        }
        if let Some(shared) = &shared {
            self.registry.emit_source_owned_cleanup(
                &mut functions,
                &mut code,
                shared.types.close,
                source_cleanup,
                shared.close,
                context_codec.as_ref(),
            );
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
        if !elements.is_empty() { module.section(&elements); }
        module.section(&code);
        module.finish()
    }
}
pub(crate) fn core(ty: WasmType) -> ValType {
    match ty {
        WasmType::I32 | WasmType::Pointer | WasmType::Length => ValType::I32,
        WasmType::I64 | WasmType::PointerOrI64 => ValType::I64,
        WasmType::F32 => ValType::F32,
        WasmType::F64 => ValType::F64,
    }
}
fn signature(types: &mut TypeSection, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
    let index = types.len() + runtime_abi::TYPE_COUNT - 1;
    types.ty().function(params, results);
    index
}
fn import(
    types: &mut TypeSection,
    imports: &mut ImportSection,
    module: &str,
    name: &str,
    params: Vec<ValType>,
    results: Vec<ValType>,
) {
    let ty = signature(types, params, results);
    imports.import(module, name, EntityType::Function(ty));
}
fn emit(body: &mut Function, instructions: &[Instruction<'_>]) {
    for op in instructions {
        body.instruction(op);
    }
}
fn pointer(body: &mut Function, local: u32, offset: u32) {
    emit(
        body,
        &[
            Instruction::LocalGet(local),
            Instruction::I32Const(offset as i32),
            Instruction::I32Add,
        ],
    );
}
fn allocate(body: &mut Function, size: u32, align: u32, local: u32) {
    use Instruction::*;
    emit(
        body,
        &[
            I32Const(0),
            I32Const(0),
            I32Const(align as i32),
            I32Const(size as i32),
            Call(HELPERS + 2),
            LocalSet(local),
        ],
    );
}
fn release(body: &mut Function, local: u32, size: u32) {
    emit(
        body,
        &[
            Instruction::LocalGet(local),
            Instruction::I32Const(size as i32),
            Instruction::Call(HELPERS + 3),
        ],
    );
}
