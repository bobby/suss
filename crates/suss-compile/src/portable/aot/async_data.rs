//! Owned ordinary-data transfers for the canonical asynchronous journal.
//! The source projection and recursive codecs are shared with synchronous AOT.
mod module;
mod streams;
mod stream_writes;
mod writers;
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
    pub transfer: Option<super::endpoints::Transfer>,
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
            if let composite::Shape::Resource { id, .. } | composite::Shape::Reader { id, .. } = node.shape {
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
                .any(|node| matches!(node.shape, composite::Shape::Resource { .. } | composite::Shape::Reader { .. }))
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
            transfer: None,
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
        !self.writer() && self.import_result.is_some_and(|node| self.registry.contains_owned(node))
    }
    fn needs_schema(&self) -> bool {
        self.writer() || (0..self.registry.nodes.len()).any(|node| self.projection(node))
    }
    pub fn schema_source(&self, records: super::RecordNames<'_>) -> Result<String, Diagnostic> {
        if self.reading_stream() {
            self.stream_reader_source(records)
        } else if self.writer() {
            self.writer_source(records)
        } else if self.needs_schema() {
            self.registry.source(records)
        } else {
            Ok("nil".into())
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
