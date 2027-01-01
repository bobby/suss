use crate::portable_session::gc::*;
use super::*;

pub(super) fn sequence<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<T>> {
    let pushed = enter_active(
        store,
        value,
        budget,
        "Cyclic runtime sequence cannot be transported as macro data",
        true,
    )?;
    let result = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
        sequence_inner(store, value, classes, span, depth, budget)
    });
    leave_active(budget, pushed);
    result
}
pub(super) fn sequence_inner<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<T>> {
    let mut cursor = value.clone();
    let mut items = Vec::new();
    let mut counts = Vec::new();
    let mut cursor_roots = Vec::<Val>::new();
    let mut first_segment = true;
    loop {
        if absent(store, &cursor)? {
            break;
        }
        for prior in &cursor_roots {
            charge_read_work(store, 1, budget)?;
            if Rooted::ref_eq(&*store, reference(prior)?, reference(&cursor)?)? {
                return Err(error(
                    "Cyclic runtime sequence cannot be transported as macro data",
                ));
            }
        }
        cursor_roots.push(cursor.clone());
        spend(store, budget)?;
        if reference(&cursor)?.rooted_array(&mut *store)?.is_some() {
            for unit in text(store, &cursor, budget)? {
                spend(store, budget)?;
                items.push(T::plain(Form {
                    span: span.clone(),
                    metadata: vec![],
                    kind: Kind::String(vec![unit]),
                }));
            }
            break;
        }
        // The rest of a list can be any collection, as in `(list ~@#{1 2}).
        if matches!(class_of(store, &cursor, classes)?, None | Some(Class::KeySeq | Class::PersistentHashSet
                | Class::PersistentArrayMap | Class::PersistentHashMap | Class::MapEntry | Class::PersistentQueue))
            && let Some(rest) = code_rest(store, &cursor, budget)?
        {
            cursor = rest;
            continue;
        }
        let (class, data) = object_with_budget(store, &cursor, classes, budget)?;
        match class {
            Class::LazySeq => {
                if data.len() != 4 {
                    return Err(error("Invalid lazy sequence field layout"));
                }
                if !first_segment {
                    metadata(store, &data[0], classes, span, depth, budget)?;
                }
                // Invoke source sval only for the captured canonical nominal type.
                // It preserves thunk retry/cache behavior; the host normalizes
                // its known sequence storage without mutable class-cell lookups.
                let calls = budget
                    .calls
                    .as_ref()
                    .ok_or_else(|| error("Lazy data needs fueled source realization"))?;
                // The captured sval is an Object method: use the runtime's
                // receiver-aware dispatch, including exception-safe CURRENT_THIS
                // restoration, rather than treating the method as an IFn.
                let mut result = [Val::null_any_ref()];
                budget.lazy_calls.set(budget.lazy_calls.get().saturating_add(1));
                // Observational reads never replace an invocation error. This
                // delta includes callback-triggered host charges, not just Wasm.
                let fuel_before = if budget.profile { store.get_fuel().ok() } else { None };
                if budget.profile {
                    eprintln!("macro-lazy-invoke call={} stage=before fuel={fuel_before:?}",
                        budget.lazy_calls.get());
                }
                let invoked = calls.invoke_method.call_rooted(
                    &mut *store,
                    &[calls.function.clone(), cursor.clone()],
                    &mut result,
                );
                if budget.profile {
                    let fuel_after = store.get_fuel().ok();
                    let delta = fuel_before.zip(fuel_after)
                        .and_then(|(before, after)| before.checked_sub(after));
                    eprintln!("macro-lazy-invoke call={} stage=after fuel={fuel_after:?} delta={delta:?} success={}",
                        budget.lazy_calls.get(), invoked.is_ok());
                }
                invoked?;
                cursor = result[0].clone();
            }
            Class::ChunkedCons => {
                if data.len() != 4 {
                    return Err(error("Invalid chunked cons field layout"));
                }
                if !first_segment {
                    metadata(store, &data[2], classes, span, depth, budget)?;
                }
                // A range has chunks of its own type.
                if class_of(store, &data[0], classes)? != Some(Class::ArrayChunk)
                    && let Some(rest) = code_rest(store, &cursor, budget)?
                {
                    cursor = rest;
                    continue;
                }
                let (class, chunk) = object_with_budget(store, &data[0], classes, budget)?;
                if class != Class::ArrayChunk || chunk.len() != 3 {
                    return Err(error("Chunked cons needs canonical array chunk storage"));
                }
                let entries = source_elements(store, &chunk[0], classes, budget)?;
                let start = integer(store, &chunk[1])?;
                let end = integer(store, &chunk[2])?;
                if start >= end || end > entries.len() {
                    return Err(error("Invalid array chunk cursor"));
                }
                for entry in &entries[start..end] {
                    items.push(decode_datum(
                        store,
                        entry,
                        classes,
                        span,
                        depth + 1,
                        budget,
                    )?);
                }
                cursor = data[1].clone();
            }
            Class::PersistentVector => {
                if !first_segment && !data.is_empty() {
                    metadata(store, &data[0], classes, span, depth, budget)?;
                }
                items.extend(vector(store, &data, classes, span, depth, budget)?);
                break;
            }
            Class::EmptyList => {
                if data.len() != 1 {
                    return Err(error("Invalid empty list layout"));
                }
                if !first_segment {
                    metadata(store, &data[0], classes, span, depth, budget)?;
                }
                break;
            }
            Class::List | Class::Cons => {
                let count = if matches!(class, Class::List) { 5 } else { 4 };
                if data.len() != count {
                    return Err(error("Invalid sequence field layout"));
                }
                if !first_segment {
                    metadata(store, &data[0], classes, span, depth, budget)?;
                }
                if count == 5 {
                    let Some(count) = number(store, &data[3])? else {
                        return Err(error("Invalid list count"));
                    };
                    counts.push((items.len(), count));
                }
                items.push(decode_datum(
                    store,
                    &data[1],
                    classes,
                    span,
                    depth + 1,
                    budget,
                )?);
                cursor = data[2].clone();
            }
            Class::KeySeq => {
                if data.len() != 2 {
                    return Err(error("Invalid key sequence field layout"));
                }
                if !first_segment {
                    metadata(store, &data[1], classes, span, depth, budget)?;
                }
                for pair in map_sequence_pairs(store, &data[0], classes, 0, budget)?.chunks_exact(2)
                {
                    items.push(decode_datum(
                        store,
                        &pair[0],
                        classes,
                        span,
                        depth + 1,
                        budget,
                    )?);
                }
                break;
            }
            Class::NodeSeq | Class::ArrayNodeSeq => {
                if data.len() != 5 {
                    return Err(error("Invalid hash node sequence field layout"));
                }
                if !first_segment {
                    metadata(store, &data[0], classes, span, depth, budget)?;
                }
                let nodes = source_elements(store, &data[1], classes, budget)?;
                let index = integer(store, &data[2])?;
                let is_array = matches!(class, Class::ArrayNodeSeq);
                if index > nodes.len()
                    || (is_array && nodes.len() != 32)
                    || (!is_array && (nodes.len() % 2 != 0 || index % 2 != 0))
                {
                    return Err(error("Invalid bounded hash node sequence cursor"));
                }
                if !absent(store, &data[3])? {
                    let current = sequence(store, &data[3], classes, span, depth + 1, budget)?;
                    if current.is_empty() {
                        return Err(error("Hash node sequence retains an empty child cursor"));
                    }
                    items.extend(current);
                } else if is_array || index == nodes.len() || absent(store, &nodes[index])? {
                    return Err(error("Hash node sequence has no current entry"));
                }
                let mut pairs = Vec::new();
                if is_array {
                    for node in &nodes[index..] {
                        if !absent(store, node)? {
                            hash_node(store, node, classes, 0, budget, &mut pairs)?;
                        }
                    }
                } else {
                    for pair in nodes[index..].chunks_exact(2) {
                        if absent(store, &pair[0])? {
                            if !absent(store, &pair[1])? {
                                hash_node(store, &pair[1], classes, 0, budget, &mut pairs)?;
                            }
                        } else {
                            pairs.extend_from_slice(pair);
                        }
                    }
                }
                for pair in pairs.chunks_exact(2) {
                    spend(store, budget)?;
                    let pair = pair
                        .iter()
                        .map(|entry| decode_datum(store, entry, classes, span, depth + 2, budget))
                        .collect::<wasmtime::Result<Vec<_>>>()?;
                    items.push(T::collection(
                        DisplayCollection::Vector,
                        pair,
                        span.clone(),
                        vec![],
                    ));
                }
                break;
            }
            Class::PersistentArrayMapSeq => {
                if data.len() != 3 {
                    return Err(error("Invalid array map sequence field layout"));
                }
                if !first_segment {
                    metadata(store, &data[2], classes, span, depth, budget)?;
                }
                let index = integer(store, &data[1])?;
                let entries = source_elements(store, &data[0], classes, budget)?;
                if entries.len() % 2 != 0 || index % 2 != 0 || index >= entries.len() {
                    return Err(error("Invalid array map sequence pair storage"));
                }
                for pair in entries[index..].chunks_exact(2) {
                    spend(store, budget)?;
                    let pair = pair
                        .iter()
                        // The generated entry vector is one syntax level below
                        // this sequence; its key/value children are another.
                        .map(|entry| decode_datum(store, entry, classes, span, depth + 2, budget))
                        .collect::<wasmtime::Result<Vec<_>>>()?;
                    items.push(T::collection(
                        DisplayCollection::Vector,
                        pair,
                        span.clone(),
                        vec![],
                    ));
                }
                break;
            }
            Class::ChunkedSeq => {
                if data.len() != 6 {
                    return Err(error("Invalid chunked vector sequence layout"));
                }
                if !first_segment {
                    metadata(store, &data[4], classes, span, depth, budget)?;
                }
                let (owner, vector_data) = object_with_budget(store, &data[0], classes, budget)?;
                if !matches!(owner, Class::PersistentVector) || vector_data.len() != 6 {
                    return Err(error(
                        "Chunked vector sequence needs canonical vector storage",
                    ));
                }
                let count = integer(store, &vector_data[1])?;
                let mut index = integer(store, &data[2])?;
                let mut offset = integer(store, &data[3])?;
                let mut node = source_elements(store, &data[1], classes, budget)?;
                if index >= count || offset >= node.len() {
                    return Err(error("Invalid chunked vector sequence index"));
                }
                // Validate the backing vector even when the first node exhausts
                // the sequence; use the supplied node for its actual contents.
                vector_leaf(store, &vector_data, index, classes, budget)?;
                loop {
                    if node.is_empty() || node.len() > 32 || index + node.len() > count {
                        return Err(error("Invalid bounded chunked vector sequence node"));
                    }
                    for entry in &node[offset..] {
                        items.push(decode_datum(
                            store,
                            entry,
                            classes,
                            span,
                            depth + 1,
                            budget,
                        )?);
                    }
                    index += node.len();
                    if index == count {
                        break;
                    }
                    node = vector_leaf(store, &vector_data, index, classes, budget)?;
                    offset = 0;
                }
                break;
            }
            Class::IndexedSeq => {
                // Chars and booleans are stored as numbers, so core reads them.
                if data.len() == 3 && packed_storage(store, &data[0])?.is_some()
                    && let Some(rest) = code_rest(store, &cursor, budget)?
                {
                    cursor = rest;
                    continue;
                }
                if !first_segment && data.len() == 3 {
                    metadata(store, &data[2], classes, span, depth, budget)?;
                }
                append_indexed(store, &data, classes, span, depth, budget, &mut items)?;
                break;
            }
            _ => return Err(error("Unsupported macro sequence tail")),
        }
        first_segment = false;
    }
    for (index, count) in counts {
        if count != (items.len() - index) as f64 {
            return Err(error("List count disagrees with sequence storage"));
        }
    }
    Ok(items)
}

