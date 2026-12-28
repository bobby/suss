use suss_compile::portable_session::gc::*;
use super::*;

impl Decoder {
    pub(super) fn indexed(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        let index = count_field(store, &data[1])?;
        let backing = non_null_ref(&data[0])?;
        // A packed primitive array: storage and identity UID (#336).
        let fields = match backing.rooted_struct(&mut *store)? {
            Some(packed) => packed.rooted_fields(&mut *store)?,
            None => Vec::new(),
        };
        let packed = match fields.as_slice() {
            [Val::AnyRef(Some(storage)), _] => storage.rooted_array(&mut *store)?,
            _ => None,
        };
        // An object array's elements are values (#378).
        if let Some(storage) = packed.as_ref().filter(|storage| {
            matches!(
                storage.ty(&*store).map(|ty| ty.element_type()),
                Ok(StorageType::ValType(wasmtime::ValType::Ref(_)))
            )
        }) {
            let length = storage.len(&*store)? as usize;
            if index > length || length - index > self.remaining {
                return Err(wasmtime::Error::msg(
                    "ABI2 decoder indexed bounds/traversal limit",
                ));
            }
            self.spend(length - index)?;
            let elements = storage.rooted_elements(&mut *store)?;
            return elements[index..]
                .iter()
                .map(|item| self.value(store, item, depth + 1))
                .collect::<wasmtime::Result<Vec<_>>>()
                .map(Observation::List);
        }
        if let Some(storage) = packed {
            let element = storage.ty(&*store)?.element_type();
            let length = storage.len(&*store)? as usize;
            if index > length || length - index > self.remaining {
                return Err(wasmtime::Error::msg(
                    "ABI2 decoder indexed bounds/traversal limit",
                ));
            }
            self.spend(length - index)?;
            let elements = storage.rooted_elements(&mut *store)?;
            return elements[index..]
                .iter()
                .map(|item| {
                    Ok(match (&element, item) {
                        (StorageType::I8, Val::I32(n)) => Observation::Long(i64::from(*n as i8)),
                        (StorageType::I16, Val::I32(n)) => Observation::Long(i64::from(*n as i16)),
                        (_, Val::I32(n)) => Observation::Long(i64::from(*n)),
                        (_, Val::I64(n)) => Observation::Long(*n),
                        (_, Val::F32(bits)) => {
                            Observation::Number(f64::from(f32::from_bits(*bits)).to_bits())
                        }
                        (_, Val::F64(bits)) => Observation::Number(*bits),
                        _ => return Err(wasmtime::Error::msg("Malformed packed array element")),
                    })
                })
                .collect::<wasmtime::Result<Vec<_>>>()
                .map(Observation::List);
        }
        let (array, string) = if let Some(array) = backing.rooted_array(&mut *store)? {
            let ty = array.ty(&*store)?;
            if !matches!(ty.element_type(), StorageType::I16)
                || ty.mutability() != wasmtime::Mutability::Var
                || ty.finality() != wasmtime::Finality::Final
            {
                return Err(wasmtime::Error::msg(
                    "Indexed string requires ABI2 UTF16 storage",
                ));
            }
            let length = array.len(&*store)? as usize;
            if index > length || length - index > self.remaining {
                return Err(wasmtime::Error::msg(
                    "ABI2 decoder indexed bounds/traversal limit",
                ));
            }
            (array.rooted_elements(&mut *store)?, true)
        } else {
            (self.raw_array(store, &data[0])?, false)
        };
        let length = array.len();
        if index > length {
            return Err(wasmtime::Error::msg(
                "Indexed offset exceeds backing storage",
            ));
        }
        if length - index > self.remaining {
            return Err(wasmtime::Error::msg("ABI2 decoder traversal limit"));
        }
        let mut result = Vec::with_capacity(length - index);
        for offset in index..length {
            let item = array[offset].clone();
            result.push(if string {
                self.spend(1)?;
                let Val::I32(unit) = item else {
                    return Err(wasmtime::Error::msg("Malformed UTF16 indexed unit"));
                };
                Observation::String(vec![unit as u16])
            } else {
                self.value(store, &item, depth + 1)?
            });
        }
        Ok(Observation::List(result))
    }

