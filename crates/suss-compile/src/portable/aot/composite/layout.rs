//! Resolve each WIT type once and share its layout across all adapters.
use super::aot::{self, Diagnostic, Scalar, error};
use std::collections::HashMap;
use wasm_encoder::ValType;
use wit_parser::abi::{FlatTypes, WasmType};
use wit_parser::{Int, Resolve, SizeAlign, Type, TypeDefKind};

#[derive(Clone)]
pub enum Shape {
    Scalar(Scalar),
    String,
    ErrorContext,
    Reader {
        id: wit_parser::TypeId,
    },
    Resource {
        id: wit_parser::TypeId,
        owned: bool,
    },
    Product {
        fields: Vec<(Option<String>, u32, usize)>,
        record: bool,
    },
    Variant {
        tag: Int,
        payload: u32,
        cases: Vec<(String, Option<usize>)>,
    },
    List {
        map: bool,
        element: usize,
        stride: u32,
    },
}

#[derive(Clone)]
pub struct Node {
    /// The resolved source declaration. Synthetic map pairs have no WIT ID.
    pub declaration: Option<wit_parser::TypeId>,
    /// Fixed lists share product layout, but retain numeric packed-array rules.
    pub fixed_element: Option<usize>,
    /// Enum keywords and flag sets use scalar canonical storage.
    pub symbols: Option<(bool, Vec<String>)>,
    pub shape: Shape,
    pub flat: Vec<ValType>,
    pub size: u32,
    pub align: u32,
    pub name: String,
    pub dynamic: bool,
}

pub struct Registry<'a> {
    pub resolve: &'a Resolve,
    sizes: SizeAlign,
    ids: HashMap<Type, usize>,
    resource_values: bool,
    pub nodes: Vec<Node>,
}

pub(super) fn tag_scalar(tag: Int) -> Scalar {
    match tag {
        Int::U8 => Scalar::U8,
        Int::U16 => Scalar::U16,
        Int::U32 => Scalar::U32,
        Int::U64 => Scalar::U64,
    }
}

fn normalized(resolve: &Resolve, mut ty: Type) -> Type {
    while let Type::Id(id) = ty {
        if let TypeDefKind::Type(next) = resolve.types[id].kind {
            ty = next;
        } else {
            break;
        }
    }
    ty
}

pub fn flat(resolve: &Resolve, ty: Type) -> Vec<ValType> {
    let mut storage = vec![WasmType::I32; 16];
    loop {
        let mut result = FlatTypes::new(&mut storage);
        if resolve.push_flat(&ty, &mut result) {
            return result
                .to_vec()
                .into_iter()
                .map(|ty| match ty {
                    WasmType::I32 | WasmType::Pointer | WasmType::Length => ValType::I32,
                    WasmType::I64 | WasmType::PointerOrI64 => ValType::I64,
                    WasmType::F32 => ValType::F32,
                    WasmType::F64 => ValType::F64,
                })
                .collect();
        }
        storage.resize(
            storage.len().checked_mul(2).expect("bounded WIT type size"),
            WasmType::I32,
        );
    }
}