/// The storage of a packed primitive array, which has an identity UID too (#336).
fn packed_storage(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<Option<wasmtime::Rooted<wasmtime::ArrayRef>>> {
    let fields = match reference(value)?.rooted_struct(&mut *store)? {
        Some(packed) => packed.rooted_fields(&mut *store)?,
        None => Vec::new(),
    };
    let [Val::AnyRef(Some(storage)), _] = fields.as_slice() else { return Ok(None) };
    Ok(storage
        .rooted_array(&mut *store)?
        .filter(|storage| !matches!(storage.ty(&*store).map(|ty| ty.element_type()), Ok(wasmtime::StorageType::ValType(wasmtime::ValType::Ref(_))))))
}

pub(super) fn append_indexed<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    data: &[Val],
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
    items: &mut Vec<T>,
) -> wasmtime::Result<()> {
    if data.len() != 3 {
        return Err(error("Invalid IndexedSeq field layout"));
    }
    let Some(index) = number(store, &data[1])? else {
        return Err(error("Invalid IndexedSeq index"));
    };
    if !index.is_finite() || index < 0.0 || index.fract() != 0.0 {
        return Err(error("Invalid IndexedSeq index"));
    }
    if let Some(storage) = packed_storage(store, &data[0])? {
        let element = storage.ty(&*store)?.element_type();
        let length = storage.len(&*store)?;
        if index > f64::from(length) {
            return Err(error("IndexedSeq index exceeds backing storage"));
        }
        let index = index as u32;
        charge_read_work(store, u64::from(length - index), budget)?;
        for offset in index..length {
            let value = storage.rooted_get(&mut *store, offset)?;
            spend(store, budget)?;
            let kind = match (&element, value) {
                (wasmtime::StorageType::I8, Val::I32(n)) => Kind::Long(i64::from(n as i8)),
                (wasmtime::StorageType::I16, Val::I32(n)) => Kind::Long(i64::from(n as i16)),
                (_, Val::I32(n)) => Kind::Long(i64::from(n)),
                (_, Val::I64(n)) => Kind::Long(n),
                (_, Val::F32(bits)) => Kind::Number(f64::from(f32::from_bits(bits))),
                (_, Val::F64(bits)) => Kind::Number(f64::from_bits(bits)),
                _ => return Err(error("Invalid packed array element")),
            };
            items.push(T::plain(Form {
                span: span.clone(),
                metadata: vec![],
                kind,
            }));
        }
        return Ok(());
    }
    if reference(&data[0])?.rooted_array(&mut *store)?.is_none() {
        if index > f64::from(u32::MAX) {
            return Err(error("IndexedSeq index exceeds source array storage"));
        }
        let values = match object_array_elements(store, &data[0], budget)? {
            Some(elements) if index <= elements.len() as f64 => elements[index as usize..].to_vec(),
            Some(_) => return Err(error("IndexedSeq index exceeds backing storage")),
            None => return Err(error("IndexedSeq needs an object array")),
        };
        for value in values {
            items.push(decode_datum(
                store,
                &value,
                classes,
                span,
                depth + 1,
                budget,
            )?);
        }
        return Ok(());
    }
    let backing = reference(&data[0])?.rooted_array(&mut *store)?.unwrap();
    if !matches!(
        backing.ty(&*store)?.element_type(),
        wasmtime::StorageType::I16
    ) {
        return Err(error("IndexedSeq string needs UTF16 storage"));
    }
    let length = backing.len(&*store)?;
    if index > f64::from(length) {
        return Err(error("IndexedSeq index exceeds backing storage"));
    }
    let index = index as u32;
    charge_read_work(store, u64::from(length - index), budget)?;
    for offset in index..length {
        let value = backing.rooted_get(&mut *store, offset)?;
        spend(store, budget)?;
        let Val::I32(unit) = value else {
            return Err(error("Invalid UTF16 indexed unit"));
        };
        items.push(T::plain(Form {
            span: span.clone(),
            metadata: vec![],
            kind: Kind::String(vec![unit as u16]),
        }));
    }
    Ok(())
}

