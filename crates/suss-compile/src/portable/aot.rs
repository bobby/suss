//! Original target assembly for already prepared portable source fragments.
//! This development boundary supports scalar function exports, including interfaces.
use adapters::*;
mod adapters;
#[cfg(suss_host)]
pub mod driver;
#[cfg(suss_host)]
mod runtime;
#[cfg(suss_host)]
mod contract;
mod component;
mod publication;
pub(crate) mod prune;
pub(crate) mod link;
pub use link::{LinkOptions, LinkReport};
pub use component::{component_with_imports, component_with_imports_and_optimize};
use super::{Diagnostic, PreparedFragment, artifact_identity, core_bindings, resolve::Phase};
use crate::runtime_abi;
use suss_reader::Symbol;
use wasm_encoder::*;
use wit_parser::{FunctionKind, Type, WorldItem};
pub use wit_parser::{Resolve, WorldId};

pub(crate) mod async_data;
pub(crate) mod async_world;
pub(crate) mod sync_imports;
mod characters;
mod composite;

pub(crate) type RecordNames<'a> = &'a std::collections::BTreeMap<usize, String>;

/// Capture the library catalog before application definitions. Worlds with
/// only structural values need no generated declarations.
pub(crate) fn schema_environment(fragments: &[PreparedFragment]) -> (&super::resolve::Environment, RecordNames<'_>) {
    static EMPTY: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    fragments.iter().find_map(|f| {
        f.environment.wit.records.as_deref().map(|records| (&f.environment, records))
    }).unwrap_or((&fragments[0].environment, &EMPTY))
}

pub(crate) mod error_contexts;
pub(crate) mod endpoints;
mod imports;
mod interface_exports;
mod list_schema;
mod lists;
pub mod optimize;
#[cfg(suss_host)]
pub use optimize::check_binaryen;
mod parameters;
mod provenance;
mod random;
mod resources;
mod strings;

/// Recover complete verified-input manifests retained by the assembler. These
/// describe source inputs, not a signature of an optimizer's rewritten output.
pub fn input_source_manifests(
    component: &[u8],
) -> Result<Vec<artifact_identity::Manifest>, String> {
    provenance::read(component)
}

const VALUE: ValType = ValType::Ref(RefType::EQREF);
const NUMBER_UNBOX: u32 = 6;
const BIGINT_FROM_U64: u32 = 7;
const BIGINT_FITS_U64: u32 = 8;
const BIGINT_LOW_LONG: u32 = 9;
const HELPERS: u32 = 10;

struct Export {
    name: String,
    wit: wit_parser::Function,
    global: super::resolve::Global,
    params: Vec<(String, Boundary)>,
    result: Option<Boundary>,
    asynchronous: bool,
    indirect_params: Option<parameters::Layout>,
}
impl Export {
    fn flat_params(&self, resolve: &Resolve) -> Vec<ValType> {
        self.params
            .iter()
            .flat_map(|(_, ty)| ty.flat(resolve))
            .collect()
    }
    fn core_params(&self, resolve: &Resolve) -> Vec<ValType> {
        if self.indirect_params.is_some() {
            vec![ValType::I32]
        } else {
            self.flat_params(resolve)
        }
    }
    fn uses_memory(&self) -> bool {
        self.indirect_params.is_some()
            || self.params.iter().any(|(_, ty)| ty.uses_memory())
            || self.result.is_some_and(Boundary::uses_memory)
    }
}
enum PublicExport {
    Function {
        name: String,
        index: u32,
    },
    Interface {
        name: String,
        implements: Option<String>,
        external_id: Option<String>,
        types: Vec<(String, wit_parser::TypeId)>,
        functions: Vec<(String, u32)>,
    },
}