impl<'a> Registry<'a> {
    pub fn new(resolve: &'a Resolve) -> Self {
        let mut sizes = SizeAlign::default();
        sizes.fill(resolve);
        Self {
            resolve,
            sizes,
            ids: HashMap::new(),
            resource_values: false,
            nodes: vec![],
        }
    }
    pub fn has_error_contexts(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| matches!(n.shape, Shape::ErrorContext))
    }
    pub fn permit_resources(mut self) -> Self {
        self.resource_values = true;
        self
    }
    pub fn index(&self, ty: Type) -> usize {
        self.ids[&normalized(self.resolve, ty)]
    }
    pub fn add(&mut self, ty: Type) -> Result<usize, Diagnostic> {
        self.add_at(ty, 0)
    }
    fn add_at(&mut self, ty: Type, depth: usize) -> Result<usize, Diagnostic> {
        if depth >= 64 {
            return Err(error("WIT composite nesting exceeds 64"));
        }
        let ty = normalized(self.resolve, ty);
        if let Some(index) = self.ids.get(&ty) {
            return Ok(*index);
        }
        let size = u32::try_from(self.sizes.size(&ty).size_wasm32())
            .map_err(|_| error("WIT value exceeds memory32"))?;
        let align = self.sizes.align(&ty).align_wasm32() as u32;
        let name = match ty {
            Type::Id(id) => self.resolve.types[id]
                .name
                .clone()
                .unwrap_or_else(|| self.resolve.types[id].kind.as_str().to_owned()),
            _ => format!("{ty:?}").to_lowercase(),
        };
        let mut symbols = None;
        let mut fixed_element = None;
        let shape = if ty == Type::ErrorContext {
            Shape::ErrorContext
        } else if ty == Type::String {
            Shape::String
        } else if let Ok(scalar) = aot::scalar(self.resolve, ty) {
            Shape::Scalar(scalar)
        } else if let Type::Id(id) = ty {
            match self.resolve.types[id].kind.clone() {
                TypeDefKind::Handle(handle) if self.resource_values => match handle {
                    wit_parser::Handle::Own(id) => Shape::Resource { id, owned: true },
                    wit_parser::Handle::Borrow(id) => Shape::Resource { id, owned: false },
                },
                TypeDefKind::Future(payload) | TypeDefKind::Stream(payload) if self.resource_values => {
                    if let Some(payload) = payload {
                        self.add_at(payload, depth + 1)?;
                    }
                    Shape::Reader { id }
                }
                TypeDefKind::Tuple(tuple) => {
                    if tuple.types.is_empty() {
                        return Err(error("WIT tuple requires at least one element"));
                    }
                    let offsets = self
                        .sizes
                        .field_offsets(tuple.types.iter())
                        .into_iter()
                        .map(|(offset, _)| offset.size_wasm32() as u32)
                        .collect::<Vec<_>>();
                    let mut fields = vec![];
                    for (ty, offset) in tuple.types.into_iter().zip(offsets) {
                        fields.push((None, offset, self.add_at(ty, depth + 1)?));
                    }
                    Shape::Product {
                        fields,
                        record: false,
                    }
                }
                TypeDefKind::Record(record) => {
                    if record.fields.is_empty() {
                        return Err(error("WIT record requires at least one field"));
                    }
                    let offsets = self
                        .sizes
                        .field_offsets(record.fields.iter().map(|field| &field.ty))
                        .into_iter()
                        .map(|(offset, _)| offset.size_wasm32() as u32)
                        .collect::<Vec<_>>();
                    let mut fields = vec![];
                    for (field, offset) in record.fields.into_iter().zip(offsets) {
                        fields.push((Some(field.name), offset, self.add_at(field.ty, depth + 1)?));
                    }
                    Shape::Product {
                        fields,
                        record: true,
                    }
                }
                TypeDefKind::Enum(enumeration) => {
                    if enumeration.cases.is_empty() {
                        return Err(error("WIT enum requires at least one case"));
                    }
                    let scalar = tag_scalar(enumeration.tag());
                    symbols = Some((
                        false,
                        enumeration
                            .cases
                            .into_iter()
                            .map(|case| case.name)
                            .collect(),
                    ));
                    Shape::Scalar(scalar)
                }
                TypeDefKind::Flags(flags) => {
                    let len = flags.flags.len();
                    if !(1..=32).contains(&len) {
                        return Err(error(
                            "Pinned canonical ABI requires between one and 32 flags",
                        ));
                    }
                    symbols = Some((
                        true,
                        flags.flags.into_iter().map(|flag| flag.name).collect(),
                    ));
                    Shape::Scalar(if len <= 8 {
                        Scalar::U8
                    } else if len <= 16 {
                        Scalar::U16
                    } else {
                        Scalar::U32
                    })
                }
                TypeDefKind::Variant(variant) => {
                    if variant.cases.is_empty() {
                        return Err(error("WIT variant requires at least one case"));
                    }
                    let tag = variant.tag();
                    let payload = self
                        .sizes
                        .payload_offset(tag, variant.cases.iter().map(|case| case.ty.as_ref()))
                        .size_wasm32() as u32;
                    let cases = variant
                        .cases
                        .into_iter()
                        .map(|case| {
                            Ok((
                                case.name,
                                case.ty.map(|ty| self.add_at(ty, depth + 1)).transpose()?,
                            ))
                        })
                        .collect::<Result<_, Diagnostic>>()?;
                    Shape::Variant {
                        tag,
                        payload,
                        cases,
                    }
                }
                TypeDefKind::Option(payload) => {
                    let offset = self
                        .sizes
                        .payload_offset(Int::U8, [Some(&payload)])
                        .size_wasm32() as u32;
                    Shape::Variant {
                        tag: Int::U8,
                        payload: offset,
                        cases: vec![
                            ("none".into(), None),
                            ("some".into(), Some(self.add_at(payload, depth + 1)?)),
                        ],
                    }
                }
                TypeDefKind::Result(result) => {
                    let offset = self
                        .sizes
                        .payload_offset(Int::U8, [result.ok.as_ref(), result.err.as_ref()])
                        .size_wasm32() as u32;
                    let ok = result.ok.map(|ty| self.add_at(ty, depth + 1)).transpose()?;
                    let err = result
                        .err
                        .map(|ty| self.add_at(ty, depth + 1))
                        .transpose()?;
                    Shape::Variant {
                        tag: Int::U8,
                        payload: offset,
                        cases: vec![("ok".into(), ok), ("err".into(), err)],
                    }
                }
                TypeDefKind::FixedLengthList(element, length) => {
                    if length == 0 {
                        return Err(error("WIT fixed-length list requires at least one element"));
                    }
                    let child = self.add_at(element, depth + 1)?;
                    fixed_element = Some(child);
                    let stride = self.nodes[child].size;
                    Shape::Product {
                        record: false,
                        fields: (0..length).map(|i| (None, i * stride, child)).collect(),
                    }
                }
                TypeDefKind::Map(key, value) => {
                    // Canonical maps may discard duplicate values. The pinned
                    // validator therefore forbids resource handles in values.
                    if let Type::Id(id) = value {
                        let mut live = wit_parser::LiveTypes::default();
                        live.add_type_id(self.resolve, id);
                        if live
                            .iter()
                            .any(|id| matches!(self.resolve.types[id].kind, TypeDefKind::Handle(_)))
                        {
                            return Err(error("WIT map values cannot contain resource handles"));
                        }
                    }
                    let key_id = self.add_at(key, depth + 1)?;
                    let value_id = self.add_at(value, depth + 1)?;
                    let types = [key, value];
                    let offsets = self.sizes.field_offsets(types.iter());
                    let layout = self.sizes.record(types.iter());
                    let stride = u32::try_from(layout.size.size_wasm32())
                        .map_err(|_| error("WIT map stride exceeds memory32"))?;
                    let element = self.nodes.len();
                    self.nodes.push(Node {
                        declaration: None,
                        fixed_element: None,
                        symbols: None,
                        shape: Shape::Product {
                            record: false,
                            fields: vec![
                                (None, 0, key_id),
                                (None, offsets[1].0.size_wasm32() as u32, value_id),
                            ],
                        },
                        flat: self.nodes[key_id]
                            .flat
                            .iter()
                            .chain(&self.nodes[value_id].flat)
                            .copied()
                            .collect(),
                        size: stride,
                        align: layout.align.align_wasm32() as u32,
                        name: format!("map-entry-{element}"),
                        dynamic: self.nodes[key_id].dynamic || self.nodes[value_id].dynamic,
                    });
                    Shape::List {
                        map: true,
                        element,
                        stride,
                    }
                }
                TypeDefKind::List(element) => {
                    let stride = u32::try_from(self.sizes.size(&element).size_wasm32())
                        .map_err(|_| error("WIT list stride exceeds memory32"))?;
                    Shape::List {
                        map: false,
                        element: self.add_at(element, depth + 1)?,
                        stride,
                    }
                }
                _ => {
                    return Err(error(format!(
                        "Portable AOT {} boundary adapters remain unimplemented",
                        aot::boundary_description(self.resolve, ty, 0)
                    )));
                }
            }
        } else {
            return Err(error(format!("Unsupported WIT value {ty:?}")));
        };
        let dynamic = match &shape {
            Shape::Scalar(_)
            | Shape::Resource { .. }
            | Shape::ErrorContext
            | Shape::Reader { .. } => false,
            Shape::String | Shape::List { .. } => true,
            Shape::Product { fields, .. } => fields
                .iter()
                .any(|(_, _, child)| self.nodes[*child].dynamic),
            Shape::Variant { cases, .. } => cases
                .iter()
                .any(|(_, child)| child.is_some_and(|id| self.nodes[id].dynamic)),
        };
        let index = self.nodes.len();
        self.nodes.push(Node {
            declaration: match ty {
                Type::Id(id) => Some(id),
                _ => None,
            },
            fixed_element,
            symbols,
            shape,
            flat: flat(self.resolve, ty),
            size,
            align,
            name,
            dynamic,
        });
        self.ids.insert(ty, index);
        Ok(index)
    }

    pub(super) fn packed(&self, element: usize) -> Option<(Scalar, u32)> {
        let node = &self.nodes[element];
        if node.symbols.is_some() {
            return None;
        }
        let Shape::Scalar(scalar) = node.shape else {
            return None;
        };
        let kind = match scalar {
            Scalar::S8 | Scalar::U8 => 0,
            Scalar::S16 => 1,
            Scalar::S32 => 2,
            Scalar::F32 => 3,
            Scalar::S64 => 4,
            Scalar::F64 => 5,
            _ => return None,
        };
        Some((scalar, kind))
    }
}