    pub(super) fn range(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        class: Class,
        data: &[Val],
    ) -> wasmtime::Result<Observation> {
        // A range of longs yields longs.
        let longs = [&data[1], &data[2], &data[3]]
            .into_iter()
            .map(|value| {
                runtime_number(&mut *store, value)
                    .map(|n| matches!(n, Some(RuntimeNumber::Long(_))))
            })
            .collect::<wasmtime::Result<Vec<_>>>()?
            .into_iter()
            .all(|long| long);
        let mut current = f64::from_bits(number_bits(store, &data[1])?);
        let end = f64::from_bits(number_bits(store, &data[2])?);
        let step = f64::from_bits(number_bits(store, &data[3])?);
        let estimated = ((end - current) / step).ceil();
        if !current.is_finite()
            || !end.is_finite()
            || !step.is_finite()
            || step == 0.0
            || !estimated.is_finite()
            || estimated <= 0.0
            || estimated > 100_000.0
            || estimated > self.remaining as f64
        {
            return Err(wasmtime::Error::msg(
                "ABI2 decoder range bounds/traversal limit",
            ));
        }
        let declared = if class == Class::IntegerRange {
            Some(count_field(store, &data[4])?)
        } else {
            None
        };
        let mut result = Vec::new();
        while if step > 0.0 {
            current < end
        } else {
            current > end
        } {
            if result.len() >= 100_000 {
                return Err(wasmtime::Error::msg("ABI2 decoder range traversal limit"));
            }
            self.spend(1)?;
            result.push(if longs {
                Observation::Long(current as i64)
            } else {
                Observation::Number(current.to_bits())
            });
            let next = current + step;
            if next == current {
                return Err(wasmtime::Error::msg("ABI2 decoder range does not advance"));
            }
            current = next;
        }
        if declared.is_some_and(|count| count != result.len()) {
            return Err(wasmtime::Error::msg(
                "Integer range count disagrees with storage",
            ));
        }
        Ok(Observation::List(result))
    }

    fn entry_fields(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        key: &Val,
        value: &Val,
        depth: usize,
        projection: Option<usize>,
    ) -> wasmtime::Result<Observation> {
        match projection {
            Some(0) => self.value(store, key, depth + 1),
            Some(1) => self.value(store, value, depth + 1),
            None => Ok(Observation::Vector(vec![
                self.value(store, key, depth + 1)?,
                self.value(store, value, depth + 1)?,
            ])),
            _ => Err(wasmtime::Error::msg("Invalid entry projection")),
        }
    }

    pub(super) fn entry_sequence(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        projection: usize,
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        if depth >= 128 || projection > 1 {
            return Err(wasmtime::Error::msg("Entry projection depth/index"));
        }
        let mut current = value.clone();
        let mut result = Vec::new();
        let mut counts = Vec::new();
        while sentinel(store, &current)? != Some(0) {
            self.spend(1)?;
            let (class, fields) = self.object(store, &current)?;
            let tail = match class {
                Class::Cons | Class::List => {
                    if class == Class::List {
                        counts.push((result.len(), count_field(store, &fields[3])?));
                    }
                    let (entry_class, entry) = self.object(store, &fields[1])?;
                    let head = match entry_class {
                        Class::MapEntry | Class::BlackNode | Class::RedNode => {
                            self.value(store, &entry[projection], depth + 1)?
                        }
                        Class::Vector => {
                            if count(store, &entry[1])? != 2 {
                                return Err(wasmtime::Error::msg("Projected vector entry width"));
                            }
                            self.vector_slice(store, &entry, projection, projection + 1, depth + 1)?
                                .remove(0)
                        }
                        _ => {
                            return Err(wasmtime::Error::msg(
                                "Projection needs canonical stored entry",
                            ));
                        }
                    };
                    result.push(head);
                    current = fields[2].clone();
                    continue;
                }
                Class::EmptyList => break,
                Class::ArrayMapSeq => {
                    self.array_map_seq(store, &fields, depth + 1, Some(projection))?
                }
                Class::NodeSeq | Class::ArrayNodeSeq => {
                    self.hash_seq(store, class, &fields, depth + 1, Some(projection))?
                }
                Class::TreeSeq => self.tree_seq(store, &fields, depth + 1, Some(projection))?,
                _ => return Err(wasmtime::Error::msg("Unsupported stored entry sequence")),
            };
            let Observation::List(tail) = tail else {
                unreachable!()
            };
            result.extend(tail);
            break;
        }
        for (start, declared) in counts {
            if result.len() - start != declared {
                return Err(wasmtime::Error::msg(
                    "Projected list count disagrees with storage",
                ));
            }
        }
        Ok(Observation::List(result))
    }