/// WIT annotations are host-defined metadata; public paths remain unchanged.
pub(crate) fn component_name<'a>(
    name: &'a str,
    implements: Option<&'a str>,
    external_id: Option<&'a str>,
) -> ComponentExternName<'a> {
    ComponentExternName {
        name: name.into(),
        implements: implements.map(Into::into),
        version_suffix: None,
        external_id: external_id.map(Into::into),
    }
}
#[derive(Clone, Copy)]
enum Scalar {
    Bool,
    Char,
    F32,
    F64,
    U8,
    S8,
    U16,
    S16,
    U32,
    S32,
    U64,
    S64,
}
#[derive(Clone, Copy)]
enum ListElement {
    Scalar(Scalar),
    String,
}

#[derive(Clone, Copy)]
enum Boundary {
    Scalar(Scalar),
    Option(Scalar),
    String,
    StringOption,
    List(ListElement),
    Generic(Type),
}
impl Boundary {
    fn flat(self, resolve: &Resolve) -> Vec<ValType> {
        match self {
            Self::Scalar(ty) => vec![ty.core()],
            Self::Option(ty) => vec![ValType::I32, ty.core()],
            Self::String | Self::List(_) => vec![ValType::I32, ValType::I32],
            Self::StringOption => vec![ValType::I32; 3],
            Self::Generic(id) => composite::flat(resolve, id),
        }
    }
    fn core_result(self, resolve: &Resolve) -> Option<ValType> {
        Some(match self {
            Self::Scalar(ty) => ty.core(),
            Self::Generic(_) => match self.flat(resolve).as_slice() {
                [] => return None,
                [ty] => *ty,
                _ => ValType::I32,
            },
            _ => ValType::I32,
        })
    }
    fn string(self) -> bool {
        matches!(self, Self::String)
    }
    fn uses_strings(self, resolve: &Resolve) -> bool {
        match self {
            Self::Generic(id) => {
                let mut registry = composite::Registry::new(resolve).permit_resources();
                let index = registry.add(id).expect("validated WIT value");
                registry
                    .nodes
                    .iter()
                    .take(index + 1)
                    .any(|node| matches!(node.shape, composite::Shape::String))
            }
            _ => matches!(
                self,
                Self::String | Self::StringOption | Self::List(ListElement::String)
            ),
        }
    }
    fn uses_memory(self) -> bool {
        matches!(
            self,
            Self::String | Self::StringOption | Self::List(_) | Self::Generic(_)
        )
    }
    fn needs_post(self, resolve: &Resolve) -> bool {
        self.uses_memory() && (!matches!(self, Self::Generic(_)) || self.flat(resolve).len() > 1)
    }
    fn list(self) -> Option<ListElement> {
        match self {
            Self::List(element) => Some(element),
            _ => None,
        }
    }
    fn string_option(self) -> bool {
        matches!(self, Self::StringOption)
    }
    fn indirect_result(self, resolve: &Resolve) -> bool {
        self.optional()
            || self.string()
            || self.list().is_some()
            || matches!(self, Self::Generic(_)) && self.flat(resolve).len() > 1
    }
    fn optional(self) -> bool {
        matches!(self, Self::Option(_) | Self::StringOption)
    }
}

