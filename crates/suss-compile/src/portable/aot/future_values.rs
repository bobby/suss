//! Selected typed-future declarations and their canonical payload restrictions.
//!
//! A future can retain its payload beyond the call that transfers the endpoint.
//! A borrowed resource view cannot acquire that lifetime. Check the complete
//! selected graph, including unused declarations, before Source Macro effects.
use super::{Diagnostic, error};
use wit_parser::{Handle, LiveTypes, Resolve, Type, TypeDefKind, WorldId};

pub(crate) fn validate_selected(resolve: &Resolve, world: WorldId) -> Result<(), Diagnostic> {
    let mut selected = LiveTypes::default();
    selected.add_world(resolve, world);
    for id in selected.iter() {
        let TypeDefKind::Future(Some(Type::Id(payload))) = resolve.types[id].kind else {
            continue;
        };
        let mut reachable = LiveTypes::default();
        reachable.add_type_id(resolve, payload);
        if reachable.iter().any(|id| {
            matches!(
                resolve.types[id].kind,
                TypeDefKind::Handle(Handle::Borrow(_))
            )
        }) {
            return Err(error(
                "WIT future payloads cannot retain borrowed resource views",
            ));
        }
    }
    Ok(())
}

/// Canonical value types are structural except for resource identity. Equivalent
/// aliases share a private schema tag; distinct nominal resource payloads do not.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Primitive(String),
    Owner(usize),
    Product(bool, Vec<(String, Key)>),
    Variant(Vec<(String, Option<Key>)>),
    Option(Box<Key>),
    Result(Option<Box<Key>>, Option<Box<Key>>),
    Flags(Vec<String>),
    Enum(Vec<String>),
    List(Box<Key>),
    Fixed(Box<Key>, u32),
    Map(Box<Key>, Box<Key>),
    Future(Option<Box<Key>>),
    Stream(Option<Box<Key>>),
}
fn key(resolve: &Resolve, ty: Type, depth: usize) -> Result<Key, Diagnostic> {
    if depth >= 64 {
        return Err(error("WIT future payload nesting exceeds 64"));
    }
    let Type::Id(id) = ty else {
        return Ok(Key::Primitive(format!("{ty:?}")));
    };
    let child = |ty| key(resolve, ty, depth + 1);
    let optional = |ty: Option<Type>| ty.map(child).transpose().map(|v| v.map(Box::new));
    Ok(match &resolve.types[id].kind {
        TypeDefKind::Type(ty) => return child(*ty),
        TypeDefKind::Resource => Key::Owner(id.index()),
        TypeDefKind::Handle(Handle::Own(id)) => return child(Type::Id(*id)),
        TypeDefKind::Handle(Handle::Borrow(_)) => {
            return Err(error(
                "WIT future payloads cannot retain borrowed resource views",
            ));
        }
        TypeDefKind::Record(r) => Key::Product(
            true,
            r.fields
                .iter()
                .map(|f| Ok((f.name.clone(), child(f.ty)?)))
                .collect::<Result<_, Diagnostic>>()?,
        ),
        TypeDefKind::Tuple(t) => Key::Product(
            false,
            t.types
                .iter()
                .map(|t| Ok((String::new(), child(*t)?)))
                .collect::<Result<_, Diagnostic>>()?,
        ),
        TypeDefKind::Variant(v) => Key::Variant(
            v.cases
                .iter()
                .map(|c| Ok((c.name.clone(), c.ty.map(child).transpose()?)))
                .collect::<Result<_, Diagnostic>>()?,
        ),
        TypeDefKind::Option(t) => Key::Option(Box::new(child(*t)?)),
        TypeDefKind::Result(r) => Key::Result(optional(r.ok)?, optional(r.err)?),
        TypeDefKind::Enum(e) => Key::Enum(e.cases.iter().map(|c| c.name.clone()).collect()),
        TypeDefKind::Flags(f) => Key::Flags(f.flags.iter().map(|f| f.name.clone()).collect()),
        TypeDefKind::List(t) => Key::List(Box::new(child(*t)?)),
        TypeDefKind::FixedLengthList(t, n) => Key::Fixed(Box::new(child(*t)?), *n),
        TypeDefKind::Map(k, v) => Key::Map(Box::new(child(*k)?), Box::new(child(*v)?)),
        TypeDefKind::Future(t) => Key::Future(optional(*t)?),
        TypeDefKind::Stream(t) => Key::Stream(optional(*t)?),
        TypeDefKind::Unknown => return Err(error("Unresolved WIT future payload")),
    })
}
#[derive(Clone, Default)]
pub(crate) struct Schemas {
    /// One representative per structural schema, in selected graph order.
    pub types: Vec<wit_parser::TypeId>,
    ordinals: std::collections::BTreeMap<wit_parser::TypeId, u32>,
}
impl Schemas {
    pub fn selected(resolve: &Resolve, world: WorldId) -> Result<Self, Diagnostic> {
        validate_selected(resolve, world)?;
        let mut live = LiveTypes::default();
        live.add_world(resolve, world);
        let mut result = Self::default();
        let mut keys = std::collections::BTreeMap::new();
        for id in live
            .iter()
            .filter(|id| matches!(resolve.types[*id].kind, TypeDefKind::Future(_)))
        {
            let value = key(resolve, Type::Id(id), 0)?;
            let ordinal = if let Some(ordinal) = keys.get(&value) {
                *ordinal
            } else {
                let ordinal = result.types.len() as u32;
                result.types.push(id);
                keys.insert(value, ordinal);
                ordinal
            };
            result.ordinals.insert(id, ordinal);
        }
        Ok(result)
    }
    pub fn equivalent(
        &self,
        id: wit_parser::TypeId,
    ) -> impl Iterator<Item = wit_parser::TypeId> + '_ {
        let tag = self.ordinals[&id];
        self.ordinals
            .iter()
            .filter_map(move |(id, other)| (*other == tag).then_some(*id))
    }
    pub fn ordinal(&self, resolve: &Resolve, mut id: wit_parser::TypeId) -> Option<u32> {
        for _ in 0..64 {
            match resolve.types[id].kind {
                TypeDefKind::Type(Type::Id(next)) => id = next,
                _ => return self.ordinals.get(&id).copied(),
            }
        }
        None
    }
}

pub(crate) fn read_symbol() -> suss_reader::Symbol {
    suss_reader::Symbol::namespaced("suss.wit.future", "read")
}

pub(crate) fn write_symbol() -> suss_reader::Symbol {
    suss_reader::Symbol::namespaced("suss.wit.future", "write")
}

/// One journal per direction and payload schema. Dispatch always precedes
/// canonical allocation. Only the last overload installs a public binding.
#[derive(Clone, Copy)]
pub(crate) struct Transfer {
    pub id: wit_parser::TypeId,
    pub writer: bool,
    pub previous: bool,
    pub install: bool,
}
impl Transfer {
    pub fn payload(self, resolve: &Resolve) -> Option<Type> {
        let TypeDefKind::Future(payload) = resolve.types[self.id].kind else {
            unreachable!()
        };
        payload
    }
}