    pub(super) fn array_map_seq(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
        projection: Option<usize>,
    ) -> wasmtime::Result<Observation> {
        let array = self.raw_array(store, &data[0])?;
        let index = count_field(store, &data[1])?;
        if index >= array.len() || index % 2 != 0 || array.len() % 2 != 0 {
            return Err(wasmtime::Error::msg("Malformed array-map sequence bounds"));
        }
        let mut result = Vec::new();
        for pair in array[index..].chunks_exact(2) {
            result.push(self.entry_fields(store, &pair[0], &pair[1], depth, projection)?);
        }
        Ok(Observation::List(result))
    }

    pub(super) fn hash_seq(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        class: Class,
        data: &[Val],
        depth: usize,
        projection: Option<usize>,
    ) -> wasmtime::Result<Observation> {
        let nodes = self.raw_array(store, &data[1])?;
        let index = count_field(store, &data[2])?;
        let array_node = class == Class::ArrayNodeSeq;
        if index > nodes.len() || (!array_node && (index % 2 != 0 || nodes.len() % 2 != 0)) {
            return Err(wasmtime::Error::msg("Malformed hash sequence bounds"));
        }
        let has_tail = sentinel(store, &data[3])? != Some(0);
        if array_node {
            if nodes.len() != 32 || index == 0 || !has_tail {
                return Err(wasmtime::Error::msg("Malformed array-node sequence cursor"));
            }
        } else if !has_tail && (index == nodes.len() || internal_absent(store, &nodes[index])?) {
            return Err(wasmtime::Error::msg(
                "Malformed node sequence current entry",
            ));
        }
        let mut result = Vec::new();
        if has_tail {
            let Observation::List(tail) = (match projection {
                Some(index) => self.entry_sequence(store, &data[3], index, depth + 1)?,
                None => self.value(store, &data[3], depth + 1)?,
            }) else {
                return Err(wasmtime::Error::msg("Malformed hash sequence current tail"));
            };
            result.extend(tail);
        }
        let mut pairs = Vec::new();
        let bound = self.remaining / 2;
        if array_node {
            for child in &nodes[index..] {
                if !internal_absent(store, child)? {
                    self.hash_node_values(store, child, 0, depth, bound, &mut pairs)?;
                }
            }
        } else {
            for pair in nodes[index..].chunks_exact(2) {
                if internal_absent(store, &pair[0])? {
                    if !internal_absent(store, &pair[1])? {
                        self.hash_node_values(store, &pair[1], 0, depth, bound, &mut pairs)?;
                    }
                } else {
                    pairs.push((pair[0].clone(), pair[1].clone()));
                }
            }
        }
        for (key, value) in pairs {
            result.push(self.entry_fields(store, &key, &value, depth, projection)?);
        }
        Ok(Observation::List(result))
    }