fn boundary(resolve: &Resolve, mut ty: Type, resources: bool) -> Result<Boundary, Diagnostic> {
    for _ in 0..64 {
        if let Type::Id(id) = ty {
            match &resolve.types[id].kind {
                wit_parser::TypeDefKind::Type(next) => {
                    ty = *next;
                    continue;
                }
                wit_parser::TypeDefKind::List(payload) => {
                    let mut payload = *payload;
                    for _ in 0..64 {
                        if payload == Type::String {
                            return Ok(Boundary::List(ListElement::String));
                        }
                        if let Type::Id(id) = payload {
                            if let wit_parser::TypeDefKind::Type(next) = &resolve.types[id].kind {
                                payload = *next;
                                continue;
                            }
                        }
                        return match scalar(resolve, payload) {
                            Ok(ty) => Ok(Boundary::List(ListElement::Scalar(ty))),
                            Err(_) => generic_boundary(resolve, ty, resources),
                        };
                    }
                    return Err(error("Portable AOT list element alias depth exceeds64"));
                }
                wit_parser::TypeDefKind::Option(payload) => {
                    let mut payload = *payload;
                    for _ in 0..64 {
                        if payload == Type::String {
                            return Ok(Boundary::StringOption);
                        }
                        if let Type::Id(id) = payload {
                            if let wit_parser::TypeDefKind::Type(next) = &resolve.types[id].kind {
                                payload = *next;
                                continue;
                            }
                        }
                        return match scalar(resolve, payload) {
                            Ok(ty) => Ok(Boundary::Option(ty)),
                            Err(_) => generic_boundary(resolve, ty, resources),
                        };
                    }
                    return Err(error("WIT option payload alias nesting exceeds 64"));
                }
                _ => return generic_boundary(resolve, ty, resources),
            }
        }
        if ty == Type::String {
            return Ok(Boundary::String);
        }
        if ty == Type::ErrorContext {return generic_boundary(resolve,ty,resources);}
        return scalar(resolve, ty).map(Boundary::Scalar);
    }
    Err(error("WIT boundary alias nesting exceeds 64"))
}

fn generic_boundary(resolve: &Resolve, ty: Type, resources: bool) -> Result<Boundary, Diagnostic> {
    let mut registry = composite::Registry::new(resolve);
    if resources {
        registry = registry.permit_resources();
    }
    registry.add(ty)?;
    Ok(Boundary::Generic(ty))
}

impl Scalar {
    fn core(self) -> ValType {
        match self {
            Self::Bool
            | Self::Char
            | Self::U8
            | Self::S8
            | Self::U16
            | Self::S16
            | Self::U32
            | Self::S32 => ValType::I32,
            Self::F32 => ValType::F32,
            Self::F64 => ValType::F64,
            Self::U64 | Self::S64 => ValType::I64,
        }
    }
    fn payload_memory(self) -> MemArg {
        // Canonical option's one-byte discriminant precedes its aligned payload.
        let (offset, align) = match self {
            Self::F64 | Self::U64 | Self::S64 => (8, 3),
            Self::Char | Self::F32 | Self::U32 | Self::S32 => (4, 2),
            Self::U16 | Self::S16 => (2, 1),
            _ => (1, 0),
        };
        MemArg {
            offset,
            align,
            memory_index: 0,
        }
    }
    fn payload_store(self) -> Instruction<'static> {
        let arg = self.payload_memory();
        match self {
            Self::F64 => Instruction::F64Store(arg),
            Self::U64 | Self::S64 => Instruction::I64Store(arg),
            Self::F32 => Instruction::F32Store(arg),
            Self::Char | Self::U32 | Self::S32 => Instruction::I32Store(arg),
            Self::U16 | Self::S16 => Instruction::I32Store16(arg),
            _ => Instruction::I32Store8(arg),
        }
    }
    fn payload_load(self) -> Instruction<'static> {
        let arg = self.payload_memory();
        match self {
            Self::F64 => Instruction::F64Load(arg),
            Self::U64 | Self::S64 => Instruction::I64Load(arg),
            Self::F32 => Instruction::F32Load(arg),
            Self::Char | Self::U32 | Self::S32 => Instruction::I32Load(arg),
            Self::U16 => Instruction::I32Load16U(arg),
            Self::S16 => Instruction::I32Load16S(arg),
            Self::S8 => Instruction::I32Load8S(arg),
            _ => Instruction::I32Load8U(arg),
        }
    }
    /// The range of longs an integer type accepts. U64's BigInt range is
    /// checked separately before extracting its unsigned bits.
    fn integer_bounds(self) -> Option<(i64, i64)> {
        Some(match self {
            Self::U8 => (0, u8::MAX.into()),
            Self::S8 => (i8::MIN.into(), i8::MAX.into()),
            Self::U16 => (0, u16::MAX.into()),
            Self::S16 => (i16::MIN.into(), i16::MAX.into()),
            Self::U32 => (0, u32::MAX.into()),
            Self::S32 => (i32::MIN.into(), i32::MAX.into()),
            Self::U64 => (0, i64::MAX),
            Self::S64 => (i64::MIN, i64::MAX),
            _ => return None,
        })
    }
}

