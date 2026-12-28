//! Independent ABI2 observations. Never call the guest printer or equality.
//! Inspect canonical storage directly; unknown objects and malformed layouts fail.
use suss_compile::portable_session::gc::*;
use suss_compile::portable_session::{
    RuntimeNumber, Session, SessionError, SessionValue, runtime_number, sentinel_tag,
};
use wasmtime::{AnyRef, OwnedRooted, Rooted, StorageType, StoreContextMut, Val};

mod collections;
mod sequences;

#[path = "probe_eval.rs"]
mod probe_eval;
pub use probe_eval::ProbeEval;

#[derive(Debug, PartialEq)]
pub enum Observation {
    Nil,
    Bool(bool),
    /// A double's bits.
    Number(u64),
    Long(i64),
    Uuid {
        most: i64,
        least: i64,
    },
    BigInt(String),
    Ratio(String, String),
    Decimal {
        unscaled: String,
        scale: i32,
    },
    String(Vec<u16>),
    Keyword(Option<Vec<u16>>, Vec<u16>),
    Symbol(Option<Vec<u16>>, Vec<u16>),
    Vector(Vec<Observation>),
    List(Vec<Observation>),
    Map(Vec<(Observation, Observation)>),
    Record(String, Vec<(Observation, Observation)>),
    Set(Vec<Observation>),
    ExceptionInfo {
        message: Box<Observation>,
        data: Box<Observation>,
        cause: Box<Observation>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Uuid,
    Keyword,
    Symbol,
    Vector,
    Subvec,
    RSeq,
    ValSeq,
    Node,
    SourceArray,
    List,
    EmptyList,
    Cons,
    IndexedSeq,
    ChunkedSeq,
    MapEntry,
    ArrayMap,
    HashMap,
    HashSet,
    TreeMap,
    TreeSet,
    BitmapNode,
    ArrayNode,
    CollisionNode,
    ExceptionInfo,
    LazySeq,
    ChunkedCons,
    ArrayChunk,
    IntegerRange,
    IntegerRangeChunk,
    Repeat,
    Record(&'static str, &'static [&'static str]),
    Range,
    ArrayMapSeq,
    KeySeq,
    NodeSeq,
    ArrayNodeSeq,
    TreeSeq,
    BlackNode,
    RedNode,
}

struct Canonical {
    anchor: SessionValue,
    descriptor: OwnedRooted<AnyRef>,
    owner_type: wasmtime::StructType,
    class: Class,
}

pub struct Decoder {
    remaining: usize,
    canonical: Vec<Canonical>,
    integer_type: Option<wasmtime::StructType>,
    ratio_type: Option<wasmtime::StructType>,
    decimal_type: Option<wasmtime::StructType>,
}

impl Decoder {
    /// Reset the node budget, e.g. per independently decoded test run.
    #[allow(dead_code)]
    pub fn refill(&mut self, remaining: usize) {
        self.remaining = remaining;
    }
    pub fn new(remaining: usize) -> Self {
        Self {
            remaining,
            canonical: Vec::new(),
            integer_type: None,
            ratio_type: None,
            decimal_type: None,
        }
    }

    /// Minimal sessions have numeric runtime values without core constructors.
    /// Anchor only those canonical types, keeping their independent decoder.
    pub fn capture_numeric(session: &mut Session, remaining: usize) -> Result<Self, SessionError> {
        let mut decoder = Self::new(remaining);
        decoder.capture_number_types(session)?;
        Ok(decoder)
    }

    /// Raw fragment tests have the shared runtime but no bootstrapped Session.
    /// Constructors anchor canonical types only; results are decoded from fields.
    pub fn capture_runtime_numeric(
        store: &mut StoreContextMut<'_, ()>,
        runtime: &wasmtime::Instance,
        remaining: usize,
    ) -> wasmtime::Result<Self> {
        let mut integer = [Val::null_any_ref()];
        runtime
            .get_func(&mut *store, "bigint-from-long")
            .unwrap()
            .call_rooted(&mut *store, &[Val::I64(1)], &mut integer)?;
        let mut denominator = [Val::null_any_ref()];
        runtime
            .get_func(&mut *store, "bigint-from-long")
            .unwrap()
            .call_rooted(&mut *store, &[Val::I64(3)], &mut denominator)?;
        let mut ratio = [Val::null_any_ref()];
        runtime
            .get_func(&mut *store, "ratio-literal")
            .unwrap()
            .call_rooted(
                &mut *store,
                &[integer[0].clone(), denominator[0].clone()],
                &mut ratio,
            )?;
        let mut decimal = [Val::null_any_ref()];
        runtime
            .get_func(&mut *store, "decimal-literal")
            .unwrap()
            .call_rooted(
                &mut *store,
                &[integer[0].clone(), Val::I32(0)],
                &mut decimal,
            )?;
        let mut decoder = Self::new(remaining);
        decoder.decimal_type = Some(
            non_null_ref(&decimal[0])?
                .rooted_struct(&mut *store)?
                .unwrap()
                .ty(&*store)?,
        );
        decoder.integer_type = Some(
            non_null_ref(&integer[0])?
                .rooted_struct(&mut *store)?
                .unwrap()
                .ty(&*store)?,
        );
        decoder.ratio_type = Some(
            non_null_ref(&ratio[0])?
                .rooted_struct(&mut *store)?
                .unwrap()
                .ty(&*store)?,
        );
        Ok(decoder)
    }
    fn capture_number_types(&mut self, session: &mut Session) -> Result<(), SessionError> {
        let integer = session.eval_probe("1N")?;
        self.integer_type = Some(session.inspect(&integer, |store, value| {
            non_null_ref(&value)?
                .rooted_struct(&mut store)?
                .ok_or_else(|| wasmtime::Error::msg("Missing canonical BigInt"))?
                .ty(&store)
        })?);
        let decimal = session.eval_probe("1M")?;
        self.decimal_type = Some(session.inspect(&decimal, |store, value| {
            non_null_ref(&value)?
                .rooted_struct(&mut store)?
                .ok_or_else(|| wasmtime::Error::msg("Missing canonical Decimal"))?
                .ty(&store)
        })?);
        let ratio = session.eval_probe("1/3")?;
        self.ratio_type = Some(session.inspect(&ratio, |store, value| {
            non_null_ref(&value)?
                .rooted_struct(&mut store)?
                .ok_or_else(|| wasmtime::Error::msg("Missing canonical Ratio"))?
                .ty(&store)
        })?);
        Ok(())
    }

    /// Capture descriptors from known core instances before user fixtures.
    /// Class closures can wrap their environment for function properties; a
    /// nominal instance carries its descriptor directly in object field0.
    pub fn capture(session: &mut Session, remaining: usize) -> Result<Self, SessionError> {
        let mut decoder = Self::new(remaining);
        for (source, class) in [
            (
                r#"(new suss.core/Keyword nil "decoder" "decoder" nil)"#,
                Class::Keyword,
            ),
            (
                r#"(new suss.core/Symbol nil "decoder" "decoder" 0 nil)"#,
                Class::Symbol,
            ),
            ("(new suss.core/UUID 0 0)", Class::Uuid),
            ("[]", Class::Vector),
            (
                "(new suss.core/VectorNode nil (suss.core/make-array 32))",
                Class::Node,
            ),
            // No source array sample: `array` makes object arrays (#425).
            ("(new suss.core/List nil 1 nil 1 nil)", Class::List),
            ("(new suss.core/EmptyList nil)", Class::EmptyList),
            ("(new suss.core/Cons nil 1 nil nil)", Class::Cons),
            (
                "(new suss.core/IndexedSeq (suss.core/array) 0 nil)",
                Class::IndexedSeq,
            ),
            (
                "(new suss.core/ChunkedSeq [] (suss.core/array) 0 0 nil nil)",
                Class::ChunkedSeq,
            ),
            ("(new suss.core/MapEntry nil nil nil)", Class::MapEntry),
            (
                "(new suss.core/PersistentArrayMap nil 0 (suss.core/array) nil)",
                Class::ArrayMap,
            ),
            (
                "(new suss.core/PersistentHashMap nil 0 nil false nil nil)",
                Class::HashMap,
            ),
            (
                "(new suss.core/PersistentHashSet nil (suss.core/hash-map) nil)",
                Class::HashSet,
            ),
            (
                "(new suss.core/PersistentTreeMap nil nil 0 nil nil)",
                Class::TreeMap,
            ),
            (
                "(new suss.core/PersistentTreeSet nil (new suss.core/PersistentTreeMap nil nil 0 nil nil) nil)",
                Class::TreeSet,
            ),
            (
                "(new suss.core/BlackNode nil nil nil nil nil)",
                Class::BlackNode,
            ),
            (
                "(new suss.core/RedNode nil nil nil nil nil)",
                Class::RedNode,
            ),
            (
                "(new suss.core/BitmapIndexedNode nil 0 (suss.core/array))",
                Class::BitmapNode,
            ),
            (
                "(new suss.core/ArrayNode nil 0 (suss.core/make-array 32))",
                Class::ArrayNode,
            ),
            (
                "(new suss.core/HashCollisionNode nil 0 0 (suss.core/array))",
                Class::CollisionNode,
            ),
            (
                "(new suss.core/ExceptionInfo \"decoder\" nil nil)",
                Class::ExceptionInfo,
            ),
        ] {
            decoder.capture_class(session, source, class)?;
        }
        decoder.capture_number_types(session)?;
        Ok(decoder)
    }

    /// Register a reviewed record declaration before running its tests.
    /// The constructor pins descriptor identity. A map or a structurally
    /// identical instance of another class cannot satisfy this check.
    pub fn capture_record(
        &mut self,
        session: &mut Session,
        qualified_name: &'static str,
        fields: &'static [&'static str],
    ) -> Result<(), SessionError> {
        let source = format!("(new {qualified_name}{})", " nil".repeat(fields.len()));
        self.capture_class(session, &source, Class::Record(qualified_name, fields))
    }

    /// Optional conformance sequence layouts. Reading their stored state must
    /// never call a lazy thunk, a protocol method, or the guest's seq/equality.
    #[allow(dead_code)]
    pub fn capture_sequences(&mut self, session: &mut Session) -> Result<(), SessionError> {
        for (source, class) in [
            (
                "(new suss.core/IntegerRangeChunk 0 1 1)",
                Class::IntegerRangeChunk,
            ),
            ("(new suss.core/Repeat nil 1 nil nil nil)", Class::Repeat),
            ("(new suss.core/LazySeq nil nil nil nil)", Class::LazySeq),
            (
                "(new suss.core/ChunkedCons nil nil nil nil)",
                Class::ChunkedCons,
            ),
            (
                "(new suss.core/ArrayChunk (suss.core/array) 0 0)",
                Class::ArrayChunk,
            ),
            (
                "(new suss.core/IntegerRange nil 0 1 1 1 nil)",
                Class::IntegerRange,
            ),
            ("(new suss.core/Range nil 0 1 1 nil nil nil)", Class::Range),
            (
                "(new suss.core/PersistentArrayMapSeq (suss.core/array) 0 nil)",
                Class::ArrayMapSeq,
            ),
            ("(new suss.core/KeySeq nil nil)", Class::KeySeq),
            ("(new suss.core/ValSeq nil nil)", Class::ValSeq),
            ("(new suss.core/RSeq [] 0 nil)", Class::RSeq),
            ("(new suss.core/Subvec nil [] 0 0 nil)", Class::Subvec),
            (
                "(new suss.core/NodeSeq nil (suss.core/array) 0 nil nil)",
                Class::NodeSeq,
            ),
            (
                "(new suss.core/ArrayNodeSeq nil (suss.core/array) 0 nil nil)",
                Class::ArrayNodeSeq,
            ),
            (
                "(new suss.core/PersistentTreeMapSeq nil nil true 0 nil)",
                Class::TreeSeq,
            ),
        ] {
            self.capture_class(session, source, class)?;
        }
        Ok(())
    }

    fn capture_class(
        &mut self,
        session: &mut Session,
        source: &str,
        class: Class,
    ) -> Result<(), SessionError> {
        let anchor = session.eval_probe(source)?;
        let (descriptor, owner_type) = session.inspect(&anchor, |mut store, value| {
            let owner_type = non_null_ref(&value)?
                .rooted_struct(&mut store)?
                .ok_or_else(|| wasmtime::Error::msg("Invalid canonical object storage"))?
                .ty(&store)?;
            let object = fields(&mut store, &value, 4)?;
            let descriptor = &object[0];
            let storage = fields(&mut store, descriptor, 6)?;
            if !matches!(storage[0], Val::I64(_)) {
                return Err(wasmtime::Error::msg(
                    "Invalid canonical descriptor identity",
                ));
            }
            Ok((
                non_null_ref(descriptor)?.to_owned_rooted(&mut store)?,
                owner_type,
            ))
        })?;
        self.canonical.push(Canonical {
            anchor,
            descriptor,
            owner_type,
            class,
        });
        Ok(())
    }

    pub fn decode_session(
        &mut self,
        session: &mut Session,
        value: &SessionValue,
    ) -> Result<Observation, SessionError> {
        // Check ownership/reset through the retained instance roots before using
        // descriptor handles. Numeric nominal IDs alone do not identify a Store.
        for canonical in &self.canonical {
            session.inspect(&canonical.anchor, |_, _| Ok(()))?;
        }
        session.inspect(value, |mut store, value| self.value(&mut store, &value, 0))
    }

    pub fn decode(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
    ) -> wasmtime::Result<Observation> {
        if !self.canonical.is_empty() {
            return Err(wasmtime::Error::msg(
                "Captured decoder requires decode_session ownership check",
            ));
        }
        self.value(store, value, 0)
    }

    /// Assertion-time observer path: the hook and canonical anchors belong to
    /// the same live Store. No Session reset, GC, guest call or lazy forcing here.
    pub fn snapshot_payload(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
    ) -> wasmtime::Result<Vec<Result<Observation, String>>> {
        let (class, data) = self.object(store, value)?;
        if class != Class::Vector {
            return Err(wasmtime::Error::msg(
                "Observation payload must be a canonical vector",
            ));
        }
        let count = count(store, &data[1])?;
        let values = self.vector_values(store, &data, 0, count, 0)?;
        Ok(values
            .iter()
            .map(|value| {
                self.value(store, value, 0)
                    .map_err(|error| format!("Host error: {error}"))
            })
            .collect())
    }

    fn value(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        if depth >= 128 {
            return Err(wasmtime::Error::msg("ABI2 decoder nesting limit"));
        }
        self.spend(1)?;
        if !matches!(value, Val::AnyRef(_)) {
            return Err(wasmtime::Error::msg(
                "Expected a reference ABI2 language value",
            ));
        }
        // Nil is a null eqref, so sentinels are decided before requiring a reference.
        if let Some(sentinel) = sentinel(store, value)? {
            return match sentinel {
                0 => Ok(Observation::Nil),
                2 => Ok(Observation::Bool(false)),
                4 => Ok(Observation::Bool(true)),
                _ => Err(wasmtime::Error::msg("Unknown ABI2 language sentinel")),
            };
        }
        let Val::AnyRef(Some(reference)) = value else {
            unreachable!("a null eqref is the nil sentinel");
        };
        if let Some(RuntimeNumber::Long(long)) = runtime_number(&mut *store, value)? {
            return Ok(Observation::Long(long));
        }
        if let Some(array) = reference.rooted_array(&mut *store)? {
            let ty = array.ty(&*store)?;
            if !matches!(ty.element_type(), StorageType::I16)
                || ty.mutability() != wasmtime::Mutability::Var
                || ty.finality() != wasmtime::Finality::Final
            {
                return Err(wasmtime::Error::msg("Expected UTF-16 language string"));
            }
            self.spend(array.len(&*store)? as usize)?;
            let units = array
                .elems(&mut *store)?
                .map(|value| {
                    value
                        .i32()
                        .map(|unit| unit as u16)
                        .ok_or_else(|| wasmtime::Error::msg("Malformed UTF-16 unit"))
                })
                .collect::<wasmtime::Result<Vec<_>>>()?;
            return Ok(Observation::String(units));
        }
        if let Some(structure) = reference.rooted_struct(&mut *store)? {
            let fields = structure.rooted_fields(&mut *store)?;
            if let [Val::F64(_)] = fields.as_slice() {
                return Ok(Observation::Number(number_bits(store, value)?));
            }
            if self.decimal_type.as_ref().is_some_and(|canonical| {
                wasmtime::StructType::eq(
                    &structure.ty(&*store).expect("live structure type"),
                    canonical,
                )
            }) {
                let [coefficient, Val::I32(scale)] = fields.as_slice() else {
                    return Err(wasmtime::Error::msg("Malformed Decimal storage"));
                };
                let Observation::BigInt(unscaled) = self.value(store, coefficient, depth + 1)?
                else {
                    return Err(wasmtime::Error::msg("Malformed Decimal coefficient"));
                };
                // Report the actual coefficient and preferred scale, including
                // zero's scale and trailing coefficient zeros. No normalization
                // or guest printer/equality can hide a wrong arithmetic result.
                return Ok(Observation::Decimal {
                    unscaled,
                    scale: *scale,
                });
            }
            if self.ratio_type.as_ref().is_some_and(|canonical| {
                wasmtime::StructType::eq(
                    &structure.ty(&*store).expect("live structure type"),
                    canonical,
                )
            }) {
                if fields.len() != 2 {
                    return Err(wasmtime::Error::msg("Malformed Ratio storage"));
                }
                let Observation::BigInt(numerator) = self.value(store, &fields[0], depth + 1)?
                else {
                    return Err(wasmtime::Error::msg("Malformed Ratio numerator"));
                };
                let Observation::BigInt(denominator) = self.value(store, &fields[1], depth + 1)?
                else {
                    return Err(wasmtime::Error::msg("Malformed Ratio denominator"));
                };
                if numerator == "0"
                    || denominator.starts_with('-')
                    || denominator == "0"
                    || denominator == "1"
                {
                    return Err(wasmtime::Error::msg("Malformed normalized Ratio"));
                }
                // Report the actual pair, without reducing it on the host:
                // an unnormalized guest result must differ from the oracle.
                return Ok(Observation::Ratio(numerator, denominator));
            }
            if self.integer_type.as_ref().is_some_and(|canonical| {
                wasmtime::StructType::eq(
                    &structure.ty(&*store).expect("live structure type"),
                    canonical,
                )
            }) {
                let [
                    Val::I32(sign),
                    Val::AnyRef(Some(limbs)),
                    Val::I32(used),
                    Val::I32(display),
                ] = fields.as_slice()
                else {
                    return Err(wasmtime::Error::msg("Malformed BigInt storage"));
                };
                let limbs = limbs
                    .rooted_array(&mut *store)?
                    .ok_or_else(|| wasmtime::Error::msg("Malformed BigInt limbs"))?;
                if !(-1..=1).contains(sign)
                    || *used < 0
                    || *used as u32 > limbs.len(&*store)?
                    || !(0..=1).contains(display)
                    || (*used == 0) != (*sign == 0)
                {
                    return Err(wasmtime::Error::msg("Malformed BigInt metadata"));
                }
                self.spend(*used as usize)?;
                let mut words = Vec::with_capacity(*used as usize);
                for index in 0..*used as u32 {
                    words.push(limbs.rooted_get(&mut *store, index)?.unwrap_i32() as u32);
                }
                if words.last() == Some(&0) {
                    return Err(wasmtime::Error::msg("Unnormalized BigInt magnitude"));
                }
                return Ok(Observation::BigInt(integer_decimal(*sign, &words)));
            }
            if fields.len() == 4 {
                let (class, args) = self.object(store, value)?;
                match class {
                    Class::Record(name, fields) => {
                        let mut entries = Vec::new();
                        for (key, field) in fields.iter().zip(&args) {
                            self.spend(1)?;
                            let key = Observation::Keyword(None, key.encode_utf16().collect());
                            entries.push((key, self.value(store, field, depth + 1)?));
                        }
                        // The physical suffix is __meta, __extmap, __hash.
                        // Only the extension map contributes visible entries.
                        match self.value(store, &args[fields.len() + 1], depth + 1)? {
                            Observation::Nil => (),
                            Observation::Map(extra) => entries.extend(extra),
                            _ => return Err(wasmtime::Error::msg("Invalid record extension map")),
                        }
                        return Ok(Observation::Record(name.replace('/', "."), entries));
                    }
                    Class::Uuid => {
                        let [most, least] = args.as_slice() else {
                            return Err(wasmtime::Error::msg("Malformed UUID field count"));
                        };
                        let Observation::Long(most) = self.value(store, most, depth + 1)? else {
                            return Err(wasmtime::Error::msg(
                                "Malformed UUID most-significant long",
                            ));
                        };
                        let Observation::Long(least) = self.value(store, least, depth + 1)? else {
                            return Err(wasmtime::Error::msg(
                                "Malformed UUID least-significant long",
                            ));
                        };
                        return Ok(Observation::Uuid { most, least });
                    }
                    Class::ExceptionInfo => {
                        return Ok(Observation::ExceptionInfo {
                            message: Box::new(self.value(store, &args[0], depth + 1)?),
                            data: Box::new(self.value(store, &args[1], depth + 1)?),
                            cause: Box::new(self.value(store, &args[2], depth + 1)?),
                        });
                    }
                    Class::Keyword | Class::Symbol => {
                        let keyword = class == Class::Keyword;
                        if args.len() != if keyword { 4 } else { 5 } {
                            return Err(wasmtime::Error::msg("Malformed identifier field count"));
                        }
                        let namespace = match self.value(store, &args[0], depth + 1)? {
                            Observation::Nil => None,
                            Observation::String(units) => Some(units),
                            _ => {
                                return Err(wasmtime::Error::msg("Malformed identifier namespace"));
                            }
                        };
                        let Observation::String(name) = self.value(store, &args[1], depth + 1)?
                        else {
                            return Err(wasmtime::Error::msg("Malformed identifier name"));
                        };
                        return Ok(if keyword {
                            Observation::Keyword(namespace, name)
                        } else {
                            Observation::Symbol(namespace, name)
                        });
                    }
                    Class::ArrayMap | Class::HashMap | Class::TreeMap => {
                        return self.map(store, class, &args, depth);
                    }
                    Class::HashSet | Class::TreeSet => {
                        let (map_class, map_data) = self.object(store, &args[1])?;
                        let valid = if class == Class::TreeSet {
                            map_class == Class::TreeMap
                        } else {
                            matches!(map_class, Class::ArrayMap | Class::HashMap)
                        };
                        if !valid {
                            return Err(wasmtime::Error::msg(if class == Class::TreeSet {
                                "Sorted set needs canonical backing tree map"
                            } else {
                                "Hash set needs canonical backing map"
                            }));
                        }
                        let Observation::Map(pairs) =
                            self.map(store, map_class, &map_data, depth)?
                        else {
                            unreachable!()
                        };
                        return Ok(Observation::Set(
                            pairs.into_iter().map(|(key, _)| key).collect(),
                        ));
                    }
                    Class::Vector => return self.vector(store, &args, depth),
                    Class::Subvec => {
                        let start = count_field(store, &args[2])?;
                        let end = count_field(store, &args[3])?;
                        return Ok(Observation::Vector(self.indexed_slice(
                            store,
                            &args[1],
                            start,
                            end,
                            depth + 1,
                        )?));
                    }
                    Class::RSeq => {
                        let last = count_field(store, &args[1])?;
                        let end = last.checked_add(1).ok_or_else(|| {
                            wasmtime::Error::msg("Reverse sequence index overflow")
                        })?;
                        let mut items = self.indexed_slice(store, &args[0], 0, end, depth + 1)?;
                        items.reverse();
                        return Ok(Observation::List(items));
                    }
                    Class::IndexedSeq => return self.indexed(store, &args, depth),
                    Class::ChunkedSeq => return self.chunked(store, &args, depth),
                    Class::MapEntry | Class::BlackNode | Class::RedNode => {
                        return Ok(Observation::Vector(vec![
                            self.value(store, &args[0], depth + 1)?,
                            self.value(store, &args[1], depth + 1)?,
                        ]));
                    }
                    Class::List
                    | Class::Repeat
                    | Class::EmptyList
                    | Class::Cons
                    | Class::LazySeq
                    | Class::ChunkedCons => {
                        return self.list(store, value, depth);
                    }
                    Class::IntegerRange | Class::Range => return self.range(store, class, &args),
                    Class::ArrayMapSeq => return self.array_map_seq(store, &args, depth, None),
                    Class::NodeSeq | Class::ArrayNodeSeq => {
                        return self.hash_seq(store, class, &args, depth, None);
                    }
                    Class::TreeSeq => return self.tree_seq(store, &args, depth, None),
                    Class::KeySeq | Class::ValSeq => {
                        return self.entry_sequence(
                            store,
                            &args[0],
                            if class == Class::KeySeq { 0 } else { 1 },
                            depth + 1,
                        );
                    }
                    _ => (),
                }
            }
        }
        Err(wasmtime::Error::msg("Unsupported ABI2 value layout"))
    }

    fn object(
        &self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
    ) -> wasmtime::Result<(Class, Vec<Val>)> {
        let owner = fields(store, value, 4)?;
        let descriptor = non_null_ref(&owner[0])?;
        for canonical in &self.canonical {
            let captured = canonical.descriptor.to_rooted(&mut *store);
            if Rooted::ref_eq(&*store, descriptor, &captured)? {
                let ty = non_null_ref(value)?
                    .rooted_struct(&mut *store)?
                    .unwrap()
                    .ty(&*store)?;
                if !wasmtime::StructType::eq(&ty, &canonical.owner_type) {
                    return Err(wasmtime::Error::msg("Malformed nominal owner layout"));
                }
                let args = non_null_ref(&owner[1])?
                    .rooted_array(&mut *store)?
                    .ok_or_else(|| wasmtime::Error::msg("Malformed nominal field storage"))?;
                let expected = match canonical.class {
                    Class::Keyword
                    | Class::Cons
                    | Class::ArrayMap
                    | Class::CollisionNode
                    | Class::LazySeq
                    | Class::ChunkedCons => 4,
                    Class::Symbol
                    | Class::List
                    | Class::NodeSeq
                    | Class::ArrayNodeSeq
                    | Class::TreeSeq
                    | Class::BlackNode
                    | Class::RedNode
                    | Class::Subvec
                    | Class::TreeMap => 5,
                    Class::Vector | Class::HashMap | Class::ChunkedSeq | Class::IntegerRange => 6,
                    Class::Range => 7,
                    Class::IntegerRangeChunk => 3,
                    Class::Repeat => 5,
                    Class::Record(_, fields) => (fields.len() + 3) as u32,
                    Class::Node | Class::KeySeq | Class::ValSeq | Class::Uuid => 2,
                    Class::IndexedSeq
                    | Class::MapEntry
                    | Class::HashSet
                    | Class::TreeSet
                    | Class::BitmapNode
                    | Class::ArrayNode
                    | Class::ExceptionInfo
                    | Class::ArrayChunk
                    | Class::ArrayMapSeq
                    | Class::RSeq => 3,
                    Class::SourceArray => 2,
                    Class::EmptyList => 1,
                };
                if args.len(&*store)? != expected {
                    return Err(wasmtime::Error::msg("Malformed nominal field count"));
                }
                return Ok((canonical.class, args.rooted_elements(&mut *store)?));
            }
        }
        Err(wasmtime::Error::msg("Unsupported ABI2 value layout"))
    }

    fn spend(&mut self, count: usize) -> wasmtime::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .ok_or_else(|| wasmtime::Error::msg("ABI2 decoder traversal limit"))?;
        Ok(())
    }
}

fn non_null_ref(value: &Val) -> wasmtime::Result<&Rooted<AnyRef>> {
    match value {
        Val::AnyRef(Some(wasmtime::MaybeRooted::Rooted(reference))) => Ok(reference),
        _ => Err(wasmtime::Error::msg("Expected non-null ABI2 reference")),
    }
}

fn fields(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    count: usize,
) -> wasmtime::Result<Vec<Val>> {
    let structure = non_null_ref(value)?
        .rooted_struct(&mut *store)?
        .ok_or_else(|| wasmtime::Error::msg("Expected ABI2 structure"))?;
    let fields = structure.rooted_fields(&mut *store)?;
    if fields.len() != count {
        return Err(wasmtime::Error::msg(
            "Unexpected ABI2 structure field count",
        ));
    }
    Ok(fields)
}

/// A runtime integer field or double as a double's bits; integer fields such
/// as counts and hash words are longs.
fn number_bits(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<u64> {
    if let Some(RuntimeNumber::Long(long)) = runtime_number(&mut *store, value)? {
        return Ok((long as f64).to_bits());
    }
    let structure = non_null_ref(value)?
        .rooted_struct(&mut *store)?
        .ok_or_else(|| wasmtime::Error::msg("Expected ABI2 number box"))?;
    let ty = structure.ty(&*store)?;
    let field = ty
        .field(0)
        .ok_or_else(|| wasmtime::Error::msg("Malformed ABI2 number box"))?;
    if ty.fields().len() != 1
        || ty.finality() != wasmtime::Finality::Final
        || field.mutability() != wasmtime::Mutability::Const
        || !matches!(
            field.element_type(),
            StorageType::ValType(wasmtime::ValType::F64)
        )
    {
        return Err(wasmtime::Error::msg("Malformed ABI2 number box"));
    }
    let Val::F64(bits) = structure.rooted_field(&mut *store, 0)? else {
        return Err(wasmtime::Error::msg("Malformed ABI2 number box"));
    };
    Ok(bits)
}

fn count_field(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<usize> {
    let number = f64::from_bits(number_bits(store, value)?);
    if !number.is_finite() || number < 0.0 || number.fract() != 0.0 || number > 1_000_000.0 {
        return Err(wasmtime::Error::msg("Invalid bounded collection integer"));
    }
    Ok(number as usize)
}
fn count(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<usize> {
    count_field(store, value)
}

fn sentinel(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Option<u32>> {
    sentinel_tag(&mut *store, value)
}
fn internal_absent(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<bool> {
    // Undefined (6) is allowed only for private unused trie storage, never as an observed language value.
    Ok(matches!(sentinel(store, value)?, Some(0 | 6)))
}
fn signed_word(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<u32> {
    let number = f64::from_bits(number_bits(store, value)?);
    if !number.is_finite()
        || number.fract() != 0.0
        || number < i32::MIN as f64
        || number > i32::MAX as f64
    {
        return Err(wasmtime::Error::msg("Invalid signed hash word"));
    }
    Ok(number as i32 as u32)
}

#[cfg(test)]
mod adversarial_owner {
    use super::*;
    #[test]
    fn indexed_string_rejects_immutable_utf16_backing() {
        let mut session = Session::new_repl().unwrap();
        let mut decoder = Decoder::capture(&mut session, 4096).unwrap();
        let anchor = session
            .eval_probe("(new suss.core/IndexedSeq \"A\" 0 nil)")
            .unwrap();
        session
            .inspect(&anchor, |mut store, canonical| {
                let owner = fields(&mut store, &canonical, 4)?;
                let data = non_null_ref(&owner[1])?.rooted_array(&mut store)?.unwrap();
                let ty = wasmtime::ArrayType::new(
                    store.engine(),
                    wasmtime::FieldType::new(wasmtime::Mutability::Const, StorageType::I16),
                );
                let allocator = wasmtime::ArrayRefPre::new(&mut store, ty);
                let backing = wasmtime::ArrayRef::new(&mut store, &allocator, &Val::I32(65), 1)?;
                data.set(&mut store, 0, Val::from(backing.to_anyref()))?;
                assert!(
                    decoder.value(&mut store, &canonical, 0).is_err(),
                    "an indexed language string needs mutable ABI2 UTF16 backing"
                );
                Ok(())
            })
            .unwrap();
    }
    #[test]
    fn canonical_descriptor_does_not_validate_foreign_owner_layout() {
        let mut session = Session::new_repl().unwrap();
        let mut decoder = Decoder::capture(&mut session, 4096).unwrap();
        let anchor = session.eval(":ready").unwrap();
        session
            .inspect(&anchor, |mut store, canonical| {
                let data = fields(&mut store, &canonical, 4)?;
                let canonical_type = canonical
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap()
                    .ty(&store)?;
                let ty = wasmtime::StructType::new(
                    store.engine(),
                    (0..4).map(|_| {
                        wasmtime::FieldType::new(
                            wasmtime::Mutability::Const,
                            wasmtime::StorageType::ValType(wasmtime::ValType::Ref(
                                wasmtime::RefType::EQREF,
                            )),
                        )
                    }),
                )?;
                assert!(!wasmtime::StructType::eq(&canonical_type, &ty));
                let allocator = wasmtime::StructRefPre::new(&mut store, ty);
                let owner = wasmtime::StructRef::new(&mut store, &allocator, &data)?;
                // This internal raw fixture shares the inspected Store and retains
                // the genuine descriptor and fields. Only the owner Wasm layout is
                // foreign; no ownership bypass is exposed by the decoder API.
                let value = Val::from(owner.to_anyref());
                assert!(
                    decoder.value(&mut store, &value, 0).is_err(),
                    "a canonical descriptor must not validate a foreign owner layout"
                );
                Ok(())
            })
            .unwrap();
    }
}

/// Independent host conversion, using base 10^9 digits and u64 intermediates.
/// Never calls a guest printer, comparison, hash, or arithmetic function.
pub fn integer_decimal(sign: i32, words: &[u32]) -> String {
    let mut decimal = vec![0_u32];
    for word in words.iter().rev() {
        let mut carry = u64::from(*word);
        for digit in &mut decimal {
            let value = (u64::from(*digit) << 32) + carry;
            *digit = (value % 1_000_000_000) as u32;
            carry = value / 1_000_000_000;
        }
        while carry != 0 {
            decimal.push((carry % 1_000_000_000) as u32);
            carry /= 1_000_000_000;
        }
    }
    let mut text = if sign < 0 {
        "-".to_owned()
    } else {
        String::new()
    };
    text.push_str(&decimal.pop().unwrap().to_string());
    for digit in decimal.iter().rev() {
        use std::fmt::Write;
        write!(&mut text, "{digit:09}").unwrap();
    }
    text
}
