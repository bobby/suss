//! Selected future and stream declarations and their canonical payload restrictions.
//!
//! An endpoint can retain a payload beyond the call that transfers the endpoint.
//! A borrowed resource view cannot acquire that lifetime. Check the complete
//! selected graph, including unused declarations, before Source Macro effects.
use super::{Diagnostic, error};
use wit_parser::{Handle, LiveTypes, Resolve, Type, TypeDefKind, WorldId};

pub(crate) fn validate_selected(resolve: &Resolve, world: WorldId) -> Result<(), Diagnostic> {
    let mut selected = LiveTypes::default();
    selected.add_world(resolve, world);
    for id in selected.iter() {
        let (kind, payload) = match resolve.types[id].kind {
            TypeDefKind::Future(Some(Type::Id(payload))) => ("future", payload),
            TypeDefKind::Stream(Some(Type::Id(payload))) => ("stream", payload),
            _ => continue,
        };
        let mut reachable = LiveTypes::default();
        reachable.add_type_id(resolve, payload);
        if reachable.iter().any(|id| {
            matches!(
                resolve.types[id].kind,
                TypeDefKind::Handle(Handle::Borrow(_))
            )
        }) {
            return Err(error(format!(
                "WIT {kind} payloads cannot retain borrowed resource views"
            )));
        }
    }
    Ok(())
}

/// Aliases share a private schema tag. The canonical ABI is structural,
/// but v2 needs the exact record constructor on every nested read and write.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Primitive(String),
    Owner(usize),
    Record(usize),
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
fn key(resolve: &Resolve, ty: Type, depth: usize, nominal: bool) -> Result<Key, Diagnostic> {
    if depth >= 64 {
        return Err(error("WIT endpoint payload nesting exceeds 64"));
    }
    let Type::Id(id) = ty else {
        return Ok(Key::Primitive(format!("{ty:?}")));
    };
    let child = |ty| key(resolve, ty, depth + 1, nominal);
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
        TypeDefKind::Record(_) if nominal => Key::Record(id.index()),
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
        TypeDefKind::Unknown => return Err(error("Unresolved WIT endpoint payload")),
    })
}
#[derive(Clone, Default)]
pub(crate) struct Schemas {
    /// One representative per source schema, in selected graph order.
    pub types: Vec<wit_parser::TypeId>,
    stream_start: usize,
    ordinals: std::collections::BTreeMap<wit_parser::TypeId, u32>,
}
impl Schemas {
    pub fn selected(resolve: &Resolve, world: WorldId, nominal: bool) -> Result<Self, Diagnostic> {
        validate_selected(resolve, world)?;
        let mut live = LiveTypes::default();
        live.add_world(resolve, world);
        let mut result = Self::default();
        let mut keys = std::collections::BTreeMap::new();
        // The drop table follows the same order as private owner tags.
        // Preserve the order of the selected graph within each protocol.
        let (futures, streams): (Vec<_>, Vec<_>) = live
            .iter()
            .filter(|id| {
                matches!(
                    resolve.types[*id].kind,
                    TypeDefKind::Future(_) | TypeDefKind::Stream(_)
                )
            })
            .partition(|id| matches!(resolve.types[*id].kind, TypeDefKind::Future(_)));
        for group in [futures, streams] {
            result.stream_start = result.types.len();
            for id in group {
                let identity = key(resolve, Type::Id(id), 0, nominal)?;
                let ordinal = *keys.entry(identity).or_insert_with(|| {
                    let ordinal = result.types.len() as u32;
                    result.types.push(id);
                    ordinal
                });
                result.ordinals.insert(id, ordinal);
            }
        }
        Ok(result)
    }
    pub fn futures(&self) -> &[wit_parser::TypeId] {
        &self.types[..self.stream_start]
    }
    pub fn streams(&self) -> &[wit_parser::TypeId] {
        &self.types[self.stream_start..]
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

pub(crate) fn stream_write_symbol() -> suss_reader::Symbol {
    suss_reader::Symbol::namespaced("suss.wit.stream", "write")
}

pub(crate) fn stream_read_symbol() -> suss_reader::Symbol {
    suss_reader::Symbol::namespaced("suss.wit.stream", "read")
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
    pub stream: bool,
    pub binding: usize,
    pub previous: bool,
    pub install: bool,
}
impl Transfer {
    pub fn payload(self, resolve: &Resolve) -> Option<Type> {
        match resolve.types[self.id].kind {
            TypeDefKind::Future(payload) | TypeDefKind::Stream(payload) => payload,
            _ => unreachable!(),
        }
    }
}
