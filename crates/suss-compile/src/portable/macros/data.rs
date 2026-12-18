//! Bounded native transport between reader forms and real compiled macro values.
//! Macro bodies execute in Wasm; this module constructs and reads nominal data.
use decode::*;
mod decode;
use collections::*;
mod collections;
use crate::portable::Diagnostic;
use crate::portable_session::{RuntimeNumber, Session, SessionHost, SessionError, SessionValue, CompilerRoot, runtime_number};
use std::{collections::BTreeMap, ops::Range, sync::Arc};
use suss_reader::forms::{Form, Kind};
use wasmtime::{AnyRef, AsContextMut, Rooted, StoreContextMut, Val};

mod borrowed_reader;
mod exception;
pub(crate) use exception::TransferredException;

pub(crate) fn normalized_reader_metadata(
    session: &mut SessionHost<'_>,
    form: &Form,
) -> Result<Vec<Form>, SessionError> {
    crate::portable::hir::reader_metadata_pairs_metered(form, &mut |work| {
        session.charge_host_work(work).map_err(|error| Diagnostic {
            span: form.span.clone(), message: error.to_string(),
        })
    }).map_err(SessionError::Compile)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Pattern,
    Uuid,
    Symbol,
    Keyword,
    List,
    EmptyList,
    Cons,
    IndexedSeq,
    PersistentVector,
    VectorNode,
    PersistentArrayMap,
    PersistentHashMap,
    PersistentHashSet,
    BitmapIndexedNode,
    ArrayNode,
    HashCollisionNode,
    NodeSeq,
    ArrayNodeSeq,
    MapEntry,
    KeySeq,
    PersistentArrayMapSeq,
    ChunkedSeq,
    LazySeq,
    ChunkedCons,
    ArrayChunk,
    PersistentQueue,
}
// One enumeration for bridge construction and initial bootstrap authority.
const SOURCE_CLASSES: [(&str, Class); 26] = [
    ("Pattern", Class::Pattern),
    ("UUID", Class::Uuid),
    ("Symbol", Class::Symbol),
    ("Keyword", Class::Keyword),
    ("List", Class::List),
    ("EmptyList", Class::EmptyList),
    ("Cons", Class::Cons),
    ("IndexedSeq", Class::IndexedSeq),
    ("PersistentVector", Class::PersistentVector),
    ("VectorNode", Class::VectorNode),
    ("PersistentArrayMap", Class::PersistentArrayMap),
    ("PersistentHashMap", Class::PersistentHashMap),
    ("PersistentHashSet", Class::PersistentHashSet),
    ("BitmapIndexedNode", Class::BitmapIndexedNode),
    ("ArrayNode", Class::ArrayNode),
    ("HashCollisionNode", Class::HashCollisionNode),
    ("NodeSeq", Class::NodeSeq),
    ("ArrayNodeSeq", Class::ArrayNodeSeq),
    ("MapEntry", Class::MapEntry),
    ("KeySeq", Class::KeySeq),
    ("PersistentArrayMapSeq", Class::PersistentArrayMapSeq),
    ("ChunkedSeq", Class::ChunkedSeq),
    ("LazySeq", Class::LazySeq),
    ("ChunkedCons", Class::ChunkedCons),
    ("ArrayChunk", Class::ArrayChunk),
    ("PersistentQueue", Class::PersistentQueue),
];

#[derive(Clone, Copy)]
pub(crate) enum MetadataShape {
    Symbol,
    List { empty: bool },
    Vector,
    Map { large: bool },
    Set,
}

#[derive(Clone, Copy)]
pub(crate) enum DisplayCollection {
    List,
    Vector,
    Map,
    Set,
    Queue,
}
#[derive(Clone, Copy)]
pub(crate) enum DisplayLeaf {
    Future(crate::portable_session::FutureStatus),
    StreamReader,
    StreamWriter,
    StreamEof,
}
impl DisplayLeaf {
    pub(crate) fn text(self) -> &'static str {
        use crate::portable_session::FutureStatus;
        match self {
            Self::Future(FutureStatus::Pending) => "#<future pending>",
            Self::Future(FutureStatus::Ready) => "#<future ready>",
            Self::Future(FutureStatus::Failed) => "#<future failed>",
            Self::Future(FutureStatus::Cancelled) => "#<future cancelled>",
            Self::StreamReader => "#<stream reader>",
            Self::StreamWriter => "#<stream writer>",
            Self::StreamEof => "#<stream eof>",
        }
    }
}
#[derive(Clone, Copy)]
struct DisplayCalls {
    future_is: wasmtime::Func,
    future_status: wasmtime::Func,
    stream_kind: wasmtime::Func,
}
impl DisplayCalls {
    fn read(
        self,
        store: &mut StoreContextMut<'_, ()>,
        value: Val,
    ) -> wasmtime::Result<Option<DisplayLeaf>> {
        let mut result = [Val::I32(0)];
        self.future_is.call(&mut *store, &[value], &mut result)?;
        if result[0].unwrap_i32() != 0 {
            self.future_status
                .call(&mut *store, &[value], &mut result)?;
            use crate::portable_session::FutureStatus;
            return Ok(Some(DisplayLeaf::Future(match result[0].unwrap_i32() {
                0 => FutureStatus::Pending,
                1 => FutureStatus::Ready,
                2 => FutureStatus::Failed,
                3 => FutureStatus::Cancelled,
                _ => return Err(error("Invalid nominal future status in display")),
            })));
        }
        self.stream_kind.call(&mut *store, &[value], &mut result)?;
        Ok(match result[0].unwrap_i32() {
            0 => None,
            1 => Some(DisplayLeaf::StreamReader),
            2 => Some(DisplayLeaf::StreamWriter),
            3 => Some(DisplayLeaf::StreamEof),
            _ => return Err(error("Invalid nominal stream kind in display")),
        })
    }
}
fn display_calls(session: &mut SessionHost<'_>) -> Result<DisplayCalls, SessionError> {
    let (future_is, future_status, stream_kind) = session.display_runtime_exports()?;
    Ok(DisplayCalls {
        future_is,
        future_status,
        stream_kind,
    })
}
pub(crate) fn display_leaf(
    session: &mut SessionHost<'_>,
    value: &SessionValue,
) -> Result<Option<DisplayLeaf>, SessionError> {
    if session.phase() == crate::portable::resolve::Phase::Macro { return Ok(None); }
    let calls = display_calls(session)?;
    session.inspect(value, |mut store, value| calls.read(&mut store, value))
}
trait DatumTarget: Sized {
    fn plain(form: Form) -> Self;
    fn collection(
        kind: DisplayCollection,
        items: Vec<Self>,
        span: Range<usize>,
        metadata: Vec<Form>,
    ) -> Self;
    fn opaque(leaf: DisplayLeaf) -> wasmtime::Result<Self>;
}
impl DatumTarget for Form {
    fn plain(form: Form) -> Self {
        form
    }
    fn collection(
        kind: DisplayCollection,
        items: Vec<Self>,
        span: Range<usize>,
        metadata: Vec<Form>,
    ) -> Self {
        Self {
            span: span.clone(),
            metadata,
            kind: match kind {
                DisplayCollection::List => Kind::List(items),
                DisplayCollection::Vector => Kind::Vector(items),
                DisplayCollection::Map => Kind::Map(items),
                DisplayCollection::Set => Kind::Set(items),
                // A queue is the `#queue [...]` literal it reads from.
                DisplayCollection::Queue => Kind::Tagged {
                    tag: suss_reader::Symbol::new("queue"),
                    form: Box::new(Self {
                        span,
                        metadata: vec![],
                        kind: Kind::Vector(items),
                    }),
                },
            },
        }
    }
    fn opaque(_: DisplayLeaf) -> wasmtime::Result<Self> {
        Err(error("Opaque runtime values are not macro syntax"))
    }
}
enum DecodedKind<T> {
    Plain(Kind),
    List(Vec<T>),
    Vector(Vec<T>),
    Map(Vec<T>),
    Set(Vec<T>),
    Queue(Vec<T>),
}