    pub(super) fn tree_seq(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
        projection: Option<usize>,
    ) -> wasmtime::Result<Observation> {
        let ascending = match sentinel(store, &data[2])? {
            Some(4) => true,
            Some(2) => false,
            _ => return Err(wasmtime::Error::msg("Malformed tree sequence direction")),
        };
        let count = f64::from_bits(number_bits(store, &data[3])?);
        // sorted-seq-from starts at -1; rest/next decrement even an unknown
        // count. Every negative integer is therefore a valid unknown count.
        if !count.is_finite() || count.fract() != 0.0 || count > self.remaining as f64 {
            return Err(wasmtime::Error::msg("Malformed tree sequence count"));
        }
        let mut stack = Vec::new();
        let mut current = data[1].clone();
        let mut counts = Vec::new();
        while sentinel(store, &current)? != Some(0) {
            self.spend(1)?;
            let (class, fields) = self.object(store, &current)?;
            match class {
                Class::EmptyList => break,
                Class::List | Class::Cons => {
                    if class == Class::List {
                        counts.push((stack.len(), count_field(store, &fields[3])?));
                    }
                    stack.push(fields[1].clone());
                    current = fields[2].clone();
                }
                _ => return Err(wasmtime::Error::msg("Malformed tree sequence stack")),
            }
        }
        for (start, declared) in counts {
            if stack.len() - start != declared {
                return Err(wasmtime::Error::msg(
                    "Tree stack count disagrees with storage",
                ));
            }
        }
        if stack.is_empty() {
            return Err(wasmtime::Error::msg(
                "Tree sequence needs nonempty node stack",
            ));
        }
        stack.reverse();
        let mut result = Vec::new();
        while let Some(node) = stack.pop() {
            self.spend(1)?;
            let (class, fields) = self.object(store, &node)?;
            if !matches!(class, Class::BlackNode | Class::RedNode) {
                return Err(wasmtime::Error::msg("Tree stack needs canonical tree node"));
            }
            result.push(self.entry_fields(store, &fields[0], &fields[1], depth, projection)?);
            let mut child = fields[if ascending { 3 } else { 2 }].clone();
            let mut path = 0;
            while sentinel(store, &child)? != Some(0) {
                self.spend(1)?;
                path += 1;
                if path >= 128 {
                    return Err(wasmtime::Error::msg("ABI2 decoder tree path limit"));
                }
                let (class, fields) = self.object(store, &child)?;
                if !matches!(class, Class::BlackNode | Class::RedNode) {
                    return Err(wasmtime::Error::msg("Malformed tree sequence child"));
                }
                stack.push(child);
                child = fields[if ascending { 2 } else { 3 }].clone();
            }
        }
        if count >= 0.0 && count as usize != result.len() {
            return Err(wasmtime::Error::msg(
                "Tree sequence count disagrees with storage",
            ));
        }
        Ok(Observation::List(result))
    }