fn boundary_description(resolve: &Resolve, ty: Type, depth: usize) -> String {
    if depth >= 64 {
        return "type nesting exceeds 64".into();
    }
    match ty {
        Type::Id(id) => match &resolve.types[id].kind {
            wit_parser::TypeDefKind::Type(next) => boundary_description(resolve, *next, depth + 1),
            wit_parser::TypeDefKind::List(next) => {
                format!("list<{}>", boundary_description(resolve, *next, depth + 1))
            }
            wit_parser::TypeDefKind::Map(key, value) => format!(
                "map<{}, {}>",
                boundary_description(resolve, *key, depth + 1),
                boundary_description(resolve, *value, depth + 1)
            ),
            kind => kind.as_str().into(),
        },
        Type::ErrorContext => "error-context".into(),
        other => format!("{other:?}").to_ascii_lowercase(),
    }
}

fn scalar(resolve: &Resolve, mut ty: Type) -> Result<Scalar, Diagnostic> {
    for _ in 0..64 {
        return match ty {
            Type::Bool => Ok(Scalar::Bool),
            Type::Char => Ok(Scalar::Char),
            Type::F32 => Ok(Scalar::F32),
            Type::F64 => Ok(Scalar::F64),
            Type::U8 => Ok(Scalar::U8),
            Type::S8 => Ok(Scalar::S8),
            Type::U16 => Ok(Scalar::U16),
            Type::S16 => Ok(Scalar::S16),
            Type::U32 => Ok(Scalar::U32),
            Type::S32 => Ok(Scalar::S32),
            Type::U64 => Ok(Scalar::U64),
            Type::S64 => Ok(Scalar::S64),
            Type::Id(id) => match &resolve.types[id].kind {
                wit_parser::TypeDefKind::Type(next) => {
                    ty = *next;
                    continue;
                }
                _ => Err(error(format!(
                    "Portable AOT {} boundary adapters remain unimplemented",
                    boundary_description(resolve, ty, 0)
                ))),
            },
            _ => Err(error(format!(
                "Portable AOT {} boundary adapters remain unimplemented; supported scalar types are bool, integers and floats",
                boundary_description(resolve, ty, 0)
            ))),
        };
    }
    Err(error("WIT scalar alias nesting exceeds 64"))
}

/// Any ordinary async export can return a source task without a host operation.
pub(crate) fn has_async_exports(resolve: &Resolve, world: WorldId) -> bool {
    resolve.worlds[world].exports.values().any(|item| match item {
        WorldItem::Function(function) => function.kind.is_async(),
        WorldItem::Interface { id, .. } => resolve.interfaces[*id].functions.values()
            .any(|function| function.kind.is_async()),
        WorldItem::Type { .. } => false,
    })
}

/// Owned async exports use the continuation driver even without async imports.
pub(crate) fn has_owned_async_exports(resolve: &Resolve, world: WorldId) -> Result<bool, Diagnostic> {
    let Some(plan) = resources::Plan::selected(resolve, world)? else { return Ok(false); };
    Ok(resolve.worlds[world].exports.values().any(|item| {
        let functions = match item {
            WorldItem::Function(function) => vec![function],
            WorldItem::Interface { id, .. } => resolve.interfaces[*id].functions.values().collect(),
            WorldItem::Type { .. } => vec![],
        };
        functions.into_iter().any(|function| function.kind.is_async()
            && (plan.owned_parameters(resolve, function) || plan.owned_result(resolve, function)))
    }))
}