/// Captured canonical class roots remain valid through redefinition and GC.
/// A reset or another Store invalidates this bridge; construct a new one there.
// Captured native containers; their Wasm referents still require live checks.
struct BridgeCore {
    roots: Vec<CompilerRoot>,
    classes: BTreeMap<i64, (Class, CompilerRoot)>,
    constructors: BTreeMap<Class, usize>,
    factories: BTreeMap<&'static str, CompilerRoot>,
    // Runtime-interned keywords avoid repeated throwaway construction for
    // metadata keys. This bounded cache owns roots, not external value handles.
    keywords: std::sync::Mutex<BTreeMap<(Option<String>, String), wasmtime::OwnedRooted<AnyRef>>>,
}
#[derive(Clone)]
pub struct FormBridge {
    core: Arc<BridgeCore>,
    hash: CompilerRoot,
    key_test: CompilerRoot,
}

// Native transport roots are scoped to the current value transfer. They must
// never enter the compiler/linker's persistent evaluation constant pool.
#[derive(Clone, Copy)]
enum NativeFormValues<'a> {
    Disabled,
    Evaluation(u64),
    Transport { owner: u64, values: &'a BTreeMap<u64, SessionValue> },
}

impl FormBridge {
    fn construct(
        &self,
        session: &mut SessionHost<'_>,
        class: Class,
        arguments: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        let keyword = class == Class::Keyword;
        let class = &self.core.roots[self.core.constructors[&class]];
        let class = class.value(session)?;
        let value = session.data_construct(&class, arguments)?;
        // Keywords are interned, as guest construction interns them (#361).
        if keyword { session.data_keyword_intern(&value) } else { Ok(value) }
    }
    fn array(
        &self,
        session: &mut SessionHost<'_>,
        values: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        session.data_array(values)
    }
    fn object_array(
        &self,
        session: &mut SessionHost<'_>,
        values: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        session.data_object_array(values)
    }
    fn seed(
        &self,
        session: &mut SessionHost<'_>,
        name: &'static str,
    ) -> Result<SessionValue, SessionError> {
        self.core.factories[name].value(session)
    }
    pub(crate) fn with_form_metadata(
        &self,
        session: &mut SessionHost<'_>,
        shape: MetadataShape,
        value: &SessionValue,
        metadata: &SessionValue,
        set_items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        let class = match shape {
            MetadataShape::Set => return self.set_with_metadata(session, set_items, metadata),
            MetadataShape::Symbol => Class::Symbol,
            MetadataShape::List { empty: true } => Class::EmptyList,
            MetadataShape::List { empty: false } => Class::List,
            MetadataShape::Vector => Class::PersistentVector,
            MetadataShape::Map { large: false } => Class::PersistentArrayMap,
            MetadataShape::Map { large: true } => Class::PersistentHashMap,
        };
        let mut fields = session.data_fields(value)?;
        fields[if class == Class::Symbol { 4 } else { 0 }] = metadata.clone();
        self.construct(session,
            class,
            &fields.iter().collect::<Vec<_>>(),
        )
    }
    pub fn new(session: &mut SessionHost<'_>) -> Result<Self, SessionError> {
        if let Some(bridge) = session.captured_form_bridge() {
            let _budget = session.operation_budget_scope()?;
            // Constructors keep their authenticated original identities. A new
            // reader bridge captures its current hash/equality callbacks, as
            // before, so reader occurrences retain their observable effects.
            let hash = CompilerRoot::capture(&session.data_core_value("hash")?)?;
            let key_test = CompilerRoot::capture(&session.data_core_value("key-test")?)?;
            return Ok(Self { core: bridge.core.clone(), hash, key_test });
        }
        Self::capture(session, false)
    }
    pub(crate) fn capture_native(session: &mut SessionHost<'_>) -> Result<Self, SessionError> {
        Self::capture(session, true)
    }
    fn capture(session: &mut SessionHost<'_>, native: bool) -> Result<Self, SessionError> {
        let _budget = session.operation_budget_scope()?;
        let mut roots = Vec::new();
        let mut classes = BTreeMap::new();
        let mut constructors = BTreeMap::new();
        for (name, class) in SOURCE_CLASSES {
            let value = if native { session.data_core_root(name)? }
                else { session.eval(&format!("suss.core/{name}"))? };
            let id = session.inspect(&value, |mut store, value| {
                // A class constructor is a universal closure (ADR-0004) whose
                // environment is its descriptor.
                let closure = fields(&mut store, &value, 7)?;
                let descriptor = fields(
                    &mut store,
                    &closure[crate::runtime_abi::UNIVERSAL_ENVIRONMENT as usize],
                    6,
                )?;
                match descriptor[0] {
                    Val::I64(id) => Ok(id),
                    _ => Err(error("Invalid class descriptor identity")),
                }
            })?;
            let descriptor = session.data_descriptor(&value, true)?;
            if classes.insert(id, (class, CompilerRoot::capture(&descriptor)?)).is_some() {
                return Err(SessionError::Host(error(
                    "Duplicate macro data class identity",
                )));
            }
            constructors.insert(class, roots.len());
            roots.push(CompilerRoot::capture(&value)?);
        }
        let mut factories = BTreeMap::new();
        for (name, source) in [
            ("hash", "suss.core/hash"),
            ("key-test", "suss.core/key-test"),
            ("exception-message", "suss.core/ex-message"),
            ("exception-data", "suss.core/ex-data"),
            ("exception-cause", "suss.core/ex-cause"),
            // Empty literals lower to core's own EMPTY values; class
            // properties of built-in types are private to suss.core.
            ("empty-map", "{}"),
            ("empty-vector", "[]"),
            ("empty-set", "#{}"),
            ("empty-list", "()"),
            ("empty-queue", "#queue []"),
            ("into", "suss.core/into"),
            ("with-meta", "suss.core/with-meta"),
            ("lazy-sval", "suss.core/LazySeq"),
        ] {
            let value = if name == "lazy-sval" {
                let constructor = if native { session.data_core_root("LazySeq")? }
                    else { session.eval(source)? };
                session.data_object_method(&constructor, "sval")?
            } else if !native { session.eval(source)? }
            else if let Some(name) = source.strip_prefix("suss.core/") { session.data_core_root(name)? }
            else {
                let class = match name {
                    "empty-map" => "PersistentArrayMap", "empty-vector" => "PersistentVector",
                    "empty-set" => "PersistentHashSet", "empty-list" => "List", "empty-queue" => "PersistentQueue",
                    _ => return Err(error("Unknown canonical data factory").into()),
                };
                let constructor = session.data_core_root(class)?;
                session.data_static(&constructor, "EMPTY")?
            };
            factories.insert(name, CompilerRoot::capture(&value)?);
        }
        session.charge_host_work((std::mem::size_of::<BridgeCore>()
            + 2 * std::mem::size_of::<usize>()) as u64)?;
        let hash = factories.remove("hash").expect("captured hash callback");
        let key_test = factories.remove("key-test").expect("captured key callback");
        Ok(Self {
            core: Arc::new(BridgeCore { roots, classes, constructors, factories, keywords: Default::default() }),
            hash, key_test,
        })
    }
    fn check(&self, session: &mut SessionHost<'_>) -> Result<(), SessionError> {
        for root in &self.core.roots {
            root.check(session)?;
        }
        Ok(())
    }
    /// Recognize genuine source singletons by rooted identity. Payload shape,
    /// class spellings and numeric descriptor IDs never establish this fact.
    pub(crate) fn is_canonical_empty(
        &self, session: &mut SessionHost<'_>, value: &SessionValue,
    ) -> Result<bool, SessionError> {
        self.check(session)?;
        for name in ["empty-map", "empty-vector", "empty-set", "empty-list", "empty-queue"] {
            session.charge_host_work(1)?;
            let seed = self.core.factories[name].value(session)?;
            if session.values_identical(value, &seed)? { return Ok(true); }
        }
        Ok(false)
    }
    /// Native canonical data construction preserves sharing in analysis graphs.
    /// Inputs and factories are rooted in this Store; no source is interpreted.
    pub fn scalar(
        &self,
        session: &mut SessionHost<'_>,
        literal: &crate::portable::hir::Literal,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.data_scalar(literal)
    }
    pub fn map_values(
        &self,
        session: &mut SessionHost<'_>,
        entries: &[(SessionValue, SessionValue)],
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.map_values_inner(session, entries, entries.len() <= 8))
    }
    fn map_values_inner(
        &self,
        session: &mut SessionHost<'_>,
        entries: &[(SessionValue, SessionValue)],
        array_map: bool,
    ) -> Result<SessionValue, SessionError> {
        if array_map && entries.is_empty() {
            return self.seed(session,"empty-map");
        }
        // Bulk construction is original host code. Retained factories resolve
        // public class cells dynamically, so capturing their closures alone is
        // insufficient to keep compiler data canonical after core redefinition.
        let nil = self.scalar(session, &crate::portable::hir::Literal::Nil)?;
        let mut pairs: Vec<(u32, SessionValue, SessionValue)> = Vec::new();
        let mut hashes: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        let mut nil_value = None;
        let mut nil_index = 0;
        for (key, value) in entries {
            session.charge_host_work(1)?;
            session.inspect(value, |_, _| Ok(()))?;
            let is_nil = session.inspect(key, |mut store, key| Ok(absent(&mut store, &key)?))?;
            if is_nil {
                if nil_value.is_none() {
                    nil_index = pairs.len();
                }
                nil_value = Some(value.clone());
                continue;
            }
            // Array maps compare keys directly and do not call their hash
            // protocols. Preserve that observable behavior at the threshold.
            let hash = if array_map {
                0
            } else {
                let hash = session.invoke_compiler_root(&self.hash, &[key])?;
                session.inspect(&hash, |mut store, hash| {
                    let Some(value) = number(&mut store, &hash)? else {
                        return Err(error("Compiler map hash requires a numeric scalar"));
                    };
                    // ECMAScript ToUint32: truncation followed by modulo 2^32,
                    // with nonfinite numbers and signed zero mapped to zero.
                    Ok(if value.is_finite() {
                        value.trunc().rem_euclid(4_294_967_296.0) as u32
                    } else {
                        0
                    })
                })?
            };
            let mut existing = None;
            for index in hashes.entry(hash).or_default().iter().copied() {
                session.charge_host_work(1)?;
                let equal = if let Some(identifier) = self.identifier_key(session, key)? {
                    self.identifier_key(session, &pairs[index].1)?
                        .is_some_and(|other| other == identifier)
                } else {
                    let equal =
                        session.invoke_compiler_root(&self.key_test, &[key, &pairs[index].1])?;
                    session.inspect(&equal, |mut store, value| {
                        Ok(sentinel(&mut store, &value)? == Some(4))
                    })?
                };
                if equal {
                    existing = Some(index);
                    break;
                }
            }
            if let Some(index) = existing {
                pairs[index].2 = value.clone();
            } else {
                hashes.get_mut(&hash).unwrap().push(pairs.len());
                pairs.push((hash, key.clone(), value.clone()));
            }
        }
        let count = pairs.len() + usize::from(nil_value.is_some());
        let count = self.scalar(
            session,
            &crate::portable::hir::Literal::Long(count as i64),
        )?;
        if array_map {
            let mut data = pairs
                .iter()
                .flat_map(|(_, key, value)| [key, value])
                .collect::<Vec<_>>();
            if let Some(value) = &nil_value {
                data.splice(nil_index * 2..nil_index * 2, [&nil, value]);
            }
            let array = self.array(session, &data)?;
            self.construct(session,
                Class::PersistentArrayMap,
                &[&nil, &count, &array, &nil],
            )
        } else {
            let root = self.map_node(session, &pairs, 0, &nil)?;
            let has_nil = self.scalar(
                session,
                &crate::portable::hir::Literal::Bool(nil_value.is_some()),
            )?;
            self.construct(session,
                Class::PersistentHashMap,
                &[
                    &nil,
                    &count,
                    &root,
                    &has_nil,
                    nil_value.as_ref().unwrap_or(&nil),
                    &nil,
                ],
            )
        }
    }
    // Identifier equality is independent of metadata and live constructor
    // globals. Other user values retain the captured observable key-test path.
    fn identifier_key(
        &self,
        session: &mut SessionHost<'_>,
        value: &SessionValue,
    ) -> Result<Option<(Class, Vec<u16>)>, SessionError> {
        let interrupt = session.host_work_interrupt();
        session.inspect(value, |mut store, value| {
            let Some(structure) = reference(&value)?.as_struct(&store)? else {
                return Ok(None);
            };
            let storage = structure.fields(&mut store)?.collect::<Vec<_>>();
            if storage.len() != 4 {
                return Ok(None);
            }
            // A closure with one capture is also four fields (ADR-0004), its
            // first a code struct: only an object's first field is a
            // descriptor.
            let is_descriptor = match storage[0].anyref().flatten() {
                Some(first) => match first.as_struct(&store)? {
                    Some(first) => first.ty(&store)?.fields().len() == 6,
                    None => false,
                },
                None => false,
            };
            if !is_descriptor {
                return Ok(None);
            }
            let descriptor = fields(&mut store, &storage[0], 6)?;
            let Val::I64(id) = descriptor[0] else {
                return Ok(None);
            };
            if !self.core
                .classes
                .get(&id)
                .is_some_and(|(class, _)| matches!(class, Class::Symbol | Class::Keyword))
            {
                return Ok(None);
            }
            let (class, data) = object(&mut store, &value, &self.core.classes)?;
            if data.len() != if class == Class::Symbol { 5 } else { 4 } {
                return Err(error("Invalid compiler identifier key layout"));
            }
            let mut budget = Budget {
                display: None,
                native: None,
                source_valid: None,
                include_metadata: true,
                interrupt,
                calls: None,
                undefined: None,
                active: Vec::new(),
                        profile: std::env::var_os("SUSS_MACRO_FUEL_TRACE").is_some(),
                        host_fuel: std::cell::Cell::new(0),
                        lazy_calls: std::cell::Cell::new(0),
            };
            Ok(Some((class, text(&mut store, &data[2], &mut budget)?)))
        })
    }
    /// A qualified Symbol's immutable text, used only to select registry
    /// candidates. Metadata is not traversed and no user method is invoked.
    /// Authentication of the selected Var/cell remains the caller's job.
    pub(crate) fn qualified_symbol_candidate(
        &self, session: &mut SessionHost<'_>, value: &SessionValue,
    ) -> Result<Option<(String, String)>, SessionError> {
        self.check(session)?;
        if session.inspect(value, |mut store, value| nil(&mut store, &value))? { return Ok(None); }
        let Some((Class::Symbol, units)) = self.identifier_key(session, value)? else { return Ok(None); };
        session.charge_host_work((units.len() as u64).saturating_mul(3).saturating_add(1))?;
        let Ok(text) = String::from_utf16(&units) else { return Ok(None); };
        Ok(text.split_once('/').map(|(namespace, name)| (namespace.to_owned(), name.to_owned())))
    }
    fn map_node(
        &self,
        session: &mut SessionHost<'_>,
        pairs: &[(u32, SessionValue, SessionValue)],
        shift: u32,
        nil: &SessionValue,
    ) -> Result<SessionValue, SessionError> {
        use crate::portable::hir::Literal;
        session.charge_host_work(pairs.len() as u64)?;
        if pairs.is_empty() {
            return Ok(nil.clone());
        }
        if pairs.len() > 1 && pairs.iter().all(|pair| pair.0 == pairs[0].0) {
            let hash = self.scalar(session, &Literal::Long(i64::from(pairs[0].0 as i32)))?;
            let count = self.scalar(session, &Literal::Long(pairs.len() as i64))?;
            let items = pairs
                .iter()
                .flat_map(|(_, key, value)| [key, value])
                .collect::<Vec<_>>();
            let array = self.array(session, &items)?;
            return self.construct(session,
                Class::HashCollisionNode,
                &[nil, &hash, &count, &array],
            );
        }
        if shift > 30 {
            return Err(SessionError::Host(error(
                "Compiler map hash path exceeds 32 bits",
            )));
        }
        let mut groups: BTreeMap<u32, Vec<(u32, SessionValue, SessionValue)>> = BTreeMap::new();
        for pair in pairs {
            groups
                .entry((pair.0 >> shift) & 31)
                .or_default()
                .push(pair.clone());
        }
        let mut bitmap = 0u32;
        let mut items = Vec::new();
        for (bit, group) in groups {
            bitmap |= 1u32 << bit;
            if group.len() == 1 {
                items.push(group[0].1.clone());
                items.push(group[0].2.clone());
            } else {
                items.push(nil.clone());
                items.push(self.map_node(session, &group, shift + 5, nil)?);
            }
        }
        let bitmap = self.scalar(session, &Literal::Long(i64::from(bitmap as i32)))?;
        let array = self.array(session, &items.iter().collect::<Vec<_>>())?;
        self.construct(session,
            Class::BitmapIndexedNode,
            &[nil, &bitmap, &array],
        )
    }

    pub fn set_values(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.set_values_inner(session, items))
    }
    fn set_values_inner(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        session.charge_host_work(items.len() as u64)?;
        if items.is_empty() {
            return self.seed(session,"empty-set");
        }
        let nil = self.scalar(session, &crate::portable::hir::Literal::Nil)?;
        self.set_with_metadata(session, items, &nil)
    }
    fn set_with_metadata(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
        metadata: &SessionValue,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        let nil = self.scalar(session, &crate::portable::hir::Literal::Nil)?;
        let entries = items
            .iter()
            .map(|item| (item.clone(), nil.clone()))
            .collect::<Vec<_>>();
        // Set iteration follows hash order even below the array map threshold.
        let map = self.map_values_inner(session, &entries, false)?;
        self.construct(session, Class::PersistentHashSet, &[metadata, &map, &nil])
    }
    /// The queue `#queue [items...]` reads as, with `metadata` unless nil.
    pub fn queue_values(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
        metadata: Option<&SessionValue>,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        let empty = self.seed(session, "empty-queue")?;
        let mut queue = if items.is_empty() {
            empty
        } else {
            let elements = self.vector_values(session, items)?;
            session.invoke_compiler_root(&self.core.factories["into"], &[&empty, &elements])?
        };
        if let Some(metadata) = metadata {
            queue = session.invoke_compiler_root(&self.core.factories["with-meta"], &[&queue, metadata])?;
        }
        Ok(queue)
    }
    pub fn vector_values(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.vector_values_inner(session, items))
    }
    fn vector_values_inner(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        session.charge_host_work(items.len() as u64)?;
        use crate::portable::hir::Literal;
        let nil = self.scalar(session, &Literal::Nil)?;
        let tail_offset = if items.is_empty() {
            0
        } else {
            ((items.len() - 1) / 32) * 32
        };
        let tail = self.object_array(session, &items[tail_offset..].iter().collect::<Vec<_>>())?;
        let mut shift = 5u32;
        while (tail_offset / 32) > (1usize << shift) {
            shift += 5;
        }
        let root = self.vector_node(session, &items[..tail_offset], shift, &nil)?;
        let count = self.scalar(session, &Literal::Long(items.len() as i64))?;
        let shift = self.scalar(session, &Literal::Long(shift as i64))?;
        self.construct(session,
            Class::PersistentVector,
            &[&nil, &count, &shift, &root, &tail, &nil],
        )
    }
    fn vector_node(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
        shift: u32,
        nil: &SessionValue,
    ) -> Result<SessionValue, SessionError> {
        session.charge_host_work(32)?;
        let mut fields = vec![nil.clone(); 32];
        if shift == 0 {
            for (field, value) in fields.iter_mut().zip(items) {
                *field = value.clone();
            }
        } else {
            for (index, chunk) in items.chunks(1usize << shift).enumerate() {
                fields[index] = self.vector_node(session, chunk, shift - 5, nil)?;
            }
        }
        let array = self.object_array(session, &fields.iter().collect::<Vec<_>>())?;
        self.construct(session,
            Class::VectorNode,
            &[nil, &array],
        )
    }

    pub fn list_values(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.list_values_inner(session, items))
    }
    fn list_values_inner(
        &self,
        session: &mut SessionHost<'_>,
        items: &[SessionValue],
    ) -> Result<SessionValue, SessionError> {
        session.charge_host_work(items.len() as u64)?;
        let nil = self.scalar(session, &crate::portable::hir::Literal::Nil)?;
        let mut tail = self.seed(session,"empty-list")?;
        for (index, value) in items.iter().enumerate().rev() {
            let count = self.scalar(
                session,
                &crate::portable::hir::Literal::Long((items.len() - index) as i64),
            )?;
            tail = self.construct(session,
                Class::List,
                &[&nil, value, &tail, &count, &nil],
            )?;
        }
        Ok(tail)
    }
    pub fn identifier(
        &self,
        session: &mut SessionHost<'_>,
        namespace: Option<&str>,
        name: &str,
        keyword: bool,
        metadata: Option<&SessionValue>,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        let cache_key = if keyword && metadata.is_none() {
            session.charge_host_work((name.len() + namespace.map_or(0, str::len)) as u64 + 1)?;
            Some((namespace.map(str::to_owned), name.to_owned()))
        } else { None };
        if let Some(key) = &cache_key {
            let cached = self.core.keywords.lock().unwrap_or_else(|error| error.into_inner()).get(key).cloned();
            if let Some(root) = cached { return session.root_value(&root); }
        }
        let nil = self.scalar(session, &crate::portable::hir::Literal::Nil)?;
        let ns = if let Some(namespace) = namespace {
            self.scalar(
                session,
                &crate::portable::hir::Literal::String(namespace.encode_utf16().collect()),
            )?
        } else {
            nil.clone()
        };
        let name_value = self.scalar(
            session,
            &crate::portable::hir::Literal::String(name.encode_utf16().collect()),
        )?;
        // An unqualified identifier's full spelling is its immutable name.
        // Reuse that actual string instead of allocating/copying it twice.
        let fqn = if let Some(namespace) = namespace {
            let text = format!("{namespace}/{name}");
            self.scalar(session, &crate::portable::hir::Literal::String(text.encode_utf16().collect()))?
        } else { name_value.clone() };
        // The hash cache is private to core and starts empty; core's own hash
        // fills it on first use (design decision 2026-10-25).
        let memo = nil.clone();
        if keyword {
            if metadata.is_some() {
                return Err(SessionError::Host(error(
                    "Keyword compiler data cannot carry metadata",
                )));
            }
            let value = self.construct(session,
                Class::Keyword,
                &[&ns, &name_value, &fqn, &memo],
            )?;
            if let Some(key) = cache_key {
                let mut cache = self.core.keywords.lock().unwrap_or_else(|error| error.into_inner());
                if cache.len() >= 128 {
                    session.charge_host_work(cache.len() as u64 + 1)?;
                    cache.clear();
                }
                cache.insert(key, value.object()?.clone());
            }
            Ok(value)
        } else {
            self.construct(session,
                Class::Symbol,
                &[&ns, &name_value, &fqn, &nil, metadata.unwrap_or(&nil)],
            )
        }
    }
    pub fn quote(&self, session: &mut SessionHost<'_>, form: Form) -> Result<SessionValue, SessionError> {
        self.quote_ref(session, &form)
    }
    pub(crate) fn quote_ref(
        &self,
        session: &mut SessionHost<'_>,
        form: &Form,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.form_value(session, &form, NativeFormValues::Disabled))
    }
    pub(crate) fn quote_evaluation_ref(&self, session: &mut SessionHost<'_>, form: &Form, owner: u64) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| self.form_value(session, form, NativeFormValues::Evaluation(owner)))
    }
    pub(crate) fn quote_transport_ref(
        &self, session: &mut SessionHost<'_>, form: &Form, owner: u64,
        values: &BTreeMap<u64, SessionValue>,
    ) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| {
            self.form_value(session, form, NativeFormValues::Transport { owner, values })
        })
    }
    fn form_value(&self, session: &mut SessionHost<'_>, form: &Form, native_values: NativeFormValues<'_>) -> Result<SessionValue, SessionError> {
        use crate::portable::hir::Literal;
        enum Task<'a> {
            Visit(&'a Form),
            Finish {
                form: &'a Form,
                children: usize,
                has_metadata: bool,
            },
        }
        let failure = |form: &Form, message: &str| {
            SessionError::Compile(Diagnostic {
                span: form.span.clone(),
                message: message.into(),
            })
        };
        let mut tasks = vec![Task::Visit(form)];
        let mut values = Vec::<SessionValue>::new();
        while let Some(task) = tasks.pop() {
            match task {
                Task::Visit(form) => {
                    let work = 1u64.saturating_add(match &form.kind {
                        Kind::String(text) => text.len() as u64,
                        Kind::Symbol(name) => {
                            name.name.encode_utf16().count() as u64
                                + name
                                    .namespace
                                    .as_ref()
                                    .map_or(0, |part| part.encode_utf16().count() as u64 + 1)
                        }
                        Kind::Keyword(name) => {
                            name.name.encode_utf16().count() as u64
                                + name
                                    .namespace
                                    .as_ref()
                                    .map_or(0, |part| part.encode_utf16().count() as u64 + 1)
                        }
                        _ => 0,
                    });
                    session.charge_host_work(work)?;
                    let has_metadata = !form.metadata.is_empty();
                    let children: Vec<&Form> = match &form.kind {
                        Kind::List(items) | Kind::Vector(items) | Kind::Set(items) => {
                            items.iter().collect()
                        }
                        Kind::Tagged { .. } => match form.queue_items() {
                            Some(items) => items.iter().collect(),
                            None => return Err(failure(form, "Unsupported tagged macro data")),
                        },
                        Kind::Map(items) => {
                            if items.len() % 2 != 0 {
                                return Err(failure(
                                    form,
                                    "Macro form map requires paired entries",
                                ));
                            }
                            items.iter().collect()
                        }
                        Kind::Conditional(_)
                        | Kind::SplicingConditional(_)
                        | Kind::Discard(_)
                        | Kind::Prefix { .. } => {
                            return Err(failure(
                                form,
                                "Native macro data requires resolved reader prefixes",
                            ));
                        }
                        _ => Vec::new(),
                    };
                    let is_collection = matches!(
                        form.kind,
                        Kind::Symbol(_)
                            | Kind::List(_)
                            | Kind::Vector(_)
                            | Kind::Map(_)
                            | Kind::Set(_)
                            | Kind::Tagged { .. }
                    );
                    if has_metadata && !is_collection {
                        return Err(failure(form, "Metadata requires a symbol or collection"));
                    }
                    tasks.push(Task::Finish {
                        form,
                        children: children.len(),
                        has_metadata,
                    });
                    for child in children.into_iter().rev() {
                        tasks.push(Task::Visit(child));
                    }
                }
                Task::Finish {
                    form,
                    children,
                    has_metadata,
                } => {
                    let take = children;
                    if values.len() < take {
                        return Err(failure(form, "Invalid macro form construction stack"));
                    }
                    let start = values.len() - take;
                    let built = values.split_off(start);
                    let mut result = match &form.kind {
                        Kind::NativeConstant { owner, index } => {
                            match native_values {
                                NativeFormValues::Evaluation(allowed) if allowed == *owner => {
                                    session.import_evaluation_constant(*owner, *index)?
                                }
                                NativeFormValues::Transport { owner: allowed, values } if allowed == *owner => {
                                    let value = values.get(index).ok_or_else(|| failure(form, "Missing scoped native transport value"))?;
                                    // Validate actual destination ownership, not only a numeric token.
                                    session.inspect(value, |_, _| Ok(()))?;
                                    value.clone()
                                }
                                _ => return Err(failure(form, "Native constants are not portable macro syntax")),
                            }
                        },
                        Kind::Nil => self.scalar(session, &Literal::Nil)?,
                        Kind::Bool(value) => self.scalar(session, &Literal::Bool(*value))?,
                        Kind::Number(value) => self.scalar(session, &Literal::Number(*value))?,
                        Kind::Long(value) => self.scalar(session, &Literal::Long(*value))?,
                        Kind::Exact(value) if matches!(value.value, suss_reader::forms::ExactValue::Integer { .. }) => {
                            let suss_reader::forms::ExactValue::Integer { value, big } = &value.value else { unreachable!() };
                            let (_, limbs) = value.to_u32_digits();
                            self.scalar(session, &Literal::BigInt { negative: num_traits::Signed::is_negative(value), limbs, big_integer: !big })?
                        }
                        Kind::Exact(value) if matches!(value.value, suss_reader::forms::ExactValue::Ratio { .. }) => {
                            let suss_reader::forms::ExactValue::Ratio { numerator, denominator } = &value.value else { unreachable!() };
                            self.scalar(session, &Literal::Ratio { negative: num_traits::Signed::is_negative(numerator), numerator: numerator.to_u32_digits().1, denominator: denominator.to_u32_digits().1 })?
                        }
                        Kind::Exact(value) => {
                            let suss_reader::forms::ExactValue::Decimal { unscaled, scale } = &value.value else { unreachable!() };
                            self.scalar(session, &Literal::Decimal { negative: num_traits::Signed::is_negative(unscaled),
                                unscaled: unscaled.to_u32_digits().1, scale: *scale })?
                        }
                        Kind::Pattern(value) => {
                            let source = self.scalar(session, &Literal::String(value.source().units().to_vec()))?;
                            let flags = self.scalar(session, &Literal::Long(value.source().flags().into()))?;
                            self.construct(session, Class::Pattern, &[&source, &flags])?
                        }
                        Kind::Uuid(value) => {
                            let most = self.scalar(session, &Literal::Long(value.most))?;
                            let least = self.scalar(session, &Literal::Long(value.least))?;
                            self.construct(session, Class::Uuid, &[&most, &least])?
                        }
                        Kind::String(value) => {
                            self.scalar(session, &Literal::String(value.clone()))?
                        }
                        Kind::Symbol(value) => self.identifier(
                            session,
                            value.namespace.as_deref(),
                            &value.name,
                            false,
                            None,
                        )?,
                        Kind::Keyword(value) => self.identifier(
                            session,
                            value.namespace.as_deref(),
                            &value.name,
                            true,
                            None,
                        )?,
                        Kind::List(_) => self.list_values(session, &built)?,
                        Kind::Vector(_) => self.vector_values(session, &built)?,
                        Kind::Map(_) => {
                            let entries = built
                                .chunks_exact(2)
                                .map(|pair| (pair[0].clone(), pair[1].clone()))
                                .collect::<Vec<_>>();
                            self.map_values(session, &entries)?
                        }
                        Kind::Set(_) if has_metadata => self.scalar(session, &Literal::Nil)?,
                        Kind::Set(_) => self.set_values(session, &built)?,
                        // Built once, below, with its metadata.
                        Kind::Tagged { .. } if has_metadata => self.scalar(session, &Literal::Nil)?,
                        Kind::Tagged { .. } => self.queue_values(session, &built, None)?,
                        _ => {
                            return Err(failure(
                                form,
                                "Native macro data requires resolved reader prefixes",
                            ));
                        }
                    };
                    if has_metadata {
                        // Preserve quotation order: realize children and the
                        // base collection before evaluating its metadata map.
                        let metadata_form = match (native_values, form.metadata.as_slice()) {
                            // A private transport read has already checked the
                            // actual metadata map's canonical descriptor. Keep
                            // its scoped root, including aliases with values
                            // reached by another part of the same transport.
                            (NativeFormValues::Transport { .. }, [metadata])
                                if matches!(metadata.kind, Kind::NativeConstant { .. }) => metadata.clone(),
                            _ => Form {
                                span: form.span.clone(),
                                metadata: vec![],
                                kind: Kind::Map(normalized_reader_metadata(session, form)?),
                            },
                        };
                        let metadata = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
                            self.form_value(session, &metadata_form, native_values)
                        })?;
                        if matches!(form.kind, Kind::Set(_)) {
                            result = self.set_with_metadata(session, &built, &metadata)?;
                        } else if matches!(form.kind, Kind::Tagged { .. }) {
                            result = self.queue_values(session, &built, Some(&metadata))?;
                        } else {
                            let class = match form.kind {
                                Kind::Symbol(_) => Class::Symbol,
                                Kind::List(ref items) if items.is_empty() => Class::EmptyList,
                                Kind::List(_) => Class::List,
                                Kind::Vector(_) => Class::PersistentVector,
                                Kind::Map(ref items) if items.len() <= 16 => {
                                    Class::PersistentArrayMap
                                }
                                Kind::Map(_) => Class::PersistentHashMap,
                                _ => unreachable!("metadata-bearing datum validated"),
                            };
                            let mut fields = session.data_fields(&result)?;
                            fields[if class == Class::Symbol { 4 } else { 0 }] = metadata;
                            result = self.construct(session,
                                class,
                                &fields.iter().collect::<Vec<_>>(),
                            )?;
                        }
                    }
                    values.push(result);
                }
            }
        }
        if values.len() != 1 {
            return Err(failure(form, "Invalid macro form construction result"));
        }
        Ok(values.pop().unwrap())
    }
    /// Original result locations are not encoded in runtime values. Attribute
    /// expansion data to the supplied macro call site; never invent source bytes.
    pub fn read(
        &self,
        session: &mut SessionHost<'_>,
        value: &SessionValue,
        span: Range<usize>,
    ) -> Result<Form, SessionError> {
        self.read_with_metadata(session, value, span, true)
    }
    fn read_with_metadata(
        &self,
        session: &mut SessionHost<'_>,
        value: &SessionValue,
        span: Range<usize>,
        include_metadata: bool,
    ) -> Result<Form, SessionError> {
        self.read_with_context(session, value, span, include_metadata, None, true).map(|(form, _)| form)
    }
    /// Snapshot already materialized data without invoking a lazy sequence.
    /// Dynamic-context transport must not execute an otherwise unused binding.
    pub(crate) fn read_materialized(
        &self, session: &mut SessionHost<'_>, value: &SessionValue,
    ) -> Result<Form, SessionError> {
        self.read_with_context(session, value, 0..0, true, None, false).map(|(form, _)| form)
    }
    pub(crate) fn read_evaluation(
        &self, session: &mut SessionHost<'_>, value: &SessionValue,
        span: Range<usize>, owner: u64, closure_test: wasmtime::Func,
        class_test: wasmtime::Func, instance_test: wasmtime::Func, identity_test: wasmtime::Func,
        var_class: wasmtime::OwnedRooted<AnyRef>,
        unbound_class: wasmtime::OwnedRooted<AnyRef>,
        meta_fn_class: wasmtime::OwnedRooted<AnyRef>,
    ) -> Result<Form, SessionError> {
        let native = NativeRead { owner, closure_test, class_test, instance_test, identity_test, var_class, unbound_class, meta_fn_class, namespace_class: None, array_test: None, purpose: NativeReadPurpose::Evaluation, identity_uid: None, constants: vec![], constants_by_uid: BTreeMap::new() };
        let (form, constants) = self.read_with_context(session, value, span, true, Some(native), true)?;
        for (index, value, function) in constants { session.retain_native_constant(index, value, function)?; }
        Ok(form)
    }
    /// Read already materialized data while retaining genuine nested native
    /// roots only in the returned bundle. Ordinary syntax/display readers keep
    /// their existing rejection policy; no lazy sequence is forced here.
    pub(crate) fn read_transport(
        &self, session: &mut SessionHost<'_>, value: &SessionValue, owner: u64,
        closure_test: wasmtime::Func, class_test: wasmtime::Func,
        instance_test: wasmtime::Func, identity_test: wasmtime::Func,
        var_class: wasmtime::OwnedRooted<AnyRef>,
        unbound_class: wasmtime::OwnedRooted<AnyRef>,
        meta_fn_class: wasmtime::OwnedRooted<AnyRef>,
        namespace_class: wasmtime::OwnedRooted<AnyRef>, array_test: wasmtime::Func,
    ) -> Result<(Form, Vec<(u64, wasmtime::OwnedRooted<AnyRef>, bool)>), SessionError> {
        let native = NativeRead { owner, closure_test, class_test, instance_test,
            identity_test, var_class, unbound_class, meta_fn_class, namespace_class: Some(namespace_class), array_test: Some(array_test), purpose: NativeReadPurpose::Transport, identity_uid: Some(session.data_identity_uid_call()), constants: vec![], constants_by_uid: BTreeMap::new() };
        self.read_with_context(session, value, 0..0, true, Some(native), false)
    }
    fn read_with_context(
        &self, session: &mut SessionHost<'_>, value: &SessionValue,
        span: Range<usize>, include_metadata: bool, native: Option<NativeRead>, realize_lazy: bool,
    ) -> Result<(Form, Vec<(u64, wasmtime::OwnedRooted<AnyRef>, bool)>), SessionError> {
        self.check(session)?;
        session.with_operation_budget(|session| {
            let interrupt = session.host_work_interrupt();
            let (native_kind, field_get, invoke_method) = session.data_live_sequence_calls();
            let lazy = self.core.factories["lazy-sval"].value(session)?;
            session
                .data_inspect_calls(
                    value,
                    &lazy,
                    |mut store, value, _args_new, _invoke, _closure_new, function, undefined| {
                        let mut budget = Budget {
                            display: None,
                native,
                            source_valid: None,
                            include_metadata,
                            interrupt,
                            active: Vec::new(),
                        profile: std::env::var_os("SUSS_MACRO_FUEL_TRACE").is_some(),
                        host_fuel: std::cell::Cell::new(0),
                        lazy_calls: std::cell::Cell::new(0),
                            calls: realize_lazy.then_some(ReadCalls {
                                invoke_method,
                                function,
                                native_kind,
                                field_get,
                            }),
                            undefined: Some(undefined),
                        };
                        let result = decode(&mut store, &value, &self.core.classes, &span, 0, &mut budget);
                        if budget.profile {
                            eprintln!("macro-decode host-fuel={} lazy-calls={} success={}", budget.host_fuel.get(), budget.lazy_calls.get(), result.is_ok());
                        }
                        result.map(|form| (form, budget.native.map(|native| native.constants).unwrap_or_default()))
                    },
                )
                .map_err(|failure| match failure {
                    SessionError::Host(failure) => SessionError::Compile(Diagnostic {
                        span,
                        message: if include_metadata {
                            format!("Invalid or unsupported compiled macro data: {failure}")
                        } else {
                            format!("Invalid or unsupported value display: {failure}")
                        },
                    }),
                    failure => failure,
                })
        })
    }
}
fn error(message: &str) -> wasmtime::Error {
    wasmtime::Error::msg(message.to_owned())
}

