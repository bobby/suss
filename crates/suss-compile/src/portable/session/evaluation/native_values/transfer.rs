//! Preserve scalar types and reconstruct immutable data with live references.
//! Constants are transported through the same scoped import and export paths.
use crate::portable_session::gc::*;
use super::*;

impl SessionHost<'_> {
    fn export_materialized_value(
        &mut self,
        value: &SessionValue,
    ) -> Result<Transfer, SessionError> {
        if let Some(endpoint) = self.native_value_endpoint(value)?
            && matches!(&endpoint.kind, NativeKind::Materialized { .. })
        {
            return Ok(Transfer::Native(endpoint));
        }
        let state = self.value_state()?;
        if let Some(endpoint) = self.existing_native_value(&state, value)?
            && matches!(&endpoint.kind, NativeKind::Materialized { .. })
        {
            return Ok(Transfer::Native(endpoint));
        }
        let bridge = state.bridge(self)?;
        // Temporary nested roots are authenticated by the original builtin
        // descriptors. They never enter the persistent compiler constant pool.
        // Opaque/mutable objects and unrealized sequences remain unsupported.
        let runtime = self.runtime;
        let closure_test = runtime
            .get_func(&mut self.store, "closure-value-test")
            .unwrap();
        let class_test = runtime.get_func(&mut self.store, "class-value-is").unwrap();
        let instance_test = runtime
            .get_func(&mut self.store, "object-instance")
            .unwrap();
        let identity_test = runtime
            .get_func(&mut self.store, "native-identical-test")
            .unwrap();
        let var_class = registry_lock(&state.var_class).clone().unwrap();
        let unbound_class = registry_lock(&state.unbound_class).clone().unwrap();
        let meta_fn_class = registry_lock(&state.meta_fn_class).clone().unwrap();
        let namespace_class = registry_lock(&state.namespace)
            .as_ref()
            .unwrap()
            .namespace
            .clone();
        let array_test = self
            .runtime
            .get_func(&mut self.store, "object-array-test")
            .unwrap();
        let (form, roots) = bridge.read_transport(
            self,
            value,
            self.identity,
            closure_test,
            class_test,
            instance_test,
            identity_test,
            var_class,
            unbound_class,
            meta_fn_class,
            namespace_class,
            array_test,
        )?;
        let mut constants = BTreeMap::new();
        for (index, root, _) in roots {
            self.charge_host_work(1)?;
            let value = self.root_value(&root)?;
            let transfer =
                stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || self.export_value(&value))?;
            constants.insert(index, transfer);
        }
        let nominal = {
            let runtime = self.runtime;
            let mut roots = RootScope::new(&mut self.store);
            let input = value.val(&mut roots.as_context_mut());
            let mut result = [Val::I32(0)];
            runtime
                .get_func(&mut roots, "object-same-descriptor")
                .unwrap()
                .call_rooted(&mut roots, &[input, input], &mut result)?;
            result[0].unwrap_i32() != 0
        };
        // Keywords retain their interned destination roots. Actual canonical
        // empty roots also map to the destination's corresponding singleton;
        // merely having an empty payload is insufficient to qualify.
        if !nominal
            || matches!(&form.kind, Kind::Keyword(_))
            || bridge.is_canonical_empty(self, value)?
        {
            if !constants.is_empty() {
                return Err(wasmtime::Error::msg(
                    "Scalar or canonical singleton cannot contain scoped native roots",
                )
                .into());
            }
            return Ok(Transfer::Data(form));
        }
        self.retain_native_value(&state, value, NativeKind::Materialized { form, constants })
    }
    /// Scalars have no native identity carrier or metadata. Use the same
    /// physical scalar predicates as the nominal decoder, without running every
    /// function/class/Var test for each nil or numeric sequence field.
    pub(super) fn plain_transfer_scalar(&mut self, value: &SessionValue) -> Result<Option<Form>, SessionError> {
        let interrupt = self.host_work_interrupt();
        self.inspect(value, |mut store, value| {
            let kind = if let Some(number) = runtime_number(&mut store, &value)? {
                match number {
                    RuntimeNumber::Long(value) => Kind::Long(value),
                    RuntimeNumber::Double(value) => Kind::Number(value),
                }
            } else if let Some(tag) = sentinel_tag(&mut store, &value)? {
                match tag as i32 {
                    runtime_abi::NIL => Kind::Nil,
                    runtime_abi::FALSE => Kind::Bool(false),
                    runtime_abi::TRUE => Kind::Bool(true),
                    _ => return Ok(None),
                }
            } else {
                let Some(reference) = value.anyref().flatten() else { return Ok(None); };
                let Some(array) = reference.rooted_array(&mut store)? else { return Ok(None); };
                if !matches!(array.ty(&store)?.element_type(), StorageType::I16) {
                    return Ok(None);
                }
                let length = array.len(&store)?;
                let mut units = Vec::with_capacity((length as usize).min(4096));
                for index in 0..length {
                    SessionHost::consume_host_work(store.as_context_mut(), 1, &interrupt)?;
                    units.push(array.rooted_get(&mut store, index)?.unwrap_i32() as u16);
                }
                Kind::String(units)
            };
            SessionHost::consume_host_work(store.as_context_mut(), 1, &interrupt)?;
            Ok(Some(Form { span: 0..0, metadata: vec![], kind }))
        })
    }
    pub(super) fn export_value(&mut self, value: &SessionValue) -> Result<Transfer, SessionError> {
        self.check(value)?;
        let _operation = self.operation_budget_scope()?;
        self.charge_host_work(1)?;
        if let Some(form) = self.plain_transfer_scalar(value)? {
            self.value_state()?;
            return Ok(Transfer::Data(form));
        }
        if let Some(endpoint) = self.native_value_endpoint(value)? {
            return Ok(Transfer::Native(endpoint));
        }
        let state = self.value_state()?;
        let (function, wrapped) = {
            let mut roots = RootScope::new(&mut self.store);
            let input = value.val(&mut roots.as_context_mut());
            let mut result = [Val::I32(0)];
            self.runtime
                .get_func(&mut roots, "class-value-is")
                .unwrap()
                .call_rooted(&mut roots, &[input], &mut result)?;
            let class = result[0].unwrap_i32() != 0;
            self.runtime
                .get_func(&mut roots, "closure-value-test")
                .unwrap()
                .call_rooted(&mut roots, &[input], &mut result)?;
            let function = !class && result[0].unwrap_i32() != 0;
            let descriptor = registry_lock(&state.meta_fn_class).clone().unwrap();
            let descriptor = Val::from(descriptor.to_rooted(&mut roots));
            self.runtime
                .get_func(&mut roots, "object-instance")
                .unwrap()
                .call_rooted(&mut roots, &[descriptor, input], &mut result)?;
            (function, result[0].unwrap_i32() != 0)
        };
        if !function && !wrapped {
            if let Some(existing) = self.existing_native_value(&state, value)? {
                return Ok(Transfer::Native(existing));
            }
            let sequences = registry_lock(&state.sequence_classes).clone();
            let classes = [
                (registry_lock(&state.var_class).clone().unwrap(), LiveClass::Var),
                (registry_lock(&state.unbound_class).clone().unwrap(), LiveClass::VarUnbound),
                (registry_lock(&state.namespace).as_ref().unwrap().namespace.clone(), LiveClass::Namespace),
                (sequences["Cons"].clone(), LiveClass::Cons),
                (sequences["LazySeq"].clone(), LiveClass::LazySeq),
            ];
            let live = {
                let mut roots = RootScope::new(&mut self.store);
                let input = value.val(&mut roots.as_context_mut());
                let test = self.runtime.get_func(&mut roots, "object-instance").unwrap();
                let mut found = None;
                for (descriptor, class) in classes {
                    let descriptor = Val::from(descriptor.to_rooted(&mut roots));
                    let mut result = [Val::I32(0)];
                    test.call_rooted(&mut roots, &[descriptor, input], &mut result)?;
                    if result[0].unwrap_i32() != 0 { found = Some(NativeKind::Nominal(class)); break; }
                }
                if found.is_none() {
                    let mut result = [Val::null_any_ref()];
                    self.runtime.get_func(&mut roots, "object-array-test").unwrap()
                        .call_rooted(&mut roots, &[input], &mut result)?;
                    if sentinel_tag(&mut roots.as_context_mut(), &result[0])? == Some(runtime_abi::TRUE as u32) {
                        found = Some(NativeKind::ObjectArray);
                    }
                }
                found
            };
            return match live {
                Some(kind) => self.retain_native_value(&state, value, kind),
                None => self.export_materialized_value(value),
            };
        }
        if let Some(existing) = self.existing_native_value(&state, value)? {
            return Ok(Transfer::Native(existing));
        }
        let metadata = if wrapped {
            let fields = self.data_fields(value)?;
            Some(self.export_materialized_value(&fields[1])?)
        } else {
            None
        };
        self.retain_native_value(&state, value, NativeKind::Function { metadata })
    }
    pub(crate) fn import_evaluation_constant(
        &mut self,
        owner: u64,
        index: u64,
    ) -> Result<SessionValue, SessionError> {
        if owner == self.identity {
            return self.native_constant_value(owner, index);
        }
        let allowance = self.operation_fuel_remaining()?;
        let (transfer, spent) = suspended::scope(self, || {
            suspended::with_host(owner, |source| {
                let before = source.operation_fuel_remaining()?;
                let limit =
                    source.cap_operation_fuel(allowance.min(source.options.fuel_per_operation))?;
                let transfer = source
                    .native_constant_value(owner, index)
                    .and_then(|value| source.export_value(&value));
                let spent = limit.saturating_sub(source.operation_fuel_remaining()?);
                source.settle_nested_fuel(before, spent)?;
                Ok::<_, SessionError>((transfer, spent))
            })
        })
        .ok_or_else(|| wasmtime::Error::msg("Native constant owner is not suspended"))??;
        self.settle_nested_fuel(allowance, spent)?;
        self.import_value(transfer?)
    }
    pub(crate) fn transport_expansion_constants(
        &mut self,
        mut form: Form,
        owner: u64,
    ) -> Result<Form, SessionError> {
        if owner == self.identity {
            return Ok(form);
        }
        let mut remapped: BTreeMap<(u64, u64), Kind> = BTreeMap::new();
        let mut work = vec![&mut form];
        while let Some(form) = work.pop() {
            self.charge_host_work(1)?;
            if let Kind::NativeConstant {
                owner: source,
                index,
            } = &form.kind
            {
                let key = (*source, *index);
                let kind = if let Some(previous) = remapped.get(&key) {
                    previous.clone()
                } else {
                    let value = self.native_constant_value(*source, *index)?;
                    let mode = registry_lock(&self.compiler)
                        .native_function_cells
                        .contains_key(
                            &CellIdentity::native_constant(self.phase, self.identity, *index)
                                .import_name(),
                        );
                    let transfer = self.export_value(&value)?;
                    let allowance = self.operation_fuel_remaining()?;
                    let (kind, spent) = suspended::scope(self, || {
                        suspended::with_host(owner, |target| {
                            let before = target.operation_fuel_remaining()?;
                            let limit = target.cap_operation_fuel(
                                allowance.min(target.options.fuel_per_operation),
                            )?;
                            let result = (|| {
                                let value = target.import_value(transfer)?;
                                let bridge = target.value_state()?.bridge(target)?;
                                let form = target.read_native_evaluation(&bridge, &value, 0..0)?;
                                let Kind::NativeConstant { index, .. } = &form.kind else {
                                    return Err(wasmtime::Error::msg(
                                        "Imported native constant lost its actual value category",
                                    )
                                    .into());
                                };
                                if mode {
                                    let id = CellIdentity::native_constant(
                                        target.phase,
                                        target.identity,
                                        *index,
                                    );
                                    let mut state = registry_lock(&target.compiler);
                                    let global = state.cells[&id];
                                    Arc::make_mut(&mut state.native_function_cells)
                                        .insert(id.import_name(), global);
                                }
                                Ok::<_, SessionError>(form.into_parts().2)
                            })();
                            let spent = limit.saturating_sub(target.operation_fuel_remaining()?);
                            target.settle_nested_fuel(before, spent)?;
                            Ok::<_, SessionError>((result, spent))
                        })
                    })
                    .ok_or_else(|| wasmtime::Error::msg("Expansion caller is not suspended"))??;
                    self.settle_nested_fuel(allowance, spent)?;
                    let kind = kind?;
                    remapped.insert(key, kind.clone());
                    kind
                };
                form.kind = kind;
            }
            work.extend(form.metadata.iter_mut());
            match &mut form.kind {
                Kind::List(items) | Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => {
                    work.extend(items.iter_mut())
                }
                Kind::Tagged { form, .. } | Kind::Discard(form) => work.push(form),
                Kind::Prefix { operator, target } => {
                    work.push(operator);
                    work.push(target);
                }
                _ => {}
            }
        }
        Ok(form)
    }
}