// World-local aliases appear as type imports in the resolved WIT graph.
// Supported value types introduce no runtime capability import; their adapters
// use the resolved underlying type. Function/interface/resource imports remain
// subject to the existing unsupported-feature diagnostic.
/// Publish named root values before function types, preserving declared schema
/// identities for both synchronous and pending asynchronous calls.
pub(crate) fn encode_root_types(
    resolve: &Resolve,
    world: Option<WorldId>,
    imports: &[&wit_parser::Function],
    exports: &[&wit_parser::Function],
    component: &mut Component,
    types: &mut super::command::shape::Types<'_>,
) -> Result<(), Diagnostic> {
    // Publish nominal root values before defining their parents/functions:
    // component type exports introduce new identities, not just names.
    let mut live = wit_parser::LiveTypes::default();
    let mut imported_types = wit_parser::LiveTypes::default();
    for function in imports {
        imported_types.add_func(resolve, function);
        live.add_func(resolve, function);
    }
    let mut root_names = std::collections::BTreeMap::new();
    if let Some(world) = world {
        for (key, item) in &resolve.worlds[world].imports {
            if let WorldItem::Type { id, .. } = item {
                root_names.insert(*id, resolve.name_world_key(key));
                live.add_type_id(resolve, *id);
            }
        }
    }
    for function in exports {
        live.add_func(resolve, function);
    }
    let reserved = root_names
        .values()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let mut public_names = if let Some(world) = world {
        resolve.worlds[world]
            .exports
            .keys()
            .map(|key| resolve.name_world_key(key))
            .collect::<std::collections::BTreeSet<_>>()
    } else {
        exports.iter().map(|f| f.name.clone()).collect()
    };
    for id in live.iter() {
        if !root_names.contains_key(&id) && types.existing(id).is_some() {
            continue;
        }
        use wit_parser::TypeDefKind;
        if !root_names.contains_key(&id)
            && !matches!(
                resolve.types[id].kind,
                TypeDefKind::Record(_)
                    | TypeDefKind::Variant(_)
                    | TypeDefKind::Enum(_)
                    | TypeDefKind::Flags(_)
            )
        {
            continue;
        }
        let preferred = root_names.get(&id);
        let mut name = preferred
            .cloned()
            .or_else(|| resolve.types[id].name.clone())
            .unwrap_or_else(|| format!("value-{}", id.index()));
        while public_names.contains(&name) || (reserved.contains(&name) && preferred != Some(&name))
        {
            name.push_str("-value");
        }
        public_names.insert(name.clone());
        if imported_types.contains(id) {
            types.import_value(component, &name, id)?;
        } else {
            types.export_value(component, &name, id)?;
        }
    }
    Ok(())
}

fn has_unsupported_imports(resolve: &Resolve, world: WorldId) -> bool {
    resolve.worlds[world]
        .imports
        .values()
        .any(|item| match item {
            WorldItem::Type { .. } => false,
            WorldItem::Interface { id, .. } => {
                !random::Capability::supported(resolve, *id)
                    && !resolve.interfaces[*id].functions.is_empty()
            }
            WorldItem::Function(_) => true,
        })
}

pub(crate) fn resource_api_symbols(resolve:&Resolve,world:WorldId)->Result<Vec<Symbol>,Diagnostic> {
    let mut symbols=if let Some(plan)=resources::Plan::selected(resolve,world)? {
        let mut bindings = plan.operations().into_iter()
            .map(|name| Symbol::namespaced("suss.resource", name))
            .collect::<Vec<_>>();
        if has_async_exports(resolve, world) && !plan.endpoints.futures().is_empty() {
            bindings.extend([endpoints::read_symbol(), endpoints::write_symbol()]);
        }
        if has_async_exports(resolve, world) && !plan.endpoints.streams().is_empty() {
            bindings.extend([endpoints::stream_read_symbol(), endpoints::stream_write_symbol()]);
        }
        bindings
    } else {vec![]};
    if error_contexts::selected(resolve,world) {
        symbols.extend(error_contexts::OPERATIONS.iter().map(|name|Symbol::namespaced("suss.error-context",*name)));
    }
    Ok(symbols)
}