fn reference(value: &Val) -> wasmtime::Result<&Rooted<AnyRef>> {
    value
        .anyref()
        .flatten()
        .ok_or_else(|| error("Expected non-null language reference"))
}
fn fields(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    count: usize,
) -> wasmtime::Result<Vec<Val>> {
    let object = reference(value)?
        .as_struct(&*store)?
        .ok_or_else(|| error("Expected typed structure"))?;
    // Reject foreign/wide layouts before rooting/copying their fields.
    if object.ty(&*store)?.fields().len() != count {
        return Err(error("Unexpected structure layout"));
    }
    Ok(object.fields(&mut *store)?.collect())
}
/// A runtime long or double as a double; these fields are bounded integers.
fn number(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Option<f64>> {
    Ok(runtime_number(&mut *store, value)?.map(RuntimeNumber::as_f64))
}
fn array(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Vec<Val>> {
    let array = reference(value)?
        .as_array(&*store)?
        .ok_or_else(|| error("Expected field array"))?;
    // Every array read here is a descriptor owner, nominal field vector, or
    // sparse-array node. Their pinned ABI widths are at most six; source
    // elements are traversed through object_array_elements instead.
    if array.len(&*store)? > 6 {
        return Err(error("Nominal field array exceeds ABI layout"));
    }
    Ok(array.elems(&mut *store)?.collect())
}
/// The sentinel tag of nil (a null reference) or of a false, true or
/// undefined struct; `None` for any other value.
fn sentinel(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Option<u32>> {
    crate::portable_session::sentinel_tag(&mut *store, value)
}
fn nil(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<bool> {
    Ok(sentinel(store, value)? == Some(0))
}
fn metadata(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Form>> {
    if !budget.include_metadata {
        return Ok(vec![]);
    }
    if nil(store, value)? {
        return Ok(vec![]);
    }
    let transport = budget.native.as_ref()
        .is_some_and(|native| native.purpose == NativeReadPurpose::Transport);
    if transport && !matches!(object(store, value, classes)?.0,
        Class::PersistentArrayMap | Class::PersistentHashMap)
    {
        return Err(error("Runtime macro metadata requires a canonical persistent map"));
    }
    let form = decode(store, value, classes, span, depth + 1, budget)?;
    if !matches!(form.kind, Kind::Map(_))
        && !(transport && matches!(form.kind, Kind::NativeConstant { .. })) {
        return Err(error(
            "Runtime macro metadata requires a canonical persistent map",
        ));
    }
    Ok(vec![form])
}

fn text(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<u16>> {
    let array = reference(value)?
        .as_array(&*store)?
        .ok_or_else(|| error("Expected UTF16 string"))?;
    if !matches!(
        array.ty(&*store)?.element_type(),
        wasmtime::StorageType::I16
    ) {
        return Err(error("Expected UTF16 element storage"));
    }
    let len = array.len(&*store)?;
    charge_read_work(store, len as u64, budget)?;
    array
        .elems(&mut *store)?
        .map(|unit| match unit {
            Val::I32(unit) => Ok(unit as u16),
            _ => Err(error("Invalid UTF16 element")),
        })
        .collect()
}
fn name(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    budget: &mut Budget,
) -> wasmtime::Result<String> {
    String::from_utf16(&text(store, value, budget)?)
        .map_err(|_| error("Macro identifier contains a lone surrogate"))
}
fn object(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
) -> wasmtime::Result<(Class, Vec<Val>)> {
    let storage = fields(store, value, 4)?;
    let descriptor = fields(store, &storage[0], 6)?;
    let Val::I64(id) = descriptor[0] else {
        return Err(error("Invalid nominal descriptor identity"));
    };
    let (class, canonical) = classes
        .get(&id)
        .ok_or_else(|| error("Unrecognized nominal macro data type"))?;
    let expected = canonical
        .rooted(store)
        .ok_or_else(|| error("Nominal macro data type is nil"))?;
    if !Rooted::ref_eq(&*store, reference(&storage[0])?, &expected)? {
        return Err(error(
            "Macro data descriptor is not the captured canonical identity",
        ));
    }
    Ok((*class, array(store, &storage[1])?))
}
fn absent(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<bool> {
    // Nil (0) and undefined (6) both satisfy the pinned nil? storage test.
    Ok(matches!(sentinel(store, value)?, Some(0 | 6)))
}
// Functions, real class values and Vars retain authenticated same-Store roots.
// This authority is installed only for a public native eval read. Ordinary
// macro/display/source readers retain their strict nominal syntax whitelist.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeReadPurpose { Evaluation, Transport }
struct NativeRead {
    owner: u64,
    closure_test: wasmtime::Func,
    class_test: wasmtime::Func,
    instance_test: wasmtime::Func,
    identity_test: wasmtime::Func,
    var_class: wasmtime::OwnedRooted<AnyRef>,
    unbound_class: wasmtime::OwnedRooted<AnyRef>,
    meta_fn_class: wasmtime::OwnedRooted<AnyRef>,
    namespace_class: Option<wasmtime::OwnedRooted<AnyRef>>,
    array_test: Option<wasmtime::Func>,
    purpose: NativeReadPurpose,
    identity_uid: Option<wasmtime::Func>,
    constants: Vec<(u64, wasmtime::OwnedRooted<AnyRef>, bool)>,
    // UID selects candidates only; actual roots/capabilities still decide
    // identity, including deliberately colliding native values.
    constants_by_uid: BTreeMap<i64, Vec<usize>>,
}
static NEXT_NATIVE_CONSTANT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
impl NativeRead {
    fn constant(&mut self, store: &mut StoreContextMut<'_, ()>, value: &Val,
        classes: &BTreeMap<i64, (Class, CompilerRoot)>, depth: usize,
        interrupt: &std::sync::atomic::AtomicBool) -> wasmtime::Result<Option<Kind>> {
        // The transport's root is being materialized, not captured again.
        // Capturing it would recursively re-export the same unsupported root.
        if self.purpose == NativeReadPurpose::Transport && depth == 0 { return Ok(None); }
        let mut result = [Val::I32(0)];
        // Class constructors are represented by closures too. Class identity
        // must win before deciding whether to materialize a function constant.
        self.class_test.call(&mut *store, &[*value], &mut result)?;
        let class = result[0].unwrap_i32() != 0;
        if class && self.purpose == NativeReadPurpose::Transport { return Ok(None); }
        let mut function = false;
        if !class {
            self.closure_test.call(&mut *store, &[*value], &mut result)?;
            function = result[0].unwrap_i32() != 0;
            if !function {
                let class = Val::AnyRef(Some(self.meta_fn_class.to_rooted(&mut *store)));
                self.instance_test.call(&mut *store, &[class, *value], &mut result)?;
                function = result[0].unwrap_i32() != 0;
            }
        }
        if !class && !function {
            let class = Val::AnyRef(Some(self.var_class.to_rooted(&mut *store)));
            self.instance_test.call(&mut *store, &[class, *value], &mut result)?;
            let mut supported = result[0].unwrap_i32() != 0;
            if !supported {
                let unbound = Val::AnyRef(Some(self.unbound_class.to_rooted(&mut *store)));
                self.instance_test.call(&mut *store, &[unbound, *value], &mut result)?;
                if result[0].unwrap_i32() != 0 {
                    if self.purpose == NativeReadPurpose::Evaluation && depth != 0 {
                        return Err(error("Cannot embed an Unbound value in compiled form data"));
                    }
                    supported = true;
                }
            }
            if !supported && let Some(namespace) = &self.namespace_class {
                let namespace = Val::AnyRef(Some(namespace.to_rooted(&mut *store)));
                self.instance_test.call(&mut *store, &[namespace, *value], &mut result)?;
                supported = result[0].unwrap_i32() != 0;
            }
            if !supported && let Some(array_test) = self.array_test {
                let mut result = [Val::null_any_ref()];
                array_test.call(&mut *store, &[*value], &mut result)?;
                supported = crate::portable_session::sentinel_tag(&mut *store, &result[0])? == Some(crate::runtime_abi::TRUE as u32);
            }
            if !supported && self.purpose == NativeReadPurpose::Transport {
                // Retain supported immutable nominal roots rather than
                // flattening each occurrence independently. Descriptor identity
                // comes from the bridge's captured classes, never a type name.
                // Mutable arrays use live forwarding above; lazy sequences and
                // implementation nodes still follow the strict decoder.
                supported = object(store, value, classes).is_ok_and(|(class, _)| matches!(class,
                    Class::Uuid | Class::Symbol | Class::List | Class::EmptyList
                    | Class::PersistentVector | Class::PersistentArrayMap
                    | Class::PersistentHashMap | Class::PersistentHashSet
                    | Class::MapEntry | Class::PersistentQueue | Class::Cons | Class::LazySeq));
            }
            if !supported { return Ok(None); }
        }
        let materialize = function && depth != 0;
        let root = reference(value)?;
        // Transport can contain large shared compiler catalogs. Index its
        // constants by the existing owner UID instead of comparing every prior
        // constant for each entry. Evaluation retains its original pool walk.
        let uid = if let Some(identity_uid) = self.identity_uid {
            let mut value_uid = [Val::null_any_ref()];
            identity_uid.call(&mut *store, &[*value], &mut value_uid)?;
            let Some(RuntimeNumber::Long(uid)) = runtime_number(&mut *store, &value_uid[0])? else {
                return Err(error("Invalid native constant UID"));
            };
            Session::consume_host_work(store.as_context_mut(), 1, interrupt)?;
            Some(uid)
        } else { None };
        let candidates = match uid {
            Some(uid) => self.constants_by_uid.get(&uid).map_or(&[][..], Vec::as_slice),
            None => &[],
        };
        let count = if uid.is_some() { candidates.len() } else { self.constants.len() };
        for position in 0..count {
            Session::consume_host_work(store.as_context_mut(), 1, interrupt)?;
            let slot = if uid.is_some() { candidates[position] } else { position };
            let (index, previous, mode) = &self.constants[slot];
            let previous = previous.to_rooted(&mut *store);
            if *mode != materialize { continue; }
            let same_root = wasmtime::Rooted::<AnyRef>::ref_eq(&*store, root, &previous)?;
            let mut same_capability = [Val::I32(0)];
            if !same_root {
                self.identity_test.call(&mut *store, &[*value, Val::AnyRef(Some(previous))], &mut same_capability)?;
            }
            if same_root || same_capability[0].unwrap_i32() != 0 {
                return Ok(Some(Kind::NativeConstant { owner: self.owner, index: *index }));
            }
        }
        let index = NEXT_NATIVE_CONSTANT.fetch_update(
            std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed,
            |index| index.checked_add(1),
        ).map_err(|_| error("Native constant identity exhausted"))?;
        if let Some(uid) = uid {
            Session::consume_host_work(store.as_context_mut(), 2, interrupt)?;
            self.constants_by_uid.entry(uid).or_default().push(self.constants.len());
        }
        self.constants.push((index, root.to_owned_rooted(&mut *store)?, materialize));
        Ok(Some(Kind::NativeConstant { owner: self.owner, index }))
    }
}
struct ReadCalls {
    invoke_method: wasmtime::Func,
    function: Val,
    native_kind: wasmtime::Func,
    field_get: wasmtime::Func,
}
struct Budget {
    display: Option<DisplayCalls>,
    native: Option<NativeRead>,
    include_metadata: bool,
    // None for ordinary macro/display reads. Compiler source checks accumulate
    // invariant mismatches without treating them as a new source certificate.
    source_valid: Option<bool>,
    calls: Option<ReadCalls>,
    // The undefined sentinel for source-array holes; None where no source
    // array can be read.
    undefined: Option<Val>,
    interrupt: std::sync::Arc<std::sync::atomic::AtomicBool>,
    active: Vec<Val>,
    profile: bool,
    host_fuel: std::cell::Cell<u64>,
    lazy_calls: std::cell::Cell<u64>,
}
// Live sequence proxies retain their source fields rather than snapshotting
// mutable lazy state. Only authenticated Cons/LazySeq capabilities may use this
// path, and forcing remains in the ordinary fueled reader/sval operation.
fn object_with_budget(store: &mut StoreContextMut<'_, ()>, value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>, budget: &Budget,
) -> wasmtime::Result<(Class, Vec<Val>)> {
    let (class, data) = object(store, value, classes)?;
    if !data.is_empty() || !matches!(class, Class::Cons | Class::LazySeq) { return Ok((class, data)); }
    let calls = budget.calls.as_ref().ok_or_else(|| error("Live sequence reads need fueled source access"))?;
    let expected = if matches!(class, Class::Cons) { crate::runtime_abi::native_values::CONS } else { crate::runtime_abi::native_values::LAZY_SEQ };
    charge_read_work(store, 5, budget)?;
    let mut kind = [Val::I32(0)];
    calls.native_kind.call(&mut *store, &[*value], &mut kind)?;
    if kind[0].unwrap_i32() != expected { return Err(error("Invalid live sequence capability")); }
    let mut fields = Vec::with_capacity(4);
    for index in 0..4 {
        let mut result = [Val::null_any_ref()];
        calls.field_get.call(&mut *store, &[*value, Val::I32(index)], &mut result)?;
        fields.push(result[0]);
    }
    Ok((class, fields))
}
fn unsupported_datum(budget: &Budget, name: &str) -> wasmtime::Error {
    if budget.display.is_some() {
        error(&format!("Value display does not yet support {name}"))
    } else {
        error(&format!("{name} are not macro syntax"))
    }
}
fn charge_read_work(store: &mut StoreContextMut<'_, ()>, units: u64, budget: &Budget) -> wasmtime::Result<()> {
    if !budget.profile {
        return Session::consume_host_work(store.as_context_mut(), units, &budget.interrupt);
    }
    let before = store.get_fuel()?;
    let result = Session::consume_host_work(store.as_context_mut(), units, &budget.interrupt);
    let after = store.get_fuel()?;
    budget.host_fuel.set(budget.host_fuel.get().saturating_add(before.saturating_sub(after)));
    result
}
fn spend(store: &mut StoreContextMut<'_, ()>, budget: &mut Budget) -> wasmtime::Result<()> {
    crate::portable::memory::charge(crate::portable::memory::Stage::Transport, size_of::<Form>(), 0..0)
        .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
    charge_read_work(store, 1, budget)
}
fn enter_active(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    budget: &mut Budget,
    cycle_message: &str,
    allow_top_alias: bool,
) -> wasmtime::Result<bool> {
    if value.anyref().flatten().is_none() {
        return Ok(false);
    }
    for (index, prior) in budget.active.iter().enumerate() {
        charge_read_work(store, 1, budget)?;
        if Rooted::ref_eq(&*store, reference(prior)?, reference(value)?)? {
            if allow_top_alias && index + 1 == budget.active.len() {
                // `decode_datum` marks a sequence root active before calling
                // `sequence` for that same value. Record this one permitted
                // wrapper alias as its own stack frame: otherwise a nested
                // self-link (for example NodeSeq.s = NodeSeq) is repeatedly
                // mistaken for the same wrapper and recurses until fuel runs
                // out instead of reporting the cycle.
                budget.active.push(value.clone());
                return Ok(true);
            }
            return Err(error(cycle_message));
        }
    }
    budget.active.push(value.clone());
    Ok(true)
}
fn leave_active(budget: &mut Budget, pushed: bool) {
    if pushed {
        budget.active.pop();
    }
}
