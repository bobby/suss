//! Authenticate destination capabilities before touching a foreign Store.
//! Only the destination constructs wrappers, and only for a live endpoint.
use crate::portable_session::gc::*;
use super::*;

pub(super) fn capability(
    mut store: StoreContextMut<'_, ()>,
    value: Val,
) -> wasmtime::Result<Option<Arc<ForeignValue>>> {
    let Some(reference) = value.anyref().flatten() else {
        return Ok(None);
    };
    let Some(object) = reference.rooted_struct(&mut store)? else {
        return Ok(None);
    };
    if object.ty(&store)?.fields().len() != 1 {
        return Ok(None);
    }
    let Val::ExternRef(Some(value)) = object.rooted_field(&mut store, 0)? else {
        return Ok(None);
    };
    Ok(value
        .to_unrooted(&store)?.data(store.as_context())?
        .and_then(|value| value.downcast_ref::<Arc<ForeignValue>>())
        .cloned())
}
impl SessionHost<'_> {
    pub(in super::super) fn install_native_identity(
        &mut self,
        state: &Arc<Evaluation>,
    ) -> Result<(), SessionError> {
        let signature = self
            .runtime
            .get_func(&mut self.store, "native-identical-test")
            .unwrap()
            .ty(&self.store);
        let state_ref = Arc::downgrade(state);
        let callback = Func::try_new(
            &mut self.store,
            signature,
            move |mut caller, arguments, results| {
                let state = state_ref
                    .upgrade()
                    .filter(|state| !state.retired.load(Ordering::SeqCst))
                    .ok_or_else(|| wasmtime::Error::msg("Native identity owner has retired"))?;
                let profile = registry_lock(&state.profile)
                    .clone()
                    .ok_or_else(|| wasmtime::Error::msg("No active native identity profile"))?;
                let mut view = profile.bind(caller.as_context_mut());
                view.charge_host_work(1).map_err(|error| match error {
                    SessionError::Trap(error) | SessionError::Host(error) => error,
                    error => wasmtime::Error::msg(error.to_string()),
                })?;
                let first = capability(view.store.as_context_mut(), arguments[0])?;
                results[0] = if matches!(arguments[1], Val::AnyRef(None)) {
                    // Private kind query; normal identity always supplies two caps.
                    Val::I32(first.map_or(0, |value| value.kind.tag()))
                } else {
                    let second = capability(view.store.as_context_mut(), arguments[1])?;
                    Val::I32(i32::from(
                        first.zip(second).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)),
                    ))
                };
                Ok(())
            },
        )?;
        self.runtime
            .get_func(&mut self.store, "native-identity-install")
            .unwrap()
            .call_rooted(&mut self.store, &[Val::FuncRef(Some(callback))], &mut [])?;
        Ok(())
    }
    pub(super) fn native_value_endpoint(
        &mut self,
        value: &SessionValue,
    ) -> Result<Option<Arc<ForeignValue>>, SessionError> {
        self.check(value)?;
        let runtime = self.runtime;
        let mut roots = RootScope::new(&mut self.store);
        let value = value.val(&mut roots.as_context_mut());
        let mut result = [Val::null_any_ref()];
        runtime
            .get_func(&mut roots, "native-identity-capability")
            .unwrap()
            .call_rooted(&mut roots, &[value], &mut result)?;
        capability(roots.as_context_mut(), result[0]).map_err(Into::into)
    }
    fn new_value_capability(
        &mut self,
        state: &Arc<Evaluation>,
        endpoint: &Arc<ForeignValue>,
    ) -> Result<OwnedRooted<AnyRef>, SessionError> {
        let ty = {
            let mut slot = registry_lock(&state.values.capability);
            if slot.is_none() {
                *slot = Some(StructType::new(
                    &self.engine,
                    [FieldType::new(
                        Mutability::Const,
                        StorageType::ValType(ValType::EXTERNREF),
                    )],
                )?);
            }
            slot.clone().unwrap()
        };
        let mut roots = RootScope::new(&mut self.store);
        let external = ExternRef::new(&mut roots, endpoint.clone())?;
        let allocator = StructRefPre::new(&mut roots, ty);
        let cap =
            StructRef::new(&mut roots, &allocator, &[Val::from(external)])?.to_anyref();
        Ok(cap.to_owned_rooted(&mut roots)?)
    }
    fn attach_value_capability(
        &mut self,
        value: &SessionValue,
        cap: &OwnedRooted<AnyRef>,
        uid: i64,
    ) -> Result<SessionValue, SessionError> {
        self.check(value)?;
        let runtime = self.runtime;
        let mut roots = RootScope::new(&mut self.store);
        let original = value
            .object()?
            .to_rooted(&mut roots)
            .rooted_struct(&mut roots)?
            .unwrap();
        let mut fields = original.rooted_fields(&mut roots)?;
        fields[2] = Val::from(cap.to_rooted(&mut roots));
        let mut number = [Val::null_any_ref()];
        runtime.get_func(&mut roots, "long-box").unwrap().call_rooted(
            &mut roots,
            &[Val::I64(uid)],
            &mut number,
        )?;
        fields[3] = number[0];
        let ty = original.ty(&roots)?;
        let allocator = StructRefPre::new(&mut roots, ty);
        let object = StructRef::new(&mut roots, &allocator, &fields)?;
        own(
            &mut roots,
            Val::from(object.to_anyref()),
            self.identity,
            &self.handles,
        )
    }
    pub(super) fn import_value(&mut self, transfer: Transfer) -> Result<SessionValue, SessionError> {
        let _operation = self.operation_budget_scope()?;
        self.import_value_ref(&transfer)
    }
    fn import_value_ref(&mut self, transfer: &Transfer) -> Result<SessionValue, SessionError> {
        self.charge_host_work(1)?;
        let Transfer::Native(endpoint) = transfer else {
            let Transfer::Data(form) = transfer else {
                unreachable!()
            };
            return self.value_state()?.bridge(self)?.quote_ref(self, form);
        };
        let source = endpoint.active_source("Source native value owner has retired")?;
        if endpoint.owner == self.identity {
            if !self
                .evaluation
                .as_ref()
                .is_some_and(|state| Arc::ptr_eq(state, &source))
            {
                return Err(SessionError::ForeignValue);
            }
            return self.root_value(&endpoint.root);
        }
        let state = self.value_state()?;
        if let Some(cached) = state.values.imported(endpoint) {
            return self.root_value(&cached);
        }
        let cap = self.new_value_capability(&state, endpoint)?;
        let value = match &endpoint.kind {
            NativeKind::Nominal(class) => {
                let constructor = self.original_core_function(class.name())?;
                let nil = self.data_scalar(&crate::portable::hir::Literal::Nil)?;
                let fields = vec![&nil; class.fields()];
                let object = self.data_construct(&constructor, &fields)?;
                let object = self.attach_value_capability(&object, &cap, endpoint.uid)?;
                let mut roots = RootScope::new(&mut self.store);
                let original = object
                    .object()?
                    .to_rooted(&mut roots)
                    .rooted_struct(&mut roots)?
                    .unwrap();
                let mut fields = original.rooted_fields(&mut roots)?;
                let mut empty = [Val::null_any_ref()];
                self.runtime
                    .get_func(&mut roots, "args-new")
                    .unwrap()
                    .call_rooted(&mut roots, &[Val::I32(0)], &mut empty)?;
                fields[1] = empty[0];
                let ty = original.ty(&roots)?;
                let allocator = StructRefPre::new(&mut roots, ty);
                let object = StructRef::new(&mut roots, &allocator, &fields)?;
                own(
                    &mut roots,
                    Val::from(object.to_anyref()),
                    self.identity,
                    &self.handles,
                )?
            }
            NativeKind::ObjectArray => {
                let kind = self.data_scalar(&crate::portable::hir::Literal::Long(6))?;
                let length = self.data_scalar(&crate::portable::hir::Literal::Long(0))?;
                let mut roots = RootScope::new(&mut self.store);
                let mut original = [Val::null_any_ref()];
                let kind = kind.val(&mut roots.as_context_mut());
                let length = length.val(&mut roots.as_context_mut());
                self.runtime
                    .get_func(&mut roots, "packed-array-new")
                    .unwrap()
                    .call_rooted(&mut roots, &[kind, length], &mut original)?;
                let original = original[0]
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut roots)?
                    .unwrap();
                let mut uid = [Val::null_any_ref()];
                self.runtime
                    .get_func(&mut roots, "long-box")
                    .unwrap()
                    .call_rooted(&mut roots, &[Val::I64(endpoint.uid)], &mut uid)?;
                let ty = original.ty(&roots)?;
                let allocator = StructRefPre::new(&mut roots, ty);
                let capability = Val::from(cap.to_rooted(&mut roots));
                let object = StructRef::new(&mut roots, &allocator, &[capability, uid[0]])?;
                own(
                    &mut roots,
                    Val::from(object.to_anyref()),
                    self.identity,
                    &self.handles,
                )?
            }
            NativeKind::Materialized { form, constants } => {
                let mut values = BTreeMap::new();
                for (index, transfer) in constants {
                    self.charge_host_work(1)?;
                    let value = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
                        self.import_value_ref(transfer)
                    })?;
                    values.insert(*index, value);
                }
                let value =
                    state
                        .bridge(self)?
                        .quote_transport_ref(self, form, endpoint.owner, &values)?;
                self.attach_value_capability(&value, &cap, endpoint.uid)?
            }
            NativeKind::Function { metadata } => {
                let constructor = self
                    .runtime
                    .get_func(&mut self.store, "closure-new")
                    .unwrap();
                let invoke = self.value_invoke(&state, constructor)?;
                let value = {
                    let mut roots = RootScope::new(&mut self.store);
                    let env = Val::from(cap.to_rooted(&mut roots));
                    let value = call(
                        &mut roots,
                        self.runtime,
                        constructor,
                        &[env, Val::FuncRef(Some(invoke)), Val::I32(0), Val::I32(-1)],
                        self.identity,
                        &self.handles,
                    )?;
                    let object = value
                        .object()?
                        .to_rooted(&mut roots)
                        .rooted_struct(&mut roots)?
                        .unwrap();
                    let mut uid = [Val::null_any_ref()];
                    self.runtime
                        .get_func(&mut roots, "long-box")
                        .unwrap()
                        .call_rooted(&mut roots, &[Val::I64(endpoint.uid)], &mut uid)?;
                    object.set_field(&mut roots, runtime_abi::CLOSURE_UID as usize, uid[0])?;
                    value
                };
                if let Some(metadata) = metadata {
                    let metadata = self.import_value_ref(metadata)?;
                    let constructor = self.original_core_function("MetaFn")?;
                    let wrapped = self.data_construct(&constructor, &[&value, &metadata])?;
                    self.attach_value_capability(&wrapped, &cap, endpoint.uid)?
                } else {
                    value
                }
            }
        };
        state.values.remember_import(endpoint, &value)?;
        Ok(value)
    }
}