/// Check explicit host mappings without executing source or granting Macro authority.
pub(crate) fn validate_import_boundary(
    resolve: &Resolve,
    world: WorldId,
    mappings: &[(String, Symbol)],
) -> Result<(), Diagnostic> {
    if mappings.is_empty() {
        return validate_boundary(resolve, world);
    }
    imports::selected(resolve, world, mappings)?;
    let resources = resources::Plan::selected(resolve, world)?;
    let mut values = resolve.clone();
    values.worlds[world]
        .imports
        .retain(|_, item| matches!(item, WorldItem::Type { .. }));
    validate_boundary_with_resources(&values, world, resources.as_ref())
}

/// Check only implemented WIT adapter capabilities, before source macro effects.
/// Source mappings, code generation and artifact validation have separate errors.
pub(crate) fn validate_boundary(resolve: &Resolve, world: WorldId) -> Result<(), Diagnostic> {
    let resources = resources::Plan::selected(resolve, world)?;
    validate_boundary_with_resources(resolve, world, resources.as_ref())
}
fn validate_boundary_with_resources(
    resolve: &Resolve,
    world: WorldId,
    resources: Option<&resources::Plan>,
) -> Result<(), Diagnostic> {
    let selected = &resolve.worlds[world];
    // Import capability validation may use a copy with host interfaces removed.
    // Consult the original resource plan carried by the caller, rather than
    // reconstructing its identities from that reduced view of the world.
    let mut exported = wit_parser::LiveTypes::default();
    for item in selected.exports.values() {
        exported.add_world_item(resolve, item);
    }
    if exported.iter().any(|id| {
        matches!(resolve.types[id].kind, wit_parser::TypeDefKind::Resource)
            && !resources.is_some_and(|plan| plan.declaration(resolve, id))
    }) {
        return Err(error(
            "Exported WIT resource needs a selected defining resource interface",
        ));
    }
    random::Capability::selected(resolve, world)?;
    for item in selected.imports.values() {
        if let WorldItem::Type { id, .. } = item {
            if !resources.is_some_and(|plan| plan.declaration(resolve, *id)) {
                boundary(resolve, Type::Id(*id), resources.is_some())?;
            }
        }
    }
    if has_unsupported_imports(resolve, world) {
        return Err(error(
            "Portable AOT imported WIT adapters remain unimplemented",
        ));
    }
    // Schema-only interfaces grant no host call authority. Validate their
    // complete selected types before source effects, including unused types.
    // Mapped imports were checked against the original world. A reduced value
    // world has no provider context; rebuilding its resource plan would turn
    // imported reexports into local resource definitions.
    if selected
        .imports
        .values()
        .any(|item| !matches!(item, WorldItem::Type { .. }))
    {
        imports::selected(resolve, world, &[])?;
    }
    let validate_function = |function: &wit_parser::Function| -> Result<(), Diagnostic> {
        // This validator serves the route without selected pending imports.
        // Its ordinary async bridge has no owned-result/argument lifetime plan.
        if function.kind == FunctionKind::AsyncFreestanding
            && resources.is_some_and(|plan| plan.owned_parameters(resolve, function)
                || plan.owned_result(resolve, function))
        {
            return Err(error("Async owned resource exports without selected async imports require their standalone adapter"));
        }
        if !matches!(
            function.kind,
            FunctionKind::Freestanding | FunctionKind::AsyncFreestanding
        ) && !resources.is_some_and(|plan| plan.synchronous_member(resolve, function))
        {
            return Err(error(
                "Portable AOT resource function adapters remain unimplemented",
            ));
        }
        let mut flat_parameters = 0;
        for parameter in &function.params {
            let ty = boundary(resolve, parameter.ty, resources.is_some())?;
            flat_parameters += ty.flat(resolve).len();
        }
        if flat_parameters > Resolve::MAX_FLAT_PARAMS {
            // Check the resolver's memory32 layout before any source macros.
            parameters::Layout::new(resolve, function)?;
        }
        if let Some(result) = function.result {
            boundary(resolve, result, resources.is_some())?;
        }
        Ok(())
    };
    for item in selected.exports.values() {
        match item {
            WorldItem::Function(function) => validate_function(function)?,
            WorldItem::Interface { id, .. } => {
                let interface = &resolve.interfaces[*id];
                for ty in interface.types.values() {
                    if !resources.is_some_and(|plan| plan.declaration(resolve, *ty)) {
                        boundary(resolve, Type::Id(*ty), resources.is_some())?;
                    }
                }
                for function in interface.functions.values() {
                    validate_function(function)?;
                }
            }
            WorldItem::Type { .. } => {
                return Err(error("Portable AOT type exports remain unimplemented"));
            }
        }
    }
    Ok(())
}

