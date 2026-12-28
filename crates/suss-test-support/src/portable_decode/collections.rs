use suss_compile::portable_session::gc::*;
use super::*;

impl Decoder {
    fn source_array(
        &self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        expected: usize,
    ) -> wasmtime::Result<Vec<Val>> {
        let array = self.raw_array(store, value)?;
        if array.len() != expected {
            return Err(wasmtime::Error::msg("Malformed source array length"));
        }
        Ok(array)
    }

    fn node(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
    ) -> wasmtime::Result<Vec<Val>> {
        self.spend(1)?;
        let (class, data) = self.object(store, value)?;
        if class != Class::Node {
            return Err(wasmtime::Error::msg("Expected canonical vector node"));
        }
        self.source_array(store, &data[1], 32)
    }

    pub(super) fn vector(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        Ok(Observation::Vector(
            self.vector_range(store, data, 0, depth)?,
        ))
    }

    fn vector_range(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        start: usize,
        depth: usize,
    ) -> wasmtime::Result<Vec<Observation>> {
        let end = count(store, &data[1])?;
        self.vector_slice(store, data, start, end, depth)
    }

    fn indexed_count(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        depth: usize,
    ) -> wasmtime::Result<usize> {
        if depth >= 128 {
            return Err(wasmtime::Error::msg("Indexed backing depth limit"));
        }
        self.spend(1)?;
        let (class, data) = self.object(store, value)?;
        match class {
            Class::Vector => Ok(count(store, &data[1])?),
            Class::Subvec => {
                let start = count_field(store, &data[2])?;
                let end = count_field(store, &data[3])?;
                let backing = self.indexed_count(store, &data[1], depth + 1)?;
                if start > end || end > backing {
                    return Err(wasmtime::Error::msg(
                        "Subvector declared bounds exceed backing",
                    ));
                }
                Ok(end - start)
            }
            _ => Err(wasmtime::Error::msg(
                "Indexed backing needs canonical vector/subvector",
            )),
        }
    }

    pub(super) fn indexed_slice(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        start: usize,
        end: usize,
        depth: usize,
    ) -> wasmtime::Result<Vec<Observation>> {
        if depth >= 128 || start > end {
            return Err(wasmtime::Error::msg("Indexed slice depth/bounds"));
        }
        self.spend(1)?;
        let (class, data) = self.object(store, value)?;
        match class {
            Class::Vector => self.vector_slice(store, &data, start, end, depth),
            Class::Subvec => {
                let from = count_field(store, &data[2])?;
                let to = count_field(store, &data[3])?;
                let backing = self.indexed_count(store, &data[1], depth + 1)?;
                if from > to || to > backing || end > to - from {
                    return Err(wasmtime::Error::msg("Subvector slice exceeds bounds"));
                }
                self.indexed_slice(store, &data[1], from + start, from + end, depth + 1)
            }
            _ => Err(wasmtime::Error::msg(
                "Indexed slice needs canonical vector/subvector",
            )),
        }
    }

    pub(super) fn vector_slice(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        start: usize,
        end: usize,
        depth: usize,
    ) -> wasmtime::Result<Vec<Observation>> {
        let values = self.vector_values(store, data, start, end, depth)?;
        values
            .iter()
            .map(|item| self.value(store, item, depth + 1))
            .collect()
    }

    pub(super) fn vector_values(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        start: usize,
        end: usize,
        _depth: usize,
    ) -> wasmtime::Result<Vec<Val>> {
        let count = count(store, &data[1])?;
        if start > end || end > count {
            return Err(wasmtime::Error::msg("Vector sequence offset exceeds count"));
        }
        let shift = count_field(store, &data[2])?;
        if !(5..=30).contains(&shift) || shift % 5 != 0 {
            return Err(wasmtime::Error::msg("Invalid vector trie shift"));
        }
        if end - start > self.remaining {
            return Err(wasmtime::Error::msg("ABI2 decoder traversal limit"));
        }
        let tail_start = if count <= 32 {
            0
        } else {
            ((count - 1) >> 5) << 5
        };
        if tail_start as u64 > (1_u64 << (shift + 5)) {
            return Err(wasmtime::Error::msg("Vector count exceeds trie capacity"));
        }
        let tail = self.source_array(store, &data[4], count - tail_start)?;
        let (root_class, root_data) = self.object(store, &data[3])?;
        if root_class != Class::Node || sentinel(store, &root_data[0])? != Some(0) {
            return Err(wasmtime::Error::msg(
                "Persistent vector root has an active edit token",
            ));
        }
        self.node(store, &data[3])?;
        let mut result = Vec::with_capacity(end - start);
        for index in start..end {
            let item = if index >= tail_start {
                tail[index - tail_start].clone()
            } else {
                let mut current = data[3].clone();
                let mut level = shift;
                loop {
                    let array = self.node(store, &current)?;
                    if level == 0 {
                        break array[index & 31].clone();
                    }
                    current = array[(index >> level) & 31].clone();
                    level -= 5;
                }
            };
            result.push(item);
        }
        Ok(result)
    }

