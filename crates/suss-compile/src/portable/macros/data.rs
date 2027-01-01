//! Bounded native transport between reader forms and real compiled macro values.
//! Macro bodies execute in Wasm; this module constructs and reads nominal data.
use crate::portable_session::gc::*;
use decode::*;
mod decode;
use collections::*;
mod collections;
mod construction;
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
    Instant,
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
const SOURCE_CLASSES: [(&str, Class); 27] = [
    ("Pattern", Class::Pattern),
    ("BootstrapDate", Class::Instant),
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
        self.future_is.call_rooted(&mut *store, &[value], &mut result)?;
        if result[0].unwrap_i32() != 0 {
            self.future_status
                .call_rooted(&mut *store, &[value], &mut result)?;
            use crate::portable_session::FutureStatus;
            return Ok(Some(DisplayLeaf::Future(match result[0].unwrap_i32() {
                0 => FutureStatus::Pending,
                1 => FutureStatus::Ready,
                2 => FutureStatus::Failed,
                3 => FutureStatus::Cancelled,
                _ => return Err(error("Invalid nominal future status in display")),
            })));
        }
        self.stream_kind.call_rooted(&mut *store, &[value], &mut result)?;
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
        for name in ["code-data", "code-rest"] {
            factories.insert(name, CompilerRoot::capture(&session.data_core_root(name)?)?);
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
            let code_data = self.core.factories["code-data"].value(session)?;
            let code_rest = self.core.factories["code-rest"].value(session)?;
            session
                .data_inspect_calls(
                    value,
                    &lazy,
                    |mut store, value, args_new, invoke, _closure_new, function, undefined| {
                        let code_data = Val::from(code_data.rooted(&mut store));
                        let code_rest = Val::from(code_rest.rooted(&mut store));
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
                                args_new,
                                invoke,
                                code_data,
                                code_rest,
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
        .and_then(|r| match r {
            wasmtime::MaybeRooted::Rooted(r) => Some(r),
            wasmtime::MaybeRooted::Unrooted(_) => None,
        })
        .ok_or_else(|| error("Expected non-null language reference"))
}
fn fields(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    count: usize,
) -> wasmtime::Result<Vec<Val>> {
    let object = reference(value)?
        .rooted_struct(&mut *store)?
        .ok_or_else(|| error("Expected typed structure"))?;
    // Reject foreign/wide layouts before rooting/copying their fields.
    if object.ty(&*store)?.fields().len() != count {
        return Err(error("Unexpected structure layout"));
    }
    Ok(object.rooted_fields(&mut *store)?)
}
/// A runtime long or double as a double; these fields are bounded integers.
fn number(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Option<f64>> {
    Ok(runtime_number(&mut *store, value)?.map(RuntimeNumber::as_f64))
}
fn array(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Vec<Val>> {
    let array = reference(value)?
        .rooted_array(&mut *store)?
        .ok_or_else(|| error("Expected field array"))?;
    // Every array read here is a descriptor owner, nominal field vector, or
    // sparse-array node. Their pinned ABI widths are at most six; source
    // elements are traversed through object_array_elements instead.
    if array.len(&*store)? > 6 {
        return Err(error("Nominal field array exceeds ABI layout"));
    }
    Ok(array.rooted_elements(&mut *store)?)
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
        .rooted_array(&mut *store)?
        .ok_or_else(|| error("Expected UTF16 string"))?;
    if !matches!(
        array.ty(&*store)?.element_type(),
        wasmtime::StorageType::I16
    ) {
        return Err(error("Expected UTF16 element storage"));
    }
    let len = array.len(&*store)?;
    charge_read_work(store, len as u64, budget)?;
    let bytes = (len as usize).checked_mul(size_of::<u16>())
        .ok_or_else(|| error("UTF16 transport length overflow"))?;
    crate::portable::memory::charge(crate::portable::memory::Stage::Transport, bytes, 0..0)
        .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
    let mut units = Vec::new();
    units.try_reserve_exact(len as usize).map_err(|e| wasmtime::Error::msg(e.to_string()))?;
    for unit in array.elems(&mut *store)? {
        let Val::I32(unit) = unit else { return Err(error("Invalid UTF16 element")); };
        units.push(unit as u16);
    }
    Ok(units)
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
        self.class_test.call_rooted(&mut *store, &[*value], &mut result)?;
        let class = result[0].unwrap_i32() != 0;
        if class && self.purpose == NativeReadPurpose::Transport { return Ok(None); }
        let mut function = false;
        if !class {
            self.closure_test.call_rooted(&mut *store, &[*value], &mut result)?;
            function = result[0].unwrap_i32() != 0;
            if !function {
                let class = Val::from(self.meta_fn_class.to_rooted(&mut *store));
                self.instance_test.call_rooted(&mut *store, &[class, *value], &mut result)?;
                function = result[0].unwrap_i32() != 0;
            }
        }
        if !class && !function {
            let class = Val::from(self.var_class.to_rooted(&mut *store));
            self.instance_test.call_rooted(&mut *store, &[class, *value], &mut result)?;
            let mut supported = result[0].unwrap_i32() != 0;
            if !supported {
                let unbound = Val::from(self.unbound_class.to_rooted(&mut *store));
                self.instance_test.call_rooted(&mut *store, &[unbound, *value], &mut result)?;
                if result[0].unwrap_i32() != 0 {
                    if self.purpose == NativeReadPurpose::Evaluation && depth != 0 {
                        return Err(error("Cannot embed an Unbound value in compiled form data"));
                    }
                    supported = true;
                }
            }
            if !supported && let Some(namespace) = &self.namespace_class {
                let namespace = Val::from(namespace.to_rooted(&mut *store));
                self.instance_test.call_rooted(&mut *store, &[namespace, *value], &mut result)?;
                supported = result[0].unwrap_i32() != 0;
            }
            if !supported && let Some(array_test) = self.array_test {
                let mut result = [Val::null_any_ref()];
                array_test.call_rooted(&mut *store, &[*value], &mut result)?;
                supported = crate::portable_session::sentinel_tag(&mut *store, &result[0])? == Some(crate::runtime_abi::TRUE as u32);
            }
            if !supported && self.purpose == NativeReadPurpose::Transport {
                // Retain supported immutable nominal roots rather than
                // flattening each occurrence independently. Descriptor identity
                // comes from the bridge's captured classes, never a type name.
                // Mutable arrays use live forwarding above; lazy sequences and
                // implementation nodes still follow the strict decoder.
                supported = object(store, value, classes).is_ok_and(|(class, _)| matches!(class,
                    Class::Instant | Class::Uuid | Class::Symbol | Class::List | Class::EmptyList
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
            identity_uid.call_rooted(&mut *store, &[*value], &mut value_uid)?;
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
                self.identity_test.call_rooted(&mut *store, &[*value, Val::from(previous)], &mut same_capability)?;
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
    args_new: wasmtime::Func,
    invoke: wasmtime::Func,
    /// Core's function that gives a collection the type that code has.
    code_data: Val,
    /// Core's function that gives a list for the rest of a sequence.
    code_rest: Val,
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
    calls.native_kind.call_rooted(&mut *store, &[*value], &mut kind)?;
    if kind[0].unwrap_i32() != expected { return Err(error("Invalid live sequence capability")); }
    let mut fields = Vec::with_capacity(4);
    for index in 0..4 {
        let mut result = [Val::null_any_ref()];
        calls.field_get.call_rooted(&mut *store, &[*value, Val::I32(index)], &mut result)?;
        fields.push(result[0]);
    }
    Ok((class, fields))
}
/// The type of an object that the decoder reads.
fn class_of(store: &mut StoreContextMut<'_, ()>, value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
) -> wasmtime::Result<Option<Class>> {
    let Some(structure) = reference(value)?.rooted_struct(&mut *store)? else { return Ok(None) };
    if structure.ty(&*store)?.fields().len() != 4 { return Ok(None); }
    let storage = structure.rooted_field(&mut *store, 0)?;
    if !matches!(storage, Val::AnyRef(Some(_))) { return Ok(None); }
    let Ok(descriptor) = fields(store, &storage, 6) else { return Ok(None) };
    Ok(match descriptor[0] { Val::I64(id) => classes.get(&id).map(|(class, _)| *class), _ => None })
}
/// Replace a collection of another type, such as a subvec, by the list, vector,
/// map or set that code can have. Other values give an error with their type.
fn code_data(store: &mut StoreContextMut<'_, ()>, value: &Val, budget: &mut Budget) -> wasmtime::Result<Option<Val>> {
    let Some(function) = budget.calls.as_ref().map(|calls| calls.code_data) else { return Ok(None) };
    call_core(store, function, value, budget)
}
/// The list for the rest of a sequence that is a collection of another kind.
fn code_rest(store: &mut StoreContextMut<'_, ()>, value: &Val, budget: &mut Budget) -> wasmtime::Result<Option<Val>> {
    let Some(function) = budget.calls.as_ref().map(|calls| calls.code_rest) else { return Ok(None) };
    call_core(store, function, value, budget)
}
fn call_core(store: &mut StoreContextMut<'_, ()>, function: Val, value: &Val, budget: &mut Budget) -> wasmtime::Result<Option<Val>> {
    let Some(calls) = &budget.calls else { return Ok(None) };
    let mut args = [Val::null_any_ref()];
    calls.args_new.call_rooted(&mut *store, &[Val::I32(1)], &mut args)?;
    let array = reference(&args[0])?.rooted_array(&mut *store)?.ok_or_else(|| error("Missing argument array"))?;
    array.set(&mut *store, 0, *value)?;
    let mut result = [Val::null_any_ref()];
    calls.invoke.call_rooted(&mut *store, &[function, args[0]], &mut result)?;
    if sentinel(store, &result[0])?.is_none() && reference(&result[0])?.rooted_array(&mut *store)?.is_some() {
        return Err(error(&String::from_utf16_lossy(&text(store, &result[0], budget)?)));
    }
    Ok(Some(result[0]))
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