/// Fill missing selected-world mappings from retained source declaration export
/// facts for freestanding functions only (accepted design section 10). Interface
/// functions require explicit mappings; assembly still validates every mapping.
pub fn source_export_mappings(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: WorldId,
    explicit: &[(String, Symbol)],
) -> Result<Vec<(String, Symbol)>, Diagnostic> {
    use suss_reader::forms::Kind;
    let last = fragments
        .last()
        .ok_or_else(|| error("AOT needs a prepared source fragment"))?;
    let selected = &resolve.worlds[world];
    if has_unsupported_imports(resolve, world) {
        return Ok(explicit.to_vec());
    }
    let mut missing = Vec::new();
    for (key, item) in &selected.exports {
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(function) => missing.push((name, function.name.clone())),
            WorldItem::Interface { .. } | WorldItem::Type { .. } => {}
        }
    }
    missing.retain(|(path, _)| !explicit.iter().any(|(mapped, _)| mapped == path));
    let explicit_vars = explicit
        .iter()
        .map(|(_, symbol)| {
            last.environment
                .resolve(Phase::Runtime, symbol, 0..0)
                .map(|binding| binding.global().clone())
        })
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let mut candidates = std::collections::BTreeMap::<String, Vec<Symbol>>::new();
    for global in last.environment.cells() {
        if missing.is_empty() {
            break;
        }
        if global.phase() != Phase::Runtime {
            continue;
        }
        // Explicitly selected vars do not participate in shorthand inference.
        // Their reader markers may be unsupported by WIT selection; the explicit
        // path still receives all of the assembler's normal validation.
        if explicit_vars.contains(&global) {
            continue;
        }
        let Some(info) = last.environment.definition_info(&global) else {
            continue;
        };
        let Some(export) = info.export_as(&global)? else {
            continue;
        };
        let (name, exact) = match &export.kind {
            Kind::Symbol(symbol) => {
                let source_namespace = if global.namespace() == "suss.core" {
                    "cljs.core"
                } else {
                    global.namespace()
                };
                if symbol.namespace.is_some()
                    && (symbol.namespace.as_deref() != Some(source_namespace)
                        || symbol.name != global.name())
                {
                    return Err(error(format!(
                        "Qualified WIT export metadata for {} needs an explicit mapping",
                        global.import_name()
                    )));
                }
                (symbol.name.clone(), false)
            }
            Kind::String(units) => {
                let name = String::from_utf16(units).map_err(|_| {
                    error(format!(
                        "WIT export metadata for {} contains an invalid Unicode string",
                        global.import_name()
                    ))
                })?;
                if name.is_empty() {
                    return Err(error("WIT export metadata needs a nonempty name"));
                }
                let exact = name.contains('#');
                (name, exact)
            }
            _ => {
                return Err(error(format!(
                    "Unsupported WIT export metadata for {}; use an explicit export mapping",
                    global.import_name()
                )));
            }
        };
        let matched = missing
            .iter()
            .filter(|(path, short)| if exact { *path == name } else { *short == name })
            .collect::<Vec<_>>();
        if matched.len() > 1 {
            return Err(error(format!(
                "Ambiguous WIT export metadata for {} matches {}; use explicit export mappings",
                global.import_name(),
                matched
                    .iter()
                    .map(|(path, _)| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if let Some((path, _)) = matched.first() {
            candidates.entry(path.clone()).or_default().push(Symbol {
                namespace: Some(global.namespace().to_owned()),
                name: global.name().to_owned(),
            });
        }
    }
    let mut mappings = explicit.to_vec();
    for (path, vars) in candidates {
        if vars.len() != 1 {
            return Err(error(format!(
                "Ambiguous WIT export mapping for {path}; use an explicit export mapping"
            )));
        }
        mappings.push((path, vars.into_iter().next().unwrap()));
    }
    Ok(mappings)
}

/// Assemble prepared source in order, with explicit WIT export-to-var mappings.
/// Source compilation and macro execution use the ordinary portable pipeline;
/// this function never evaluates user source in the compiler host.
pub fn component(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: WorldId,
    mappings: &[(String, Symbol)],
) -> Result<Vec<u8>, Diagnostic> {
    component_with(fragments, resolve, world, mappings, false)
}
/// `component`, optionally merged and optimized with Binaryen (ADR-0005).
pub fn component_with(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: WorldId,
    mappings: &[(String, Symbol)],
    optimize: bool,
) -> Result<Vec<u8>, Diagnostic> {
    component_with_imports(fragments, resolve, world, mappings, &[], optimize)
}

fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..0,
        message: message.into(),
    }
}

/// Resolve direct closure/slot imports to the fragment that defines them.
/// Both synchronous and pending async assembly must wire these core imports.
pub(super) fn fragment_links<'a>(
    fragments: impl Iterator<Item = &'a PreparedFragment> + Clone,
) -> Result<Vec<std::collections::BTreeMap<String, usize>>, Diagnostic> {
    // Direct links (#360): a fragment imports each link's closure global and
    // entries from module `suss.link.n`, and a var's slot from `suss.slot.s`,
    // which the earlier fragment that exports `link.n.code` or `slot.s`
    // provides. Fragment by fragment, each such import module and its definer.
    let mut link_definers = std::collections::BTreeMap::new();
    for (index, fragment) in fragments.clone().enumerate() {
        for payload in wasmparser::Parser::new(0).parse_all(&fragment.wasm) {
            if let Ok(wasmparser::Payload::ExportSection(section)) = payload {
                for export in section.into_iter().flatten() {
                    if export.kind == wasmparser::ExternalKind::Global {
                        if export.name.starts_with("slot.") {
                            link_definers.insert(format!("suss.{}", export.name), index);
                        } else if let Some(definition) = export
                            .name
                            .strip_prefix("link.")
                            .and_then(|name| name.strip_suffix(".code"))
                        {
                            link_definers.insert(format!("suss.link.{definition}"), index);
                        }
                    }
                }
            }
        }
    }
    let mut fragment_links = Vec::new();
    for fragment in fragments {
        let mut modules = std::collections::BTreeMap::new();
        for payload in wasmparser::Parser::new(0).parse_all(&fragment.wasm) {
            if let Ok(wasmparser::Payload::ImportSection(section)) = payload {
                for import in section.into_imports().flatten() {
                    if import.module.starts_with("suss.link.")
                        || import.module.starts_with("suss.slot.")
                    {
                        let definer =
                            *link_definers.get(import.module).ok_or_else(|| Diagnostic {
                                span: 0..0,
                                message: format!(
                                    "Direct link {} has no defining fragment",
                                    import.module
                                ),
                            })?;
                        modules.insert(import.module.to_owned(), definer);
                    }
                }
            }
        }
        fragment_links.push(modules);
    }
    Ok(fragment_links)
}
