//! Rooted construction of collections, identifiers and quoted forms.
use crate::portable_session::gc::*;
use super::*;

impl FormBridge {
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
            let Some(structure) = reference(&value)?.rooted_struct(&mut store)? else {
                return Ok(None);
            };
            let storage = structure.rooted_fields(&mut store)?;
            if storage.len() != 4 {
                return Ok(None);
            }
            // A closure with one capture is also four fields (ADR-0004), its
            // first a code struct: only an object's first field is a
            // descriptor.
            let is_descriptor = match storage[0].anyref().flatten() {
                Some(first) => match first.rooted_struct(&mut store)? {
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
    pub(super) fn set_with_metadata(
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
                        Kind::Instant(value) => {
                            let ms = self.scalar(session, &Literal::Long(value.0))?;
                            self.construct(session, Class::Instant, &[&ms])?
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
}