    pub(super) fn chunked(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        let (class, vector) = self.object(store, &data[0])?;
        if class != Class::Vector {
            return Err(wasmtime::Error::msg(
                "Chunked sequence needs canonical vector",
            ));
        }
        let count = count(store, &vector[1])?;
        let index = count_field(store, &data[2])?;
        let offset = count_field(store, &data[3])?;
        let node = self.raw_array(store, &data[1])?;
        let length = node.len();
        if index >= count
            || index % 32 != 0
            || length != (count - index).min(32)
            || offset >= length
        {
            return Err(wasmtime::Error::msg("Malformed chunked sequence bounds"));
        }
        if count - index - offset > self.remaining {
            return Err(wasmtime::Error::msg("ABI2 decoder traversal limit"));
        }
        let mut result = Vec::with_capacity(count - index - offset);
        for item in offset..length {
            let value = node[item].clone();
            result.push(self.value(store, &value, depth + 1)?);
        }
        result.extend(self.vector_range(store, &vector, index + length, depth)?);
        Ok(Observation::List(result))
    }

    pub(super) fn raw_array(
        &self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
    ) -> wasmtime::Result<Vec<Val>> {
        fn uint32(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<u32> {
            let n = f64::from_bits(number_bits(store, value)?);
            if !n.is_finite() || n < 0.0 || n > f64::from(u32::MAX) || n.fract() != 0.0 {
                return Err(wasmtime::Error::msg("Invalid source array uint32"));
            }
            Ok(n as u32)
        }
        fn args(
            store: &mut StoreContextMut<'_, ()>,
            value: &Val,
        ) -> wasmtime::Result<Rooted<wasmtime::ArrayRef>> {
            let array = non_null_ref(value)?
                .rooted_array(&mut *store)?
                .ok_or_else(|| wasmtime::Error::msg("Malformed source array storage"))?;
            if !matches!(
                array.ty(&*store)?.element_type(),
                StorageType::ValType(wasmtime::ValType::Ref(_))
            ) {
                return Err(wasmtime::Error::msg("Malformed source array element type"));
            }
            Ok(array)
        }
        // An object array (#378): a packed array whose storage holds values.
        if let Some(packed) = non_null_ref(value)?.rooted_struct(&mut *store)? {
            let fields = packed.rooted_fields(&mut *store)?;
            if let [Val::AnyRef(Some(storage)), _] = fields.as_slice() {
                if let Some(storage) = storage.rooted_array(&mut *store)? {
                    if matches!(
                        storage.ty(&*store)?.element_type(),
                        StorageType::ValType(wasmtime::ValType::Ref(_))
                    ) {
                        return Ok(storage.rooted_elements(&mut *store)?);
                    }
                }
            }
        }
        let (class, data) = self.object(store, value)?;
        if class != Class::SourceArray {
            return Err(wasmtime::Error::msg("Expected canonical source array"));
        }
        let backing = args(store, &data[0])?;
        if backing.len(&*store)? != 4 {
            return Err(wasmtime::Error::msg(
                "Malformed source array backing layout",
            ));
        }
        let backing = backing.rooted_elements(&mut *store)?;
        let length = uint32(store, &backing[0])?;
        // Host observation is bounded before allocation, independently of the
        // sparse logical length. No guest operations or fabricated nil values.
        if length > 1_000_000 {
            return Err(wasmtime::Error::msg("ABI2 decoder source array limit"));
        }
        let dense = args(store, &backing[2])?;
        let mask = non_null_ref(&backing[3])?
            .rooted_array(&mut *store)?
            .ok_or_else(|| wasmtime::Error::msg("Malformed source array presence mask"))?;
        if !matches!(mask.ty(&*store)?.element_type(), StorageType::I16)
            || mask.len(&*store)? != dense.len(&*store)?
        {
            return Err(wasmtime::Error::msg(
                "Malformed source array dense/presence layout",
            ));
        }
        // A host-only absent-slot placeholder: a one-field i32 struct tagged
        // UNDEFINED. The decoder reads only its sentinel tag; it never escapes.
        let undefined = {
            let ty = wasmtime::StructType::new(
                store.engine(),
                [wasmtime::FieldType::new(
                    wasmtime::Mutability::Const,
                    StorageType::ValType(wasmtime::ValType::I32),
                )],
            )?;
            let allocator = wasmtime::StructRefPre::new(&mut *store, ty);
            let placeholder = wasmtime::StructRef::new(
                &mut *store,
                &allocator,
                &[Val::I32(suss_compile::runtime_abi::UNDEFINED)],
            )?;
            Val::from(placeholder.to_anyref())
        };
        let mut result = vec![undefined; length as usize];
        let dense_length = dense.len(&*store)?;
        for index in 0..dense_length {
            match mask.rooted_get(&mut *store, index)?.unwrap_i32() {
                0 => (),
                // Push growth leaves capacity past the length (#348), absent.
                1 if index < length => result[index as usize] = dense.rooted_get(&mut *store, index)?,
                _ => return Err(wasmtime::Error::msg("Malformed source array presence bit")),
            }
        }
        let mut next = backing[1].clone();
        let mut previous = None;
        let mut nodes = 0;
        while sentinel(store, &next)? != Some(0) {
            nodes += 1;
            if nodes > 1_000_001 {
                return Err(wasmtime::Error::msg("ABI2 decoder sparse chain limit"));
            }
            let node = args(store, &next)?;
            if node.len(&*store)? != 3 {
                return Err(wasmtime::Error::msg("Malformed source array sparse node"));
            }
            let node = node.rooted_elements(&mut *store)?;
            let key = uint32(store, &node[0])?;
            // Strict ordering also rejects every cycle when its key repeats.
            if previous.is_some_and(|prior| key <= prior)
                || key < dense_length
                || (key != u32::MAX && key >= length)
            {
                return Err(wasmtime::Error::msg(
                    "Malformed source array sparse key order/range",
                ));
            }
            if key != u32::MAX {
                result[key as usize] = node[1].clone();
            }
            previous = Some(key);
            next = node[2].clone();
        }
        Ok(result)
    }

    pub(super) fn map(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        class: Class,
        data: &[Val],
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        if class == Class::TreeMap {
            return self.tree_map(store, data, depth);
        }
        let declared = count_field(store, &data[1])?;
        if declared > self.remaining / 2 {
            return Err(wasmtime::Error::msg("ABI2 decoder traversal limit"));
        }
        let mut pairs = Vec::with_capacity(declared);
        if class == Class::ArrayMap {
            let array = self.source_array(store, &data[2], declared * 2)?;
            for index in 0..declared {
                let key = array[index * 2].clone();
                let value = array[index * 2 + 1].clone();
                pairs.push((
                    self.value(store, &key, depth + 1)?,
                    self.value(store, &value, depth + 1)?,
                ));
            }
        } else {
            match sentinel(store, &data[3])? {
                Some(2) => (),
                Some(4) => {
                    self.spend(1)?;
                    pairs.push((Observation::Nil, self.value(store, &data[4], depth + 1)?));
                }
                _ => return Err(wasmtime::Error::msg("Malformed hash map nil-key flag")),
            }
            if sentinel(store, &data[2])? != Some(0) {
                self.hash_node(store, &data[2], 0, depth, declared, &mut pairs)?;
            }
            if pairs.len() != declared {
                return Err(wasmtime::Error::msg(
                    "Hash map count disagrees with storage",
                ));
            }
        }
        Ok(Observation::Map(pairs))
    }

    /// Read the actual canonical node graph in its stored order. No guest
    /// comparator, sequence, printer, equality or collection count is invoked.
    fn tree_map(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        data: &[Val],
        depth: usize,
    ) -> wasmtime::Result<Observation> {
        let declared = count_field(store, &data[2])?;
        if declared > self.remaining / 2 {
            return Err(wasmtime::Error::msg("ABI2 decoder traversal limit"));
        }
        let mut pairs = Vec::with_capacity(declared);
        let mut stack = Vec::new();
        let mut current = data[1].clone();
        loop {
            while sentinel(store, &current)? != Some(0) {
                self.spend(1)?;
                if stack.len() >= 128 {
                    return Err(wasmtime::Error::msg("ABI2 decoder tree path limit"));
                }
                let (class, fields) = self.object(store, &current)?;
                if !matches!(class, Class::BlackNode | Class::RedNode) {
                    return Err(wasmtime::Error::msg("Sorted map needs canonical tree node"));
                }
                current = fields[2].clone();
                stack.push(fields);
            }
            let Some(fields) = stack.pop() else { break };
            if pairs.len() >= declared {
                return Err(wasmtime::Error::msg(
                    "Tree map count disagrees with storage",
                ));
            }
            pairs.push((
                self.value(store, &fields[0], depth + 1)?,
                self.value(store, &fields[1], depth + 1)?,
            ));
            current = fields[3].clone();
        }
        if pairs.len() != declared {
            return Err(wasmtime::Error::msg(
                "Tree map count disagrees with storage",
            ));
        }
        Ok(Observation::Map(pairs))
    }

    fn hash_node(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        level: usize,
        depth: usize,
        declared: usize,
        pairs: &mut Vec<(Observation, Observation)>,
    ) -> wasmtime::Result<()> {
        let mut raw = Vec::new();
        self.hash_node_values(
            store,
            value,
            level,
            depth,
            declared.saturating_sub(pairs.len()),
            &mut raw,
        )?;
        for (key, value) in raw {
            pairs.push((
                self.value(store, &key, depth + 1)?,
                self.value(store, &value, depth + 1)?,
            ));
        }
        Ok(())
    }

    pub(super) fn hash_node_values(
        &mut self,
        store: &mut StoreContextMut<'_, ()>,
        value: &Val,
        level: usize,
        depth: usize,
        declared: usize,
        pairs: &mut Vec<(Val, Val)>,
    ) -> wasmtime::Result<()> {
        if level > 7 {
            return Err(wasmtime::Error::msg("Hash trie exceeds 32-bit path depth"));
        }
        self.spend(1)?;
        let (class, data) = self.object(store, value)?;
        match class {
            Class::ArrayNode => {
                let expected = count_field(store, &data[1])?;
                let array = self.source_array(store, &data[2], 32)?;
                let mut occupied = 0;
                for index in 0..32 {
                    let child = array[index].clone();
                    if !internal_absent(store, &child)? {
                        occupied += 1;
                        self.hash_node_values(store, &child, level + 1, depth, declared, pairs)?;
                    }
                }
                if occupied != expected {
                    return Err(wasmtime::Error::msg(
                        "Hash array node count disagrees with storage",
                    ));
                }
            }
            Class::BitmapNode | Class::CollisionNode => {
                let collision = class == Class::CollisionNode;
                let bitmap = signed_word(store, &data[1])?;
                let count = if collision {
                    count_field(store, &data[2])?
                } else {
                    bitmap.count_ones() as usize
                };
                if collision && count == 0 {
                    return Err(wasmtime::Error::msg("Empty hash collision node"));
                }
                let array = self.raw_array(store, &data[if collision { 3 } else { 2 }])?;
                let length = array.len();
                if length % 2 != 0 || count * 2 > length || count > self.remaining {
                    return Err(wasmtime::Error::msg(
                        "Hash node population exceeds storage or traversal bound",
                    ));
                }
                for index in 0..count {
                    let key = array[index * 2].clone();
                    let value = array[index * 2 + 1].clone();
                    if internal_absent(store, &key)? {
                        if collision {
                            return Err(wasmtime::Error::msg("Absent key in hash collision node"));
                        }
                        self.hash_node_values(store, &value, level + 1, depth, declared, pairs)?;
                    } else {
                        if pairs.len() >= declared {
                            return Err(wasmtime::Error::msg(
                                "Hash trie exceeds declared map count",
                            ));
                        }
                        pairs.push((key, value));
                    }
                }
            }
            _ => return Err(wasmtime::Error::msg("Expected canonical hash trie node")),
        }
        Ok(())
    }
}
