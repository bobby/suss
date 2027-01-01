use crate::portable_session::gc::*;
use super::*;

pub(super) fn decode(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Form> {
    decode_datum::<Form>(store, value, classes, span, depth, budget)
}
pub(super) fn decode_datum<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<T> {
    let pushed = enter_active(
        store,
        value,
        budget,
        "Cyclic runtime value cannot be transported as macro data",
        false,
    )?;
    let result = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
        decode_datum_inner(store, value, classes, span, depth, budget)
    });
    leave_active(budget, pushed);
    result
}
pub(super) fn decode_datum_inner<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<T> {
    spend(store, budget)?;
    if let Some(native) = &mut budget.native {
        if let Some(kind) = native.constant(store, value, classes, depth, &budget.interrupt)? {
            return Ok(T::plain(Form { span: span.clone(), metadata: vec![], kind }));
        }
    }
    if let Some(calls) = budget.display {
        if let Some(leaf) = calls.read(store, *value)? {
            return T::opaque(leaf);
        }
    }
    let mut reader_metadata = vec![];
    let tag = sentinel(store, value)?;
    let long = match runtime_number(&mut *store, value)? {
        Some(RuntimeNumber::Long(long)) => Some(long),
        _ => None,
    };
    // Nil has no reference; other sentinels and an i31 long need none.
    let reference = match (tag, long) {
        (None, None) => Some(reference(value)?),
        _ => None,
    };
    let kind = if let Some(long) = long {
        DecodedKind::Plain(Kind::Long(long))
    } else if let Some(tag) = tag {
        match tag {
            0 => DecodedKind::Plain(Kind::Nil),
            2 => DecodedKind::Plain(Kind::Bool(false)),
            4 => DecodedKind::Plain(Kind::Bool(true)),
            _ => return Err(error("Unknown language sentinel")),
        }
    } else if let Some(reference) = reference
        && let Some(array) = reference.rooted_array(&mut *store)?
    {
        if !matches!(array.ty(&*store)?.element_type(), wasmtime::StorageType::I16) {
            return Err(error("A macro can't return an array"));
        }
        DecodedKind::Plain(Kind::String(text(store, value, budget)?))
    } else {
        let structure = reference
            .expect("a non-sentinel value has a reference")
            .rooted_struct(&mut *store)?
            .ok_or_else(|| error("Unsupported macro value"))?;
        // Scalar boxes and nominal objects have fixed ABI widths. Checking
        // metadata first keeps hostile arbitrary-width structs off the copying
        // path; this logical decoder does not admit other representations.
        if !matches!(structure.ty(&*store)?.fields().len(), 1 | 2 | 4) {
            code_data(store, value, budget)?;
            return Err(error("Unexpected structure layout"));
        }
        let values = structure.rooted_fields(&mut *store)?;
        if let [Val::F64(bits)] = values.as_slice() {
            DecodedKind::Plain(Kind::Number(f64::from_bits(*bits)))
        } else if let [Val::AnyRef(Some(_)), Val::AnyRef(Some(_))] = values.as_slice() {
            // An array of chars or shorts has the same layout as a Ratio.
            if super::reference(&values[0])?.rooted_array(&mut *store)?.is_some() || super::reference(&values[1])?.rooted_array(&mut *store)?.is_some() {
                code_data(store, value, budget)?;
            }
            let numerator = decode(store, &values[0], classes, span, depth+1, budget)?;
            let denominator = decode(store, &values[1], classes, span, depth+1, budget)?;
            let integer = |form: Form| match &form.kind {
                Kind::Exact(number) => match &number.value {
                    suss_reader::forms::ExactValue::Integer { value, .. } => Ok(value.clone()),
                    _ => Err(error("Invalid Ratio integer")),
                },
                _ => Err(error("Invalid Ratio integer")),
            };
            let numerator = integer(numerator)?;
            let denominator = integer(denominator)?;
            if num_traits::Zero::is_zero(&numerator) || !num_traits::Signed::is_positive(&denominator) || num_traits::One::is_one(&denominator) {
                return Err(error("Invalid normalized Ratio"));
            }
            DecodedKind::Plain(Kind::Exact(suss_reader::forms::ExactNumber::ratio(num_traits::Signed::is_negative(&numerator), numerator.to_u32_digits().1, denominator.to_u32_digits().1)))
        } else if let [Val::AnyRef(Some(_)), Val::I32(scale)] = values.as_slice() {
            let integer = decode(store, &values[0], classes, span, depth+1, budget)?;
            let Kind::Exact(number) = &integer.kind else { return Err(error("Invalid Decimal unscaled integer")); };
            let suss_reader::forms::ExactValue::Integer { value, .. } = &number.value else { return Err(error("Invalid Decimal unscaled integer")); };
            DecodedKind::Plain(Kind::Exact(suss_reader::forms::ExactNumber::decimal(
                num_traits::Signed::is_negative(value), value.to_u32_digits().1, *scale)))
        } else if let [Val::I32(sign), Val::AnyRef(Some(limbs)), Val::I32(used), Val::I32(display)] = values.as_slice() {
            if !(-1..=1).contains(sign) || *used < 0 || !(0..=1).contains(display) { return Err(error("Invalid BigInt metadata")); }
            let array = limbs.rooted_array(&mut *store)?.ok_or_else(|| error("Invalid BigInt magnitude"))?;
            if *used as u32 > array.len(&*store)? { return Err(error("Invalid BigInt length")); }
            let mut digits = Vec::new();
            for index in 0..*used as u32 {
                charge_read_work(store, 1, budget)?;
                digits.push(array.rooted_get(&mut *store, index)?.unwrap_i32() as u32);
            }
            DecodedKind::Plain(Kind::Exact(suss_reader::forms::ExactNumber::integer(*sign < 0, digits, *display == 0)))
        } else {
            // The entries under a key sequence can be any sequence.
            if matches!(class_of(store, value, classes)?, None | Some(Class::KeySeq))
                && let Some(value) = code_data(store, value, budget)?
            {
                return decode_datum(store, &value, classes, span, depth + 1, budget);
            }
            let (class, data) = object_with_budget(store, value, classes, budget)?;
            let slot = match class {
                Class::Symbol => Some(4),
                Class::PersistentVector
                | Class::PersistentArrayMap
                | Class::PersistentHashMap
                | Class::PersistentHashSet
                | Class::NodeSeq
                | Class::ArrayNodeSeq
                | Class::List
                | Class::Cons
                | Class::EmptyList
                | Class::LazySeq => Some(0),
                Class::ChunkedCons => Some(2),
                Class::IndexedSeq | Class::PersistentArrayMapSeq => Some(2),
                Class::ChunkedSeq => Some(4),
                Class::KeySeq => Some(1),
                Class::PersistentQueue => Some(0),
                _ => None,
            };
            if let Some(value) = slot.and_then(|index| data.get(index)) {
                reader_metadata = metadata(store, value, classes, span, depth, budget)?;
            }
            match class {
                Class::Pattern => {
                    if data.len() != 2 { return Err(error("Invalid Pattern field layout")); }
                    let source = text(store, &data[0], budget)?;
                    let literal = suss_reader::pattern::PatternLiteral::compile(&source)
                        .map_err(|failure| error(&failure.to_string()))?;
                    if !matches!(runtime_number(&mut *store, &data[1])?, Some(RuntimeNumber::Long(flags)) if flags == i64::from(literal.source().flags())) {
                        return Err(error("Invalid Pattern flags"));
                    }
                    DecodedKind::Plain(Kind::Pattern(literal))
                }
                Class::Instant => {
                    let [field] = data.as_slice() else { return Err(error("Invalid instant layout")) };
                    let millis = match runtime_number(&mut *store, field)? {
                        Some(RuntimeNumber::Long(n)) => n,
                        Some(RuntimeNumber::Double(n)) if n.fract() == 0.0 && n.abs() <= 8.64e15 => n as i64,
                        _ => return Err(error("Invalid instant milliseconds")),
                    };
                    DecodedKind::Plain(Kind::Instant(suss_reader::instant::Instant(millis)))
                }
                Class::Uuid => {
                    if data.len() != 2 { return Err(error("Invalid UUID field layout")); }
                    let half = |store: &mut StoreContextMut<'_, ()>, value: &Val| {
                        match runtime_number(store, value)? {
                            Some(RuntimeNumber::Long(value)) => Ok(value),
                            _ => Err(error("Invalid UUID long field")),
                        }
                    };
                    DecodedKind::Plain(Kind::Uuid(suss_reader::uuid::Uuid {
                        most: half(store, &data[0])?, least: half(store, &data[1])?,
                    }))
                }
                Class::Symbol | Class::Keyword => {
                    let count = if matches!(class, Class::Symbol) { 5 } else { 4 };
                    if data.len() != count {
                        return Err(error("Invalid identifier field layout"));
                    }
                    let namespace = if nil(store, &data[0])? {
                        None
                    } else {
                        Some(name(store, &data[0], budget)?)
                    };
                    let name = name(store, &data[1], budget)?;
                    if budget.source_valid.is_some() {
                        let fqn = text(store, &data[2], budget)?;
                        let expected = namespace.as_deref().into_iter()
                            .flat_map(|ns| ns.encode_utf16().chain(std::iter::once(b'/' as u16)))
                            .chain(name.encode_utf16());
                        let mut index = 0;
                        let mut matches = true;
                        for unit in expected {
                            charge_read_work(store, 1, budget)?;
                            if fqn.get(index) != Some(&unit) { matches = false; }
                            index += 1;
                        }
                        charge_read_work(store, 1, budget)?;
                        if index != fqn.len() { matches = false; }
                        if !matches { budget.source_valid = Some(false); }
                    }
                    if count == 5 {
                        match suss_reader::forms::ExactNumber::from_symbol(namespace.as_deref(), &name) {
                            Some(number) => DecodedKind::Plain(Kind::Exact(number)),
                            None => DecodedKind::Plain(Kind::Symbol(suss_reader::Symbol { namespace, name })),
                        }
                    } else {
                        DecodedKind::Plain(Kind::Keyword(suss_reader::Keyword { namespace, name }))
                    }
                }
                Class::PersistentVector => {
                    DecodedKind::Vector(vector(store, &data, classes, span, depth, budget)?)
                }
                Class::PersistentArrayMap => {
                    if data.len() != 4 {
                        return Err(error("Invalid persistent array map field layout"));
                    }
                    let count = integer(store, &data[1])?;
                    let entries = source_elements(store, &data[2], classes, budget)?;
                    if count.checked_mul(2) != Some(entries.len()) {
                        return Err(error("Map count disagrees with pair storage"));
                    }
                    DecodedKind::Map(
                        entries
                            .iter()
                            .map(|entry| {
                                decode_datum(store, entry, classes, span, depth + 1, budget)
                            })
                            .collect::<wasmtime::Result<Vec<_>>>()?,
                    )
                }
                Class::PersistentHashMap => {
                    DecodedKind::Map(hash_map(store, &data, classes, span, depth, budget)?)
                }
                Class::PersistentHashSet => {
                    if data.len() != 3 {
                        return Err(error("Invalid persistent hash set field layout"));
                    }
                    let (map_class, map_data) = object_with_budget(store, &data[1], classes, budget)?;
                    let entries = match map_class {
                        Class::PersistentHashMap => {
                            hash_map_pairs(store, &map_data, classes, budget)?
                        }
                        Class::PersistentArrayMap => {
                            if map_data.len() != 4 {
                                return Err(error("Invalid set array map layout"));
                            }
                            let count = integer(store, &map_data[1])?;
                            let entries = source_elements(store, &map_data[2], classes, budget)?;
                            if count.checked_mul(2) != Some(entries.len()) {
                                return Err(error("Set count disagrees with array map storage"));
                            }
                            entries
                        }
                        _ => return Err(error("Set needs a canonical persistent backing map")),
                    };
                    if budget.source_valid.is_some() {
                        charge_read_work(store, 1, budget)?;
                        // The compiler's backing maps are constructed with nil
                        // metadata, independently of the enclosing set metadata.
                        if sentinel(store, &map_data[0])? != Some(0) {
                            budget.source_valid = Some(false);
                        }
                    }
                    DecodedKind::Set(
                        entries
                            .chunks_exact(2)
                            .map(|pair| {
                                if budget.source_valid.is_some() {
                                    charge_read_work(store, 1, budget)?;
                                    // Native source set construction stores nil
                                    // values; logical set decoding otherwise
                                    // visits only the keys of its backing map.
                                    if sentinel(store, &pair[1])? != Some(0) {
                                        budget.source_valid = Some(false);
                                    }
                                }
                                decode_datum(store, &pair[0], classes, span, depth + 1, budget)
                            })
                            .collect::<wasmtime::Result<Vec<_>>>()?,
                    )
                }
                Class::BitmapIndexedNode | Class::ArrayNode | Class::HashCollisionNode => {
                    return Err(unsupported_datum(budget, "Hash trie nodes"));
                }
                Class::MapEntry => {
                    if data.len() != 3 {
                        return Err(error("Invalid map entry field layout"));
                    }
                    DecodedKind::Vector(
                        data[..2]
                            .iter()
                            .map(|entry| {
                                decode_datum(store, entry, classes, span, depth + 1, budget)
                            })
                            .collect::<wasmtime::Result<Vec<_>>>()?,
                    )
                }
                Class::PersistentArrayMapSeq
                | Class::ChunkedSeq
                | Class::NodeSeq
                | Class::ArrayNodeSeq => {
                    DecodedKind::List(sequence(store, value, classes, span, depth, budget)?)
                }
                Class::KeySeq => {
                    if data.len() != 2 {
                        return Err(error("Invalid key sequence field layout"));
                    }
                    DecodedKind::List(
                        map_sequence_pairs(store, &data[0], classes, 0, budget)?
                            .chunks_exact(2)
                            .map(|pair| {
                                decode_datum(store, &pair[0], classes, span, depth + 1, budget)
                            })
                            .collect::<wasmtime::Result<Vec<_>>>()?,
                    )
                }
                Class::ArrayChunk => return Err(unsupported_datum(budget, "Array chunks")),
                Class::LazySeq | Class::ChunkedCons => {
                    DecodedKind::List(sequence(store, value, classes, span, depth, budget)?)
                }
                Class::VectorNode => return Err(unsupported_datum(budget, "Vector trie nodes")),
                Class::List | Class::Cons | Class::EmptyList | Class::IndexedSeq => {
                    DecodedKind::List(sequence(store, value, classes, span, depth, budget)?)
                }
                Class::PersistentQueue => {
                    // Fields: meta, count, front (a seq or nil), rear (a vector).
                    if data.len() != 5 {
                        return Err(error("Invalid persistent queue field layout"));
                    }
                    budget.source_valid = budget.source_valid.map(|_| false);
                    let mut items = if nil(store, &data[2])? {
                        vec![]
                    } else {
                        sequence(store, &data[2], classes, span, depth, budget)?
                    };
                    let (rear_class, rear) = object_with_budget(store, &data[3], classes, budget)?;
                    if rear_class != Class::PersistentVector {
                        return Err(error("Queue needs a persistent vector rear"));
                    }
                    items.extend(vector(store, &rear, classes, span, depth, budget)?);
                    if integer(store, &data[1])? != items.len() {
                        return Err(error("Queue count disagrees with its elements"));
                    }
                    DecodedKind::Queue(items)
                }
            }
        }
    };
    Ok(match kind {
        DecodedKind::Plain(kind) => T::plain(Form {
            span: span.clone(),
            metadata: reader_metadata,
            kind,
        }),
        DecodedKind::List(items) => T::collection(
            DisplayCollection::List,
            items,
            span.clone(),
            reader_metadata,
        ),
        DecodedKind::Vector(items) => T::collection(
            DisplayCollection::Vector,
            items,
            span.clone(),
            reader_metadata,
        ),
        DecodedKind::Map(items) => {
            T::collection(DisplayCollection::Map, items, span.clone(), reader_metadata)
        }
        DecodedKind::Set(items) => {
            T::collection(DisplayCollection::Set, items, span.clone(), reader_metadata)
        }
        DecodedKind::Queue(items) => {
            T::collection(DisplayCollection::Queue, items, span.clone(), reader_metadata)
        }
    })
}