pub(super) fn integer(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<usize> {
    let Some(n) = number(store, value)? else {
        return Err(error("Invalid vector integer field"));
    };
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > f64::from(u32::MAX) {
        return Err(error("Vector integer field exceeds ABI range"));
    }
    Ok(n as usize)
}
pub(super) fn source_elements(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    if let Some(elements) = object_array_elements(store, value, budget)? {
        return Ok(elements);
    }
    let _ = classes;
    Err(error("Expected an object array"))
}

/// The elements of an object array (#378): a packed array, `{storage, uid}`,
/// whose storage is an array of references. None for any other value.
pub(super) fn object_array_elements(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    budget: &mut Budget,
) -> wasmtime::Result<Option<Vec<Val>>> {
    let Some(object) = value.anyref().flatten().map(|value| value.rooted_struct(&mut *store)).transpose()?.flatten() else {
        return Ok(None);
    };
    if object.ty(&*store)?.fields().len() != 2 {
        return Ok(None);
    }
    let storage = object.rooted_field(&mut *store, 0)?;
    let Some(storage) = storage.anyref().flatten().map(|value| value.rooted_array(&mut *store)).transpose()?.flatten() else {
        return Ok(None);
    };
    if !matches!(
        storage.ty(&*store)?.element_type(),
        wasmtime::StorageType::ValType(wasmtime::ValType::Ref(_))
    ) {
        return Ok(None);
    }
    let length = storage.len(&*store)?;
    charge_read_work(store, u64::from(length), budget)?;
    Ok(Some(storage.rooted_elements(&mut *store)?))
}

// Read the current sparse source-array ABI directly. Never execute guest code or
// invent nil for an absent index; undefined remains invalid macro syntax.

pub(super) fn node_elements(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    spend(store, budget)?;
    let (class, data) = object_with_budget(store, value, classes, budget)?;
    if !matches!(class, Class::VectorNode) || data.len() != 2 {
        return Err(error("Invalid persistent vector trie node"));
    }
    let items = source_elements(store, &data[1], classes, budget)?;
    if items.len() != 32 {
        return Err(error("Invalid vector trie array width"));
    }
    Ok(items)
}
pub(super) fn vector<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    data: &[Val],
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<T>> {
    if data.len() != 6 {
        return Err(error("Invalid persistent vector layout"));
    }
    let count = integer(store, &data[1])?;
    let shift = integer(store, &data[2])?;
    if shift < 5 || shift > 30 || shift % 5 != 0 {
        return Err(error("Invalid vector trie shift"));
    }
    let tail = source_elements(store, &data[4], classes, budget)?;
    let offset = if count < 32 {
        0
    } else {
        ((count - 1) >> 5) << 5
    };
    if tail.len() != count - offset {
        return Err(error("Vector count disagrees with tail storage"));
    }
    // persistent! clears only the root edit token. Descendant nodes may retain
    // their former token; the pinned persistent trie legitimately shares them.
    let (_, root_data) = object_with_budget(store, &data[3], classes, budget)?;
    if root_data.len() != 2 || !nil(store, &root_data[0])? {
        return Err(error("Persistent vector root retains an active edit token"));
    }
    let root = node_elements(store, &data[3], classes, budget)?;
    let mut items = Vec::new();
    for base in (0..offset).step_by(32) {
        let mut node = root.clone();
        let mut level = shift;
        while level > 0 {
            node = node_elements(store, &node[(base >> level) & 31], classes, budget)?;
            level -= 5;
        }
        for value in node {
            items.push(decode_datum(
                store,
                &value,
                classes,
                span,
                depth + 1,
                budget,
            )?);
        }
    }
    for value in tail {
        items.push(decode_datum(
            store,
            &value,
            classes,
            span,
            depth + 1,
            budget,
        )?);
    }
    Ok(items)
}

// Read the same canonical trie/tail storage used by unchecked-array-for. This
// adapter decodes syntax; it never invokes arbitrary user collection protocols.
pub(super) fn vector_leaf(
    store: &mut StoreContextMut<'_, ()>,
    data: &[Val],
    index: usize,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    let count = integer(store, &data[1])?;
    let shift = integer(store, &data[2])?;
    if shift < 5 || shift > 30 || shift % 5 != 0 || index >= count {
        return Err(error("Invalid chunked vector trie range"));
    }
    let tail_offset = if count < 32 {
        0
    } else {
        ((count - 1) >> 5) << 5
    };
    let (_, root_data) = object_with_budget(store, &data[3], classes, budget)?;
    if root_data.len() != 2 || !nil(store, &root_data[0])? {
        return Err(error("Persistent vector root retains an active edit token"));
    }
    let mut node = node_elements(store, &data[3], classes, budget)?;
    if index >= tail_offset {
        let tail = source_elements(store, &data[4], classes, budget)?;
        if tail.len() != count - tail_offset {
            return Err(error("Vector count disagrees with tail storage"));
        }
        return Ok(tail);
    }
    let mut level = shift;
    while level > 0 {
        node = node_elements(store, &node[(index >> level) & 31], classes, budget)?;
        level -= 5;
    }
    Ok(node)
}

// Traverse the pinned inode ordering directly, without invoking user protocols.
// Canonical descriptors, logical counts, bounded depth and the shared budget
// guard this transport even when source code mutates a node's physical fields.
pub(super) fn hash_map<T: DatumTarget>(
    store: &mut StoreContextMut<'_, ()>,
    data: &[Val],
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    span: &Range<usize>,
    depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<T>> {
    if data.len() != 6 {
        return Err(error("Invalid persistent hash map field layout"));
    }
    hash_map_pairs(store, data, classes, budget)?
        .iter()
        .map(|entry| decode_datum(store, entry, classes, span, depth + 1, budget))
        .collect()
}
pub(super) fn hash_map_pairs(
    store: &mut StoreContextMut<'_, ()>,
    data: &[Val],
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    if data.len() != 6 {
        return Err(error("Invalid persistent hash map field layout"));
    }
    let count = integer(store, &data[1])?;
    let has_nil = match sentinel(store, &data[3])? {
        Some(2) => false,
        Some(4) => true,
        _ => return Err(error("Invalid hash map nil-key flag")),
    };
    let mut pairs = Vec::new();
    if has_nil {
        pairs.push(Val::AnyRef(None));
        pairs.push(data[4].clone());
    }
    if !nil(store, &data[2])? {
        hash_node(store, &data[2], classes, 0, budget, &mut pairs)?;
    }
    if count.checked_mul(2) != Some(pairs.len()) {
        return Err(error("Hash map count disagrees with trie storage"));
    }
    Ok(pairs)
}
// Canonical map cursors expose keys without interpreting discarded values or
// counting their private entry vectors as source nesting. Cursor traversal uses
// the shared operation budget, growable stacks and cycle/layout checks.
pub(super) fn map_sequence_pairs(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    cursor_depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    let pushed = enter_active(
        store,
        value,
        budget,
        "Cyclic map key cursor cannot be transported as macro data",
        false,
    )?;
    let result = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
        map_sequence_pairs_inner(store, value, classes, cursor_depth, budget)
    });
    leave_active(budget, pushed);
    result
}
pub(super) fn map_sequence_pairs_inner(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    cursor_depth: usize,
    budget: &mut Budget,
) -> wasmtime::Result<Vec<Val>> {
    if nil(store, value)? {
        return Ok(Vec::new());
    }
    spend(store, budget)?;
    let (class, data) = object_with_budget(store, value, classes, budget)?;
    let mut pairs = Vec::new();
    match class {
        Class::PersistentArrayMapSeq => {
            if data.len() != 3 {
                return Err(error("Invalid array map key cursor layout"));
            }
            let index = integer(store, &data[1])?;
            let entries = source_elements(store, &data[0], classes, budget)?;
            if entries.len() % 2 != 0 || index % 2 != 0 || index >= entries.len() {
                return Err(error("Invalid array map key cursor range"));
            }
            pairs.extend_from_slice(&entries[index..]);
        }
        Class::NodeSeq | Class::ArrayNodeSeq => {
            if data.len() != 5 {
                return Err(error("Invalid hash key cursor layout"));
            }
            let nodes = source_elements(store, &data[1], classes, budget)?;
            let index = integer(store, &data[2])?;
            let is_array = matches!(class, Class::ArrayNodeSeq);
            if index > nodes.len()
                || (is_array && nodes.len() != 32)
                || (!is_array && (nodes.len() % 2 != 0 || index % 2 != 0))
            {
                return Err(error("Invalid hash key cursor range"));
            }
            if !absent(store, &data[3])? {
                let current =
                    map_sequence_pairs(store, &data[3], classes, cursor_depth + 1, budget)?;
                if current.is_empty() {
                    return Err(error("Hash key cursor retains an empty child"));
                }
                pairs.extend(current);
            } else if is_array || index == nodes.len() || absent(store, &nodes[index])? {
                return Err(error("Hash key cursor has no current entry"));
            }
            if is_array {
                for node in &nodes[index..] {
                    if !absent(store, node)? {
                        hash_node(store, node, classes, 0, budget, &mut pairs)?;
                    }
                }
            } else {
                for pair in nodes[index..].chunks_exact(2) {
                    if absent(store, &pair[0])? {
                        if !absent(store, &pair[1])? {
                            hash_node(store, &pair[1], classes, 0, budget, &mut pairs)?;
                        }
                    } else {
                        pairs.extend_from_slice(pair);
                    }
                }
            }
        }
        Class::List | Class::Cons => {
            let expected = if matches!(class, Class::List) { 5 } else { 4 };
            if data.len() != expected {
                return Err(error("Invalid key cursor list layout"));
            }
            let (entry_class, entry) = object_with_budget(store, &data[1], classes, budget)?;
            if !matches!(entry_class, Class::MapEntry) || entry.len() != 3 {
                return Err(error("Key cursor list needs canonical map entries"));
            }
            pairs.extend_from_slice(&entry[..2]);
            pairs.extend(map_sequence_pairs(
                store,
                &data[2],
                classes,
                cursor_depth + 1,
                budget,
            )?);
        }
        Class::EmptyList => {
            if data.len() != 1 {
                return Err(error("Invalid empty key cursor layout"));
            }
        }
        _ => return Err(error("Key sequence needs a canonical map cursor")),
    }
    Ok(pairs)
}
pub(super) fn bitmap(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<u32> {
    let Some(n) = number(store, value)? else {
        return Err(error("Invalid hash trie bitmap"));
    };
    if !n.is_finite() || n.fract() != 0.0 || n < i32::MIN as f64 || n > i32::MAX as f64 {
        return Err(error("Invalid signed hash trie bitmap"));
    }
    Ok(n as i32 as u32)
}
pub(super) fn hash_node(
    store: &mut StoreContextMut<'_, ()>,
    value: &Val,
    classes: &BTreeMap<i64, (Class, CompilerRoot)>,
    level: usize,
    budget: &mut Budget,
    pairs: &mut Vec<Val>,
) -> wasmtime::Result<()> {
    if level > 7 {
        return Err(error("Hash trie depth exceeds 32-bit hash path"));
    }
    spend(store, budget)?;
    let (class, data) = object_with_budget(store, value, classes, budget)?;
    match class {
        Class::BitmapIndexedNode => {
            if data.len() != 3 {
                return Err(error("Invalid bitmap node field layout"));
            }
            let count = bitmap(store, &data[1])?.count_ones() as usize;
            let entries = source_elements(store, &data[2], classes, budget)?;
            let Some(occupied_len) = count.checked_mul(2) else {
                return Err(error("Bitmap population overflows pair storage"));
            };
            if entries.len() < occupied_len || entries.len() % 2 != 0 {
                return Err(error("Bitmap population exceeds pair storage"));
            }
            for pair in entries[..occupied_len].chunks_exact(2) {
                if absent(store, &pair[0])? {
                    hash_node(store, &pair[1], classes, level + 1, budget, pairs)?;
                } else {
                    pairs.extend_from_slice(pair);
                }
            }
        }
        Class::ArrayNode => {
            if data.len() != 3 {
                return Err(error("Invalid array node field layout"));
            }
            let count = integer(store, &data[1])?;
            let entries = source_elements(store, &data[2], classes, budget)?;
            if entries.len() != 32 {
                return Err(error("Invalid hash array node width"));
            }
            let mut occupied = 0;
            for entry in entries {
                if !absent(store, &entry)? {
                    occupied += 1;
                    hash_node(store, &entry, classes, level + 1, budget, pairs)?;
                }
            }
            if occupied != count {
                return Err(error("Array node count disagrees with storage"));
            }
        }
        Class::HashCollisionNode => {
            if data.len() != 4 {
                return Err(error("Invalid collision node field layout"));
            }
            bitmap(store, &data[1])?;
            let count = integer(store, &data[2])?;
            let entries = source_elements(store, &data[3], classes, budget)?;
            let Some(occupied_len) = count.checked_mul(2) else {
                return Err(error("Collision count overflows pair storage"));
            };
            if count == 0 || entries.len() < occupied_len || entries.len() % 2 != 0 {
                return Err(error("Collision count exceeds pair storage"));
            }
            for pair in entries[..occupied_len].chunks_exact(2) {
                if absent(store, &pair[0])? {
                    return Err(error("Nil key in hash collision node"));
                }
                pairs.extend_from_slice(pair);
            }
        }
        _ => return Err(error("Hash map needs canonical trie nodes")),
    }
    Ok(())
}
