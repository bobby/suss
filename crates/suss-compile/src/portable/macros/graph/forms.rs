use super::*;

impl<'a, 'store> AnalysisGraph<'a, 'store> {
    pub(super) fn charge(&mut self, units: usize) -> Result<()> {
        self.session.charge_host_work(units as u64)
    }
    pub(super) fn scalar(&mut self, value: Literal) -> Result<Value> {
        let kind = match &value {
            Literal::Nil => Kind::Nil,
            Literal::Bool(value) => Kind::Bool(*value),
            Literal::Number(value) | Literal::ObjectNumber(value) => Kind::Number(*value),
            Literal::Long(value) => Kind::Long(*value),
            Literal::BigInt { negative, limbs, big_integer } => {
                self.charge(limbs.len())?;
                Kind::Exact(suss_reader::forms::ExactNumber::integer(*negative, limbs.clone(), !big_integer))
            }
            Literal::Ratio { negative, numerator, denominator } => {
                self.charge(numerator.len() + denominator.len())?;
                Kind::Exact(suss_reader::forms::ExactNumber::ratio(*negative, numerator.clone(), denominator.clone()))
            }
            Literal::Decimal { negative, unscaled, scale } => {
                self.charge(unscaled.len())?;
                Kind::Exact(suss_reader::forms::ExactNumber::decimal(*negative, unscaled.clone(), *scale))
            }
            Literal::String(value) => {
                self.charge(value.len())?;
                Kind::String(value.clone())
            },
            Literal::Undefined => {
                self.charge(0)?;
                return self.recipe(Recipe::Scalar(value));
            }
        };
        let key = self.reader_key(&Form {
            span: 0..0,
            metadata: vec![],
            kind,
        })?;
        self.charge(1)?;
        if let Some(value) = self.forms.get(key.0).and_then(Option::as_ref) {
            return Ok(*value);
        }
        self.charge(if let Literal::String(units) = &value {
            units.len()
        } else {
            0
        })?;
        let value = self.recipe(Recipe::Scalar(value))?;
        self.store_form_key(key, value)?;
        Ok(value)
    }
    pub(super) fn text(&mut self, value: &str) -> Result<Value> {
        self.scalar(Literal::String(value.encode_utf16().collect()))
    }
    pub(super) fn number(&mut self, value: usize) -> Result<Value> {
        self.scalar(Literal::Long(value as i64))
    }
    pub(super) fn flag(&mut self, value: bool) -> Result<Value> {
        self.scalar(Literal::Bool(value))
    }
    pub(super) fn keyword(&mut self, key: impl AsRef<str>) -> Result<Value> {
        let name = key.as_ref();
        self.charge(name.len().saturating_add(2))?;
        if let Some(value) = self.keys.get(name) { return Ok(*value); }
        self.charge(name.encode_utf16().count() * 2)?;
        let (namespace, name_part) = name.split_once('/').filter(|_| name != "/").map_or((None, name), |(ns, name)| (Some(ns), name));
        let value = self.recipe(Recipe::Identifier {
            namespace: namespace.map(str::to_owned), name: name_part.into(), keyword: true,
        })?;
        self.keys.insert(name.to_owned(), value);
        Ok(value)
    }
    pub(super) fn symbol(&mut self, name: &str) -> Result<Value> {
        // Only compiler-created plain symbols are interned. Reader forms retain
        // their own metadata, spans and provenance through form transport.
        self.charge(name.len().saturating_add(1))?;
        if let Some(value) = self.symbols.get(name) {
            return Ok(*value);
        }
        self.charge(name.encode_utf16().count() * 2)?;
        let (namespace, short) = name
            .split_once('/')
            .filter(|_| name != "/")
            .map_or((None, name), |(ns, name)| (Some(ns), name));
        let value = self.recipe(Recipe::Identifier {
            namespace: namespace.map(str::to_owned),
            name: short.into(),
            keyword: false,
        })?;
        self.symbols.insert(name.into(), value);
        Ok(value)
    }
    pub(super) fn map<K: AsRef<str>>(&mut self, entries: Vec<(K, Value)>) -> Result<Value> {
        let entries = entries
            .into_iter()
            .map(|(key, value)| Ok((self.keyword(key)?, value)))
            .collect::<Result<Vec<_>>>()?;
        self.map_values(entries)
    }
    pub(super) fn map_values(&mut self, entries: Vec<(Value, Value)>) -> Result<Value> {
        self.charge(entries.len().saturating_add(1))?;
        if let Some(value) = self.maps.get(&entries) {
            return Ok(*value);
        }
        self.charge(0)?;
        let value = self.recipe(Recipe::Map(entries.clone()))?;
        self.maps.insert(entries, value);
        Ok(value)
    }
    /// Finalize a task in its already-charged placeholder. New immutable maps
    /// occupy that slot directly; a cache hit keeps an alias to the canonical
    /// map recipe so runtime identity sharing remains unchanged.
    pub(super) fn map_in_task_slot<K: AsRef<str>>(&mut self, slot: Value, entries: Vec<(K, Value)>) -> Result<Value> {
        let entries = entries
            .into_iter()
            .map(|(key, value)| Ok((self.keyword(key)?, value)))
            .collect::<Result<Vec<_>>>()?;
        self.charge(entries.len().saturating_add(1))?;
        if let Some(value) = self.maps.get(&entries) {
            self.recipes[slot] = Some(Recipe::Alias(*value));
            return Ok(slot);
        }
        self.recipes[slot] = Some(Recipe::Map(entries.clone()));
        self.maps.insert(entries, slot);
        Ok(slot)
    }
    pub(super) fn vector(&mut self, values: &[Value]) -> Result<Value> {
        self.charge(values.len().saturating_add(1))?;
        if let Some(value) = self.vectors.get(values) {
            return Ok(*value);
        }
        self.charge(0)?;
        let value = self.recipe(Recipe::Vector(values.to_vec()))?;
        self.vectors.insert(values.to_vec(), value);
        Ok(value)
    }
    pub(super) fn form(&mut self, form: &Form, _depth: usize) -> Result<Value> {
        validate_form_data(form, &mut |units| self.session.charge_host_work(units))?;
        self.form_data(form, 0)
    }
    pub(super) fn store_form_key(&mut self, key: KeyId, value: Value) -> Result<()> {
        raw_keys::bind(&mut self.forms, key, value, &mut |units| {
            self.session.charge_host_work(units)
        })
    }
    pub(super) fn form_data(&mut self, form: &Form, reader_depth: usize) -> Result<Value> {
        self.form_data_selected(form, reader_depth, None, &mut None)
    }
    pub(super) fn definition_with_initializer(
        &mut self, definition: &Form, initializer: Option<&Form>, depth: usize,
    ) -> Result<(Value, Option<Value>)> {
        // Exactly the existing full definition guard, before any correspondence
        // or recipe lookup. It also validates the candidate child and metadata.
        validate_form_data(definition, &mut |units| self.session.charge_host_work(units))?;
        let selected = match (&definition.kind, initializer) {
            (Kind::List(items), Some(initializer)) if !items.is_empty() => {
                if initializer_plan::same(self.session, items.last().unwrap(), initializer)? {
                    Some(items.len() - 1)
                } else { None }
            }
            _ => None,
        };
        let mut child_key = None;
        let value = self.form_data_selected(definition, depth, selected, &mut child_key)?;
        self.charge(1)?;
        let child = child_key.and_then(|key| self.forms.get(key.0).and_then(Option::as_ref).copied());
        Ok((value, child))
    }
    pub(super) fn form_data_selected(
        &mut self, form: &Form, reader_depth: usize, selected: Option<usize>,
        child_key: &mut Option<KeyId>,
    ) -> Result<Value> {
        self.charge(8)?;
        let mut plan = std::mem::take(&mut self.form_plan);
        debug_assert!(plan.nodes.is_empty());
        // All early returns remain inside the original builder. A failed build
        // or failed reset drops its local Plan normally, retaining no entries
        // and preserving the original build error without fallible cleanup.
        let value = self.form_data_planned(form, reader_depth, selected, child_key, &mut plan)?;
        plan.clear_metered(&mut |units| self.session.charge_host_work(units))?;
        self.charge(8)?;
        self.form_plan = plan;
        Ok(value)
    }
    pub(super) fn form_data_planned(
        &mut self, form: &Form, _reader_depth: usize, selected: Option<usize>,
        child_key: &mut Option<KeyId>, plan: &mut Plan,
    ) -> Result<Value> {
        #[derive(Clone, Copy)]
        enum Shape {
            List,
            Vector,
            Set,
            Map,
            Form,
        }
        enum Input<'a> { Borrowed(&'a Form), Owned(Form) }
        impl Input<'_> {
            fn form(&self) -> &Form {
                match self { Self::Borrowed(form) => form, Self::Owned(form) => form }
            }
            fn leaf(self, session: &mut SessionHost<'_>) -> Result<Form> {
                match self {
                    // A queue literal is transported whole, with its metadata.
                    Self::Owned(form) if matches!(form.kind, Kind::Tagged { .. }) => Ok(form),
                    Self::Borrowed(form) if matches!(form.kind, Kind::Tagged { .. }) => {
                        crate::portable::clone_form_metered(form, &mut |units| {
                            session.charge_host_work(units).map_err(|error| portable::Diagnostic {
                                span: form.span.clone(),
                                message: error.to_string(),
                            })
                        })
                        .map_err(SessionError::Compile)
                    }
                    Self::Owned(mut form) => {
                        let kind = form.take_kind();
                        Ok(Form { span: form.span.clone(), metadata: vec![], kind })
                    }
                    Self::Borrowed(form) => {
                        let bytes = match &form.kind {
                            Kind::String(v) => v.len().saturating_mul(2),
                            Kind::Symbol(v) => v.name.len().saturating_add(v.namespace.as_ref().map_or(0, String::len)),
                            Kind::Keyword(v) => v.name.len().saturating_add(v.namespace.as_ref().map_or(0, String::len)),
                            _ => 0,
                        };
                        session.charge_host_work((bytes as u64).saturating_add(1))?;
                        let kind = match &form.kind {
                            Kind::Nil => Kind::Nil,
                            Kind::Bool(v) => Kind::Bool(*v),
                            Kind::Number(v) => Kind::Number(*v),
                            Kind::Long(v) => Kind::Long(*v),
                            Kind::Exact(v) => Kind::Exact(v.clone()),
                            Kind::Instant(v) => Kind::Instant(*v),
                            Kind::Uuid(v) => Kind::Uuid(*v),
                            Kind::Pattern(v) => Kind::Pattern(v.clone()),
                            Kind::String(v) => Kind::String(v.clone()),
                            Kind::Symbol(v) => Kind::Symbol(v.clone()),
                            Kind::Keyword(v) => Kind::Keyword(v.clone()),
                            _ => return Err(SessionError::Host(wasmtime::Error::msg("Expected atomic native form"))),
                        };
                        Ok(Form { span: form.span.clone(), metadata: vec![], kind })
                    }
                }
            }
        }
        enum Work<'a> {
            Visit(Form, usize),
            BorrowedVisit(&'a Form, usize),
            Finish {
                key: KeyId,
                shape: Shape,
                child_count: usize,
                metadata_shape: Option<MetadataShape>,
                set_item_count: usize,
                base_value: Option<Value>,
            },
        }

        // Identity planning is native-only. Raw metadata participates in keys,
        // but only the existing normalized-metadata path builds guest recipes.
        let root_plan = self.raw_keys.plan(form, plan, &mut |units| {
            self.session.charge_host_work(units)
        })?;
        if let Some(index) = selected {
            self.charge(2)?;
            let node = &plan.nodes[root_plan];
            *child_key = node.children.get(node.metadata_count + index)
                .map(|id| plan.nodes[*id].key);
        }
        // A recipe hit needs no owned payload. Plan the exact borrowed key
        // before copying, retaining full validation and source-data equality.
        self.charge(1)?;
        let root_key = plan.nodes[root_plan].key;
        if let Some(value) = self.forms.get(root_key.0).and_then(Option::as_ref).copied() {
            self.charge(1)?;
            return Ok(value);
        }
        // Retain the existing owned-visit stack for generated metadata. Body
        // visits borrow immutable inputs; no child arena or whole-tree copy.
        let mut work = vec![Work::BorrowedVisit(form, root_plan)];
        let mut values = Vec::<Value>::new();
        while let Some(item) = work.pop() {
            let (input, plan_id) = match item {
                Work::BorrowedVisit(form, id) => (Input::Borrowed(form), id),
                Work::Visit(form, id) => (Input::Owned(form), id),
                Work::Finish {
                    key,
                    shape,
                    child_count,
                    metadata_shape,
                    set_item_count,
                    base_value,
                } => {
                    if values.len() < child_count {
                        return Err(SessionError::Host(wasmtime::Error::msg(
                            "Invalid reader form work stack",
                        )));
                    }
                    let children = values.split_off(values.len() - child_count);
                    let metadata_offset = usize::from(metadata_shape.is_some());
                    let data_values = &children[..child_count - metadata_offset];
                    let base = match (shape, base_value) {
                        (Shape::List, _) => self.recipe(Recipe::List(data_values.to_vec()))?,
                        (Shape::Vector, _) => {
                            self.recipe(Recipe::ReaderVector(data_values.to_vec()))?
                        }
                        (Shape::Set, _) if metadata_shape.is_none() => {
                            self.recipe(Recipe::ReaderSet(data_values.to_vec()))?
                        }
                        (Shape::Set, _) => self.recipe(Recipe::Scalar(Literal::Nil))?,
                        (Shape::Map, _) => {
                            let entries = data_values
                                .chunks_exact(2)
                                .map(|pair| (pair[0], pair[1]))
                                .collect();
                            self.recipe(Recipe::ReaderMap(entries))?
                        }
                        (Shape::Form, Some(value)) => value,
                        (Shape::Form, None) => unreachable!(),
                    };
                    let value = if let Some(metadata_shape) = metadata_shape {
                        let metadata = *children.last().unwrap();
                        let set_items = if set_item_count > 0 {
                            data_values[..set_item_count].to_vec()
                        } else {
                            vec![]
                        };
                        self.recipe(Recipe::Metadata {
                            shape: metadata_shape,
                            value: base,
                            metadata,
                            set_items,
                        })?
                    } else {
                        base
                    };
                    self.store_form_key(key, value)?;
                    values.push(value);
                    continue;
                }
            };
            self.charge(1)?;
            let key = plan.nodes[plan_id].key;
            if let Some(value) = self.forms.get(key.0).and_then(Option::as_ref).copied() {
                self.charge(1)?;
                values.push(value);
                continue;
            }
            let form = input.form();
            if matches!(&form.kind, Kind::Nil | Kind::Bool(_) | Kind::Number(_) | Kind::Long(_) | Kind::String(_)) {
                if !form.metadata.is_empty() {
                    return Err(SessionError::Host(wasmtime::Error::msg("Metadata requires a symbol or collection")));
                }
                let mut leaf = input.leaf(self.session)?;
                let literal = match leaf.take_kind() {
                    Kind::Nil => Literal::Nil,
                    Kind::Bool(v) => Literal::Bool(v),
                    Kind::Number(v) => Literal::Number(v),
                    Kind::Long(v) => Literal::Long(v),
                    Kind::String(v) => Literal::String(v),
                    _ => unreachable!("scalar kind checked before ownership copy"),
                };
                let value = self.recipe(Recipe::Scalar(literal))?;
                self.store_form_key(key, value)?;
                values.push(value);
                continue;
            }
            let metadata_shape = if form.metadata.is_empty()
                || matches!(form.kind, Kind::Tagged { .. }) { None } else {
                Some(match &form.kind {
                    Kind::Symbol(_) => MetadataShape::Symbol,
                    Kind::List(items) => MetadataShape::List { empty: items.is_empty() },
                    Kind::Vector(_) => MetadataShape::Vector,
                    Kind::Map(items) => MetadataShape::Map { large: items.len() > 16 },
                    Kind::Set(_) => MetadataShape::Set,
                    _ => return Err(SessionError::Host(wasmtime::Error::msg("Metadata requires a symbol or collection"))),
                })
            };
            let metadata_form = if metadata_shape.is_some() {
                let pairs = crate::portable_macro_data::normalized_reader_metadata(self.session, form)?;
                Some(Form { span: form.span.clone(), metadata: vec![], kind: Kind::Map(pairs) })
            } else { None };
            let (shape, body_count) = match &form.kind {
                Kind::List(items) => (Shape::List, items.len()),
                Kind::Vector(items) => (Shape::Vector, items.len()),
                Kind::Set(items) => (Shape::Set, items.len()),
                Kind::Map(items) => {
                    if items.len() % 2 != 0 {
                        return Err(SessionError::Host(wasmtime::Error::msg("Macro form map requires paired entries")));
                    }
                    (Shape::Map, items.len())
                }
                Kind::Conditional(_) | Kind::SplicingConditional(_) | Kind::Discard(_) | Kind::Prefix { .. } => {
                    return Err(SessionError::Host(wasmtime::Error::msg("Native macro data requires resolved reader prefixes")));
                }
                _ => (Shape::Form, 0),
            };
            let mut base_value = None;
            let body = if matches!(shape, Shape::Form) {
                let data = input.leaf(self.session)?;
                let value = self.recipe(Recipe::Form(data))?;
                if metadata_shape.is_none() {
                    self.store_form_key(key, value)?;
                    values.push(value);
                    continue;
                }
                base_value = Some(value);
                None
            } else { Some(input) };
            let metadata_plan = if let Some(form) = metadata_form {
                let id = self.raw_keys.plan(&form, plan, &mut |units| self.session.charge_host_work(units))?;
                Some((form, id))
            } else { None };
            work.push(Work::Finish {
                key, shape, child_count: body_count + usize::from(metadata_plan.is_some()),
                metadata_shape, set_item_count: if matches!(shape, Shape::Set) { body_count } else { 0 }, base_value,
            });
            // LIFO: push metadata first, then reversed body children, preserving
            // textual body order followed by normalized metadata.
            if let Some((form, id)) = metadata_plan { work.push(Work::Visit(form, id)); }
            let offset = plan.nodes[plan_id].metadata_count;
            match body {
                Some(Input::Borrowed(form)) => {
                    let items = match &form.kind {
                        Kind::List(v) | Kind::Vector(v) | Kind::Set(v) | Kind::Map(v) => v,
                        _ => unreachable!("collection shape checked above"),
                    };
                    for (index, child) in items.iter().enumerate().rev() {
                        work.push(Work::BorrowedVisit(child, plan.nodes[plan_id].children[offset + index]));
                    }
                }
                Some(Input::Owned(mut form)) => {
                    let items = match form.take_kind() {
                        Kind::List(v) | Kind::Vector(v) | Kind::Set(v) | Kind::Map(v) => v,
                        _ => unreachable!("collection shape checked above"),
                    };
                    for (index, child) in items.into_iter().enumerate().rev() {
                        work.push(Work::Visit(child, plan.nodes[plan_id].children[offset + index]));
                    }
                }
                None => {}
            }
        }
        if values.len() != 1 {
            return Err(SessionError::Host(wasmtime::Error::msg(
                "Invalid reader form result stack",
            )));
        }
        Ok(values[0])
    }
}
