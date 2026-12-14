//! Original target assembly for already prepared portable source fragments.
//! This development boundary supports scalar function exports, including interfaces.
use adapters::*;
mod adapters;
#[cfg(suss_host)]
pub mod driver;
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
mod imports;
mod interface_exports;
mod list_schema;
mod lists;
#[cfg(suss_host)]
mod optimize;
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
    Generic(wit_parser::TypeId),
}
impl Boundary {
    fn flat(self, resolve: &Resolve) -> Vec<ValType> {
        match self {
            Self::Scalar(ty) => vec![ty.core()],
            Self::Option(ty) => vec![ValType::I32, ty.core()],
            Self::String | Self::List(_) => vec![ValType::I32, ValType::I32],
            Self::StringOption => vec![ValType::I32; 3],
            Self::Generic(id) => composite::flat(resolve, Type::Id(id)),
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
                let index = registry.add(Type::Id(id)).expect("validated WIT value");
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
        return scalar(resolve, ty).map(Boundary::Scalar);
    }
    Err(error("WIT boundary alias nesting exceeds 64"))
}

fn generic_boundary(resolve: &Resolve, ty: Type, resources: bool) -> Result<Boundary, Diagnostic> {
    let Type::Id(id) = ty else {
        return Err(error("Expected a resolved WIT composite type"));
    };
    let mut registry = composite::Registry::new(resolve);
    if resources {
        registry = registry.permit_resources();
    }
    registry.add(ty)?;
    Ok(Boundary::Generic(id))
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

pub(crate) fn resource_api_symbols(
    resolve: &Resolve,
    world: WorldId,
) -> Result<Vec<Symbol>, Diagnostic> {
    Ok(
        if let Some(plan) = resources::Plan::selected(resolve, world)? {
            plan.operations()
                .into_iter()
                .map(|name| Symbol::namespaced("suss.resource", name))
                .collect()
        } else {
            Vec::new()
        },
    )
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

/// Assemble explicitly mapped synchronous host calls with owned value codecs.
pub fn component_with_imports(
    fragments: &[PreparedFragment],
    resolve: &Resolve,
    world: WorldId,
    mappings: &[(String, Symbol)],
    import_mappings: &[(String, Symbol)],
    optimize: bool,
) -> Result<Vec<u8>, Diagnostic> {
    validate_import_boundary(resolve, world, import_mappings)?;
    let host_imports = if import_mappings.is_empty() {
        Vec::new()
    } else {
        imports::selected(resolve, world, import_mappings)?
    };
    let resource_plan = resources::Plan::selected(resolve, world)?;
    if (!host_imports.is_empty() || resource_plan.is_some()) && optimize {
        return Err(error(
            "Optimized synchronous import adapters remain unimplemented",
        ));
    }
    let last = fragments
        .last()
        .ok_or_else(|| error("AOT needs a prepared source fragment"))?;
    let selected = &resolve.worlds[world];
    let mut exports = Vec::new();
    let mut public_exports = Vec::new();
    let mut used = std::collections::BTreeSet::new();
    let mut add_function =
        |name: String, function: &wit_parser::Function| -> Result<u32, Diagnostic> {
            let matching = mappings
                .iter()
                .filter(|(export, _)| export == &name)
                .collect::<Vec<_>>();
            if matching.len() != 1 {
                return Err(error(format!(
                    "WIT export {name} needs exactly one explicit Suss var mapping"
                )));
            }
            used.insert(name.clone());
            let global = last
                .environment
                .resolve(Phase::Runtime, &matching[0].1, 0..0)?
                .global()
                .clone();
            let index = exports.len() as u32;
            let params = function
                .params
                .iter()
                .map(|param| {
                    Ok((
                        param.name.clone(),
                        boundary(resolve, param.ty, resource_plan.is_some())?,
                    ))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let indirect_params = if params
                .iter()
                .map(|(_, ty)| ty.flat(resolve).len())
                .sum::<usize>()
                > Resolve::MAX_FLAT_PARAMS
            {
                Some(parameters::Layout::new(resolve, function)?)
            } else {
                None
            };
            exports.push(Export {
                name,
                wit: function.clone(),
                global,
                params,
                indirect_params,
                result: function
                    .result
                    .map(|ty| boundary(resolve, ty, resource_plan.is_some()))
                    .transpose()?,
                asynchronous: function.kind == FunctionKind::AsyncFreestanding,
            });
            Ok(index)
        };
    for (key, item) in &selected.exports {
        // Upstream resolution supplies the exact selected alias or package /
        // interface / version; never reconstruct it from unqualified names.
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(function) => {
                let index = add_function(name.clone(), function)?;
                public_exports.push(PublicExport::Function { name, index });
            }
            WorldItem::Interface {
                id, external_id, ..
            } => {
                let interface = &resolve.interfaces[*id];
                let mut functions = Vec::new();
                for (function_name, function) in &interface.functions {
                    let index = add_function(format!("{name}#{function_name}"), function)?;
                    functions.push((function_name.clone(), index));
                }
                public_exports.push(PublicExport::Interface {
                    name,
                    implements: resolve.implements_value(key, item),
                    external_id: external_id.clone(),
                    types: interface
                        .types
                        .iter()
                        .map(|(name, ty)| (name.clone(), *ty))
                        .collect(),
                    functions,
                });
            }
            WorldItem::Type { .. } => {
                return Err(error("Portable AOT type exports remain unimplemented"));
            }
        }
    }
    if mappings.iter().any(|(name, _)| !used.contains(name)) {
        return Err(error("Unknown WIT export mapping"));
    }
    let mut registry = composite::Registry::new(resolve);
    if resource_plan.is_some() {
        registry = registry.permit_resources();
    }
    for export in &exports {
        for ty in export.params.iter().map(|(_, ty)| *ty).chain(export.result) {
            if let Boundary::Generic(id) = ty {
                registry.add(Type::Id(id))?;
            }
        }
    }
    let import_globals = host_imports
        .iter()
        .map(|import| {
            last.environment
                .resolve(Phase::Runtime, &import.source, 0..0)
                .map(|value| value.global().clone())
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let resource_bindings = if let Some(plan) = &resource_plan {
        plan.operations()
            .into_iter()
            .map(|name| {
                last.environment
                    .resolve(
                        Phase::Runtime,
                        &Symbol::namespaced("suss.resource", name),
                        0..0,
                    )
                    .map(|value| value.global().clone())
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
    } else {
        vec![]
    };
    let resource_count = resource_plan
        .as_ref()
        .map_or(0, |plan| plan.resources.len() as u32);
    for import in &host_imports {
        for ty in import
            .wit
            .params
            .iter()
            .map(|p| p.ty)
            .chain(import.wit.result)
        {
            registry.add(ty)?;
        }
    }
    let generic_schema = !registry.nodes.is_empty();
    // Compile the design's tagged option schema through the ordinary source
    // pipeline, preserving nominal persistent-vector and keyword identities.
    // This fragment has no definitions or user macro expansion.
    let option_schema = exports.iter().any(|export| {
        export.params.iter().any(|(_, ty)| ty.optional())
            || export.result.is_some_and(Boundary::optional)
    });
    let list_schema = exports.iter().any(|export| {
        export.params.iter().any(|(_, ty)| ty.list().is_some())
            || export.result.is_some_and(|ty| ty.list().is_some())
    });
    let mut fragments = fragments.to_vec();
    if option_schema {
        fragments.push(super::prepare_privileged_fragment(
            r#"(let [identical suss.core/identical?
                        make-array suss.core/array get-array suss.core/aget
                        vector-class suss.core/PersistentVector
                        keyword-class suss.core/Keyword
                        root (.-EMPTY_NODE suss.core/PersistentVector)
                        none [:none] some-tag :some]
                (fn [lifting value]
                    (if lifting
                        (if (identical nil value) none
                            (new vector-class nil 2 5 root (make-array some-tag value) nil))
                        (if (suss.core/instance? vector-class value)
                            (let [length (.-cnt value) tail (.-tail value)]
                                (if (if (identical length 1) true (identical length 2))
                                    (let [tag (get-array tail 0)]
                                        (if (if (suss.core/instance? keyword-class tag)
                                                (identical nil (.-ns tag)) false)
                                            (if (identical length 1)
                                                (if (identical (.-name tag) "none") nil
                                                    (throw "WIT option requires [:none] or [:some value]"))
                                                (if (identical (.-name tag) "some")
                                                    (let [payload (get-array tail 1)]
                                                        (if (identical nil payload)
                                                            (throw "WIT scalar option payload cannot be nil")
                                                            payload))
                                                    (throw "WIT option requires [:none] or [:some value]")))
                                            (throw "WIT option requires [:none] or [:some value]")))
                                    (throw "WIT option requires [:none] or [:some value]")))
                            (throw "WIT option requires [:none] or [:some value]")))))"#,
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    if list_schema {
        fragments.push(super::prepare_privileged_fragment(
            list_schema::SOURCE,
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    if generic_schema {
        fragments.push(super::prepare_privileged_fragment(
            &registry.source(),
            &fragments[0].environment,
            Phase::Runtime,
        )?);
    }
    // Reject every artifact before assembling any initialization start function.
    let mut source_manifests = Vec::with_capacity(fragments.len());
    for fragment in &mut fragments {
        runtime_abi::verify_artifact(&fragment.wasm, &runtime_abi::Manifest::default())
            .map_err(error)?;
        source_manifests.push(
            artifact_identity::verify(
                &fragment.wasm,
                artifact_identity::Expected {
                    phase: Some(Phase::Runtime),
                    ..Default::default()
                },
            )
            .map_err(error)?,
        );
        fragment.wasm = artifact_identity::without_identity(&fragment.wasm).map_err(error)?;
    }
    let source_provenance = provenance::encode(&source_manifests).map_err(error)?;
    let cells = fragments
        .iter()
        .flat_map(|fragment| fragment.cells.iter().cloned())
        .collect::<Vec<_>>();
    let bindings = core_bindings::compile_with_cells(Phase::Runtime, &cells)?;
    let has_host_adapter = !host_imports.is_empty() || resource_plan.is_some();
    let has_memory = has_host_adapter || exports.iter().any(Export::uses_memory);
    let initialization = super::initialization::Plan::new(
        &fragments,
        usize::from(option_schema) + usize::from(list_schema) + usize::from(generic_schema),
    )?;
    let load_count = u32::from(initialization.module.is_some());
    let adapter = adapter(
        &exports,
        &initialization.names,
        option_schema,
        list_schema,
        &registry,
        &host_imports,
        &import_globals,
        resource_plan.as_ref(),
        &resource_bindings,
        AdapterInitialization::Source,
    )?;
    let asynchronous = exports
        .iter()
        .filter(|export| export.asynchronous)
        .collect::<Vec<_>>();
    let fragment_links = fragment_links(fragments.iter())?;
    let local_ordinals = resource_plan
        .as_ref()
        .map_or_else(Vec::new, |p| p.local_ordinals());
    let local_count = local_ordinals.len() as u32;
    let local_layout = u32::from(local_count != 0);
    let mut component = Component::new();
    if local_count != 0 {
        // Instantiate storage/destructors before declaring local resource types.
        // The source adapter can then import resource.new/rep/drop without a
        // mutable destructor shim or a hole during Runtime initialization.
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &runtime_abi::module(),
        });
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &resources::backing_module(&local_ordinals),
        });
        let mut early = InstanceSection::new();
        early.instantiate(0, std::iter::empty::<(&str, ModuleArg)>());
        early.instantiate(1, [("suss.runtime", ModuleArg::Instance(0))]);
        component.section(&early);
        let mut aliases = ComponentAliasSection::new();
        for ordinal in &local_ordinals {
            aliases.alias(Alias::CoreInstanceExport {
                instance: 1,
                kind: ExportKind::Func,
                name: &format!("destructor.{ordinal}"),
            });
        }
        component.section(&aliases);
    }
    let randomness = random::Capability::selected(resolve, world)?;
    let random_count = u32::from(randomness.is_some());
    if !host_imports.is_empty() && randomness.is_some() {
        return Err(error(
            "Mixed automatic randomness and explicit host import mappings remain unimplemented",
        ));
    }
    let host_count = host_imports.len() as u32;
    let component_function_base = random_count + host_count;
    let mut resolved_types = super::command::shape::Types::new(resolve);
    for (index, ordinal) in local_ordinals.iter().enumerate() {
        resolved_types.define_resource(
            &mut component,
            resource_plan.as_ref().unwrap().resources[*ordinal as usize].id,
            index as u32,
        );
    }

    let (interface_imports, mut host_functions, mut next_host_function) =
        imports::encode_interfaces(
            resolve,
            world,
            &host_imports,
            &mut component,
            &mut resolved_types,
        )?;
    let imported_instance_count = random_count + interface_imports;
    let random_type = randomness
        .as_ref()
        .map(|capability| capability.encode(resolve, &mut resolved_types))
        .transpose()?;
    encode_root_types(
        resolve,
        Some(world),
        &host_imports
            .iter()
            .map(|import| &import.wit)
            .collect::<Vec<_>>(),
        &selected
            .exports
            .values()
            .filter_map(|item| match item {
                WorldItem::Function(function) => Some(function),
                _ => None,
            })
            .collect::<Vec<_>>(),
        &mut component,
        &mut resolved_types,
    )?;
    let mut public_types = std::collections::BTreeMap::new();
    for export in &public_exports {
        if let PublicExport::Interface {
            types, functions, ..
        } = export
        {
            for id in interface_exports::named_types(resolve, types, functions, &exports) {
                public_types.insert(id, resolved_types.named(id)?);
            }
        }
    }
    let mut function_types = Vec::new();
    let mut result_types = Vec::new();
    for export in &exports {
        result_types.push(
            export
                .wit
                .result
                .map(|ty| resolved_types.value(ty))
                .transpose()?,
        );
        // Export capability checks already selected the lifetime adapter for
        // synchronous resource members. Keep their resolved implicit receivers
        // while leaving the command encoder's unadapted-member guard intact.
        function_types.push(resolved_types.resolved_function(&export.wit)?);
    }
    let host_types = host_imports
        .iter()
        .filter(|import| import.interface.is_none())
        .map(|import| resolved_types.function(&import.wit))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    resolved_types.flush(&mut component);
    if let (Some(capability), Some(ty)) = (&randomness, random_type) {
        let mut imports = ComponentImportSection::new();
        imports.import(
            component_name(
                &capability.name,
                capability.implements.as_deref(),
                capability.external_id.as_deref(),
            ),
            ComponentTypeRef::Instance(ty),
        );
        component.section(&imports);
        let mut aliases = ComponentAliasSection::new();
        aliases.alias(Alias::InstanceExport {
            instance: interface_imports,
            kind: ComponentExportKind::Func,
            name: "get-random-u64",
        });
        component.section(&aliases);
        let mut lower = CanonicalFunctionSection::new();
        lower.lower(0, std::iter::empty::<CanonicalOption>());
        component.section(&lower);
    }
    if !host_imports.is_empty() {
        let mut imports = ComponentImportSection::new();
        for ((ordinal, import), ty) in host_imports
            .iter()
            .enumerate()
            .filter(|(_, import)| import.interface.is_none())
            .zip(host_types)
        {
            imports.import(
                component_name(&import.name, None, import.wit.external_id.as_deref()),
                ComponentTypeRef::Func(ty),
            );
            host_functions[ordinal] = Some(next_host_function);
            next_host_function += 1;
        }
        component.section(&imports);
    }
    debug_assert_eq!(next_host_function, host_count);
    let mut modules = std::iter::once(("suss.runtime".to_owned(), runtime_abi::module()))
        .chain(std::iter::once((
            "suss.bindings.runtime".to_owned(),
            bindings.wasm,
        )))
        .chain(
            fragments
                .iter()
                .enumerate()
                .map(|(index, fragment)| (format!("suss.fragment.{index}"), fragment.wasm.clone())),
        )
        .chain(
            initialization
                .module
                .iter()
                .map(|module| (super::initialization::MODULE.to_owned(), module.clone())),
        )
        .chain(std::iter::once(("suss.aot".to_owned(), adapter)))
        .collect::<Vec<_>>();
    // ADR-0005 (#357): optimizing merges these into one module, which keeps
    // only the adapter's exports and imports only the allocator, if any.
    if optimize {
        #[cfg(suss_host)]
        {
            // A merged module has one name, so a fragment's link and slot
            // imports name their definer's fragment instead.
            for (index, links) in fragment_links.iter().enumerate() {
                if !links.is_empty() {
                    let module = &mut modules[2 + index].1;
                    *module = optimize::rename_import_modules(module, |name| {
                        links
                            .get(name)
                            .map(|definer| format!("suss.fragment.{definer}"))
                    })?;
                }
            }
            if randomness.is_some() {
                // wasm-merge preserves this instantiation/start order.
                modules.insert(1, ("suss.random.wire".to_owned(), random::wire()));
            }
            modules = vec![("suss.aot".to_owned(), optimize::merge(&modules)?)];
        }
        #[cfg(not(suss_host))]
        return Err(error("--optimize needs the native compiler host"));
    }
    // Module and instance indices of the two layouts. Unoptimized: runtime,
    // bindings, fragments, adapter, then the allocator and bridge modules;
    // the allocator's instance precedes the adapter's. Optimized: the merged
    // module stands for all of the first group.
    let separate = modules.len() > 1;
    let adapter_module = modules.len() as u32 - 1 + local_layout;
    let wire_module = if separate && randomness.is_some() {
        let index = modules.len() as u32 + local_layout;
        modules.push(("suss.random.wire".to_owned(), random::wire()));
        Some(index)
    } else {
        None
    };
    let memory_module = modules.len() as u32 + local_layout;
    let bridge_module = memory_module + u32::from(has_memory);
    for (_, module) in modules.iter().skip(local_layout as usize) {
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: module,
        });
    }
    if has_memory {
        let memory = super::command::memory::module();
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &memory,
        });
    }
    if !asynchronous.is_empty() {
        let bridge = async_adapter(&asynchronous, has_memory, &registry);
        component.section(&RawSection {
            id: ComponentSectionId::CoreModule.into(),
            data: &bridge,
        });
    }
    let mut instances = InstanceSection::new();
    let mut args = vec![];
    if randomness.is_some() {
        instances.export_items([("word", ExportKind::Func, local_count)]);
    }
    // Imported provider instance, followed by the runtime and its installer.
    let runtime_instance = if local_count != 0 { 0 } else { random_count };
    let bindings_instance = 1 + 2 * random_count + local_layout;
    let fragment_instance = 2 + 2 * random_count + local_layout;
    if separate {
        if local_count == 0 {
            instances.instantiate(0, std::iter::empty::<(&str, ModuleArg)>());
        }
        if let Some(wire) = wire_module {
            instances.instantiate(
                wire,
                [
                    ("suss.random", ModuleArg::Instance(2 * local_layout)),
                    ("suss.runtime", ModuleArg::Instance(runtime_instance)),
                ],
            );
        }
        instances.instantiate(
            1 + local_layout,
            [("suss.runtime", ModuleArg::Instance(runtime_instance))],
        );
        for (index, links) in fragment_links.iter().enumerate() {
            let mut args = vec![
                (
                    "suss.runtime".to_owned(),
                    ModuleArg::Instance(runtime_instance),
                ),
                (
                    "suss.bindings.runtime".to_owned(),
                    ModuleArg::Instance(bindings_instance),
                ),
            ];
            args.extend(links.iter().map(|(module, definer)| {
                (
                    module.clone(),
                    ModuleArg::Instance(fragment_instance + *definer as u32),
                )
            }));
            instances.instantiate(2 + index as u32 + local_layout, args);
        }
        if load_count != 0 {
            let load = 2 + fragments.len() as u32 + local_layout;
            instances.instantiate(
                load,
                initialization.arguments(runtime_instance, bindings_instance, fragment_instance),
            );
            args.push((
                super::initialization::MODULE.to_owned(),
                ModuleArg::Instance(fragment_instance + fragments.len() as u32),
            ));
        }
        args.push((
            "suss.runtime".to_owned(),
            ModuleArg::Instance(runtime_instance),
        ));
        args.push((
            "suss.bindings.runtime".to_owned(),
            ModuleArg::Instance(bindings_instance),
        ));
        args.extend((0..fragments.len()).map(|index| {
            (
                format!("suss.fragment.{index}"),
                ModuleArg::Instance(fragment_instance + index as u32),
            )
        }));
    }
    if !separate && randomness.is_some() {
        args.push(("suss.random".to_owned(), ModuleArg::Instance(0)));
    }
    if local_count != 0 {
        args.push(("suss.resource.backing".to_owned(), ModuleArg::Instance(1)));
    }
    let first_own = if separate {
        fragment_instance + fragments.len() as u32 + load_count
    } else {
        random_count
    };
    if has_memory {
        instances.instantiate(memory_module, std::iter::empty::<(&str, ModuleArg)>());
        args.push(("suss.memory".to_owned(), ModuleArg::Instance(first_own)));
    }
    let adapter_instance = first_own + u32::from(has_memory) + u32::from(has_host_adapter);
    if !has_host_adapter {
        instances.instantiate(adapter_module, args);
        component.section(&instances);
        // Memory must be aliased before canonical task-return uses Unicode results.
        // Alias realloc first so its core function index is stable across sync/async.
        let mut memory_aliases = ComponentAliasSection::new();
        if has_memory
            || exports
                .iter()
                .any(|export| export.result.is_some_and(|ty| ty.indirect_result(resolve)))
        {
            memory_aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance,
                kind: ExportKind::Memory,
                name: "suss.canonical.memory",
            });
        }
        if has_memory {
            memory_aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance - 1,
                kind: ExportKind::Func,
                name: "cabi_realloc",
            });
        }
        if !memory_aliases.is_empty() {
            component.section(&memory_aliases);
        }
    } else {
        // Canon lower needs memory/realloc before the adapter start function
        // can call a provider during guest source initialization.
        component.section(&instances);
        let mut aliases = ComponentAliasSection::new();
        aliases.alias(Alias::CoreInstanceExport {
            instance: first_own,
            kind: ExportKind::Memory,
            name: "memory",
        });
        aliases.alias(Alias::CoreInstanceExport {
            instance: first_own,
            kind: ExportKind::Func,
            name: "cabi_realloc",
        });
        component.section(&aliases);
        let mut lowered = CanonicalFunctionSection::new();
        for function in &host_functions {
            lowered.lower(
                function.expect("resolved host function index"),
                [
                    CanonicalOption::Memory(0),
                    CanonicalOption::Realloc(local_count + random_count),
                    CanonicalOption::UTF16,
                ],
            );
        }
        component.section(&lowered);
        let mut drops = CanonicalFunctionSection::new();
        if let Some(plan) = &resource_plan {
            for resource in &plan.resources {
                drops.resource_drop(
                    resolved_types
                        .existing(resource.id)
                        .ok_or_else(|| error("Resource provider type identity is missing"))?,
                );
            }
        }
        if resource_count != 0 {
            component.section(&drops);
        }
        let mut installed = InstanceSection::new();
        let mut provider_functions = host_imports
            .iter()
            .enumerate()
            .map(|(index, import)| {
                (
                    import.name.clone(),
                    ExportKind::Func,
                    local_count + random_count + 1 + index as u32,
                )
            })
            .collect::<Vec<_>>();
        provider_functions.extend((0..resource_count).map(|i| {
            (
                resources::drop_name(i as usize),
                ExportKind::Func,
                local_count + random_count + 1 + host_count + i,
            )
        }));
        if !local_ordinals.is_empty() {
            let first = local_count + random_count + 1 + host_count + resource_count;
            let mut intrinsics = CanonicalFunctionSection::new();
            for (index, ordinal) in local_ordinals.iter().enumerate() {
                let ty = resolved_types
                    .existing(resource_plan.as_ref().unwrap().resources[*ordinal as usize].id)
                    .expect("local type declared");
                intrinsics.resource_new(ty);
                intrinsics.resource_rep(ty);
                provider_functions.push((
                    resources::new_name(*ordinal),
                    ExportKind::Func,
                    first + 2 * index as u32,
                ));
                provider_functions.push((
                    resources::rep_name(*ordinal),
                    ExportKind::Func,
                    first + 2 * index as u32 + 1,
                ));
            }
            component.section(&intrinsics);
        }
        installed.export_items(provider_functions);
        args.push((
            "suss.host".to_owned(),
            ModuleArg::Instance(adapter_instance - 1),
        ));
        installed.instantiate(adapter_module, args);
        component.section(&installed);
    }
    let completion_base =
        3 * local_count + random_count + host_count + resource_count + u32::from(has_memory);
    // Task-return builtins precede bridge instantiation, so the bridge can call
    // the canonical completion operation directly without a mutable shim.
    let mut completion = CanonicalFunctionSection::new();
    for (index, export) in exports.iter().enumerate() {
        if export.asynchronous {
            // task.return takes the flattened result as parameters; a scalar
            // option is a tag and payload, not the adapter's return pointer.
            let string_boundary = export.params.iter().any(|(_, ty)| ty.uses_strings(resolve))
                || export.result.is_some_and(|ty| ty.uses_strings(resolve));
            // Pinned task-return checks encoding against the lifted export even
            // for scalar/void results whose inputs required Unicode lowering.
            let mut options = vec![];
            if string_boundary {
                options.push(CanonicalOption::UTF16);
            }
            if export.result.is_some_and(Boundary::uses_memory) {
                options.push(CanonicalOption::Memory(0));
            }
            completion.task_return(result_types[index], options);
        }
    }
    let bridge_instance = if asynchronous.is_empty() {
        None
    } else {
        component.section(&completion);
        let mut bridge_instances = InstanceSection::new();
        bridge_instances.export_items(asynchronous.iter().enumerate().map(|(index, export)| {
            (
                export.name.as_str(),
                ExportKind::Func,
                completion_base + index as u32,
            )
        }));
        bridge_instances.instantiate(
            bridge_module,
            [
                ("suss.aot", ModuleArg::Instance(adapter_instance)),
                ("suss.completion", ModuleArg::Instance(adapter_instance + 1)),
            ],
        );
        component.section(&bridge_instances);
        Some(adapter_instance + 2)
    };
    let mut aliases = ComponentAliasSection::new();
    let mut canonical = CanonicalFunctionSection::new();
    let mut public = ComponentExportSection::new();
    let mut exported_instances = ComponentInstanceSection::new();
    let mut nested_interfaces = Vec::new();
    let mut core_function = completion_base + asynchronous.len() as u32;
    let callback = bridge_instance.map(|instance| {
        aliases.alias(Alias::CoreInstanceExport {
            instance,
            kind: ExportKind::Func,
            name: "callback",
        });
        let index = core_function;
        core_function += 1;
        index
    });
    let mut asynchronous_index = 0;
    for (index, export) in exports.iter().enumerate() {
        let entry_name = if export.asynchronous {
            let name = format!("entry.{asynchronous_index}");
            asynchronous_index += 1;
            name
        } else {
            export.name.clone()
        };
        aliases.alias(Alias::CoreInstanceExport {
            instance: if export.asynchronous {
                bridge_instance.unwrap()
            } else {
                adapter_instance
            },
            kind: ExportKind::Func,
            name: &entry_name,
        });
        let entry = core_function;
        core_function += 1;
        let string_boundary = export.params.iter().any(|(_, ty)| ty.uses_strings(resolve))
            || export.result.is_some_and(|ty| ty.uses_strings(resolve));
        let mut options = vec![];
        if export.uses_memory() {
            options.extend([
                CanonicalOption::Memory(0),
                CanonicalOption::Realloc(local_count + random_count),
            ]);
            if string_boundary {
                options.push(CanonicalOption::UTF16);
            }
        } else if !export.asynchronous
            && export.result.is_some_and(|ty| ty.indirect_result(resolve))
        {
            options.push(CanonicalOption::Memory(0));
        }
        if export.asynchronous {
            options.extend([
                CanonicalOption::Async,
                CanonicalOption::Callback(callback.unwrap()),
            ]);
        } else if export.result.is_some_and(|ty| ty.needs_post(resolve)) {
            let post_name = format!("post.{}", export.name);
            aliases.alias(Alias::CoreInstanceExport {
                instance: adapter_instance,
                kind: ExportKind::Func,
                name: &post_name,
            });
            options.push(CanonicalOption::PostReturn(core_function));
            core_function += 1;
        }
        canonical.lift(entry, function_types[index], options);
    }
    for export in public_exports {
        match export {
            PublicExport::Function { name, index } => {
                public.export(
                    component_name(
                        &name,
                        None,
                        exports[index as usize].wit.external_id.as_deref(),
                    ),
                    ComponentExportKind::Func,
                    component_function_base + index,
                    None,
                );
            }
            PublicExport::Interface {
                name,
                implements,
                external_id,
                types,
                functions,
            } => {
                let index = imported_instance_count + exported_instances.len();
                if functions.iter().any(|(_, index)| {
                    !matches!(
                        exports[*index as usize].wit.kind,
                        FunctionKind::Freestanding | FunctionKind::AsyncFreestanding
                    )
                }) {
                    let (nested, arguments) = interface_exports::component(
                        resolve,
                        &types,
                        &functions,
                        &exports,
                        &public_types,
                        component_function_base,
                    )?;
                    exported_instances.instantiate(nested_interfaces.len() as u32, arguments);
                    nested_interfaces.push(nested);
                } else {
                    exported_instances.export_items(
                        types
                            .iter()
                            .map(|(name, id)| {
                                (
                                    component_name(name, None, None),
                                    ComponentExportKind::Type,
                                    public_types[id],
                                )
                            })
                            .chain(functions.iter().map(|(name, function)| {
                                (
                                    component_name(
                                        name,
                                        None,
                                        exports[*function as usize].wit.external_id.as_deref(),
                                    ),
                                    ComponentExportKind::Func,
                                    component_function_base + *function,
                                )
                            }))
                            .collect::<Vec<_>>(),
                    );
                }
                public.export(
                    component_name(&name, implements.as_deref(), external_id.as_deref()),
                    ComponentExportKind::Instance,
                    index,
                    None,
                );
            }
        }
    }
    component.section(&aliases).section(&canonical);
    for nested in &nested_interfaces {
        component.section(&NestedComponentSection(nested));
    }
    component.section(&exported_instances).section(&public);
    component.section(&CustomSection {
        name: std::borrow::Cow::Borrowed(provenance::SECTION),
        data: std::borrow::Cow::Owned(source_provenance),
    });
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .map_err(|failure| error(format!("Invalid portable AOT component: {failure}")))?;
    Ok(bytes)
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