    pub(super) fn list(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        let mut result = Vec::new();
        let mut counts = Vec::new();
        let mut current = value.clone();
        loop {
            self.spend(1)?;
            if let Some(sentinel) = sentinel(store, &current)? {
                if sentinel == 0 {
                    break;
                }
                return Err(wasmtime::Error::msg("Invalid list tail"));
            }
            let (class, data) = self.object(store, &current)?;
            match class {
                Class::EmptyList => break,
                Class::LazySeq => {
                    if sentinel(store, &data[1])? != Some(0) {
                        return Err(wasmtime::Error::msg(
                            "ABI2 decoder cannot force unrealized lazy sequence",
                        ));
                    }
                    current = data[2].clone();
                    // A realized LazySeq may cache a seqable string itself.
                    // Decode UTF-16 once, without invoking seq or a guest thunk.
                    if let Val::AnyRef(Some(reference)) = &current
                        && reference.rooted_array(&mut *store)?.is_some()
                    {
                        let Observation::String(units) = self.value(store, &current, depth + 1)?
                        else {
                            return Err(wasmtime::Error::msg("Invalid string sequence"));
                        };
                        result.extend(
                            units
                                .into_iter()
                                .map(|unit| Observation::String(vec![unit])),
                        );
                        break;
                    }
                }
                Class::Repeat => {
                    // The count and value describe the finite suffix even
                    // before next is cached. Reject -1 (infinite) up front.
                    let length = count_field(store, &data[1])?;
                    if length == 0 || length > self.remaining || length > 100_000 {
                        return Err(wasmtime::Error::msg("Invalid or oversized repeat"));
                    }
                    if sentinel(store, &data[3])? == Some(0) {
                        for _ in 0..length {
                            result.push(self.value(store, &data[2], depth + 1)?);
                        }
                        break;
                    }
                    counts.push((result.len(), length));
                    result.push(self.value(store, &data[2], depth + 1)?);
                    current = data[3].clone();
                }
                Class::ChunkedCons => {
                    let (class, chunk) = self.object(store, &data[0])?;
                    if class == Class::IntegerRangeChunk {
                        let Some(RuntimeNumber::Long(start)) =
                            runtime_number(&mut *store, &chunk[0])?
                        else {
                            return Err(wasmtime::Error::msg("Non-integer chunk start"));
                        };
                        let Some(RuntimeNumber::Long(step)) =
                            runtime_number(&mut *store, &chunk[1])?
                        else {
                            return Err(wasmtime::Error::msg("Non-integer chunk step"));
                        };
                        let length = count_field(store, &chunk[2])?;
                        if !(1..=32).contains(&length) || step == 0 {
                            return Err(wasmtime::Error::msg("Invalid integer chunk bounds"));
                        }
                        self.spend(length)?;
                        for i in 0..length {
                            let n = start.wrapping_add(step.wrapping_mul(i as i64));
                            result.push(Observation::Long(n));
                        }
                        current = data[1].clone();
                        continue;
                    }
                    if class != Class::ArrayChunk {
                        return Err(wasmtime::Error::msg(
                            "Chunked cons needs canonical array chunk",
                        ));
                    }
                    let array = self.raw_array(store, &chunk[0])?;
                    let start = count_field(store, &chunk[1])?;
                    let end = count_field(store, &chunk[2])?;
                    if start >= end || end > array.len() {
                        return Err(wasmtime::Error::msg("Malformed chunked cons bounds"));
                    }
                    for item in &array[start..end] {
                        result.push(self.value(store, item, depth + 1)?);
                    }
                    current = data[1].clone();
                }
                Class::Vector => {
                    let Observation::Vector(tail) = self.vector(store, &data, depth)? else {
                        unreachable!()
                    };
                    result.extend(tail);
                    break;
                }
                Class::IndexedSeq => {
                    let Observation::List(tail) = self.indexed(store, &data, depth)? else {
                        unreachable!()
                    };
                    result.extend(tail);
                    break;
                }
                Class::ChunkedSeq => {
                    let Observation::List(tail) = self.chunked(store, &data, depth)? else {
                        unreachable!()
                    };
                    result.extend(tail);
                    break;
                }
                Class::List | Class::Cons => {
                    if class == Class::List {
                        let count = count(store, &data[3])?;
                        if count == 0 || count > self.remaining {
                            return Err(wasmtime::Error::msg(
                                "Invalid list count or traversal limit",
                            ));
                        }
                        counts.push((result.len(), count));
                    }
                    result.push(self.value(store, &data[1], depth + 1)?);
                    current = data[2].clone();
                }
                Class::IntegerRange
                | Class::Range
                | Class::ArrayMapSeq
                | Class::KeySeq
                | Class::RSeq
                | Class::ValSeq
                | Class::NodeSeq
                | Class::ArrayNodeSeq
                | Class::TreeSeq => {
                    let Observation::List(tail) = self.value(store, &current, depth + 1)? else {
                        return Err(wasmtime::Error::msg("Invalid list sequence tail"));
                    };
                    result.extend(tail);
                    break;
                }
                _ => return Err(wasmtime::Error::msg("Invalid list tail")),
            }
        }
        for (start, count) in counts {
            if result.len() - start != count {
                return Err(wasmtime::Error::msg("List count disagrees with storage"));
            }
        }
        Ok(Observation::List(result))
    }
}
