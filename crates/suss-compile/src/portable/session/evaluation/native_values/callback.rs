//! Borrow or lease the owning Store for the duration of a callback.
//! The destination owns a shared trampoline, never a captured source root.
use super::*;

impl SessionHost<'_> {
    pub(super) fn value_invoke(
        &mut self,
        state: &Arc<Evaluation>,
        constructor: Func,
    ) -> Result<Func, SessionError> {
        if let Some(invoke) = *registry_lock(&state.values.invoke) {
            return Ok(invoke);
        }
        let parameter = constructor.ty(&self.store).params().nth(1).unwrap();
        let wasmtime::HeapType::ConcreteFunc(signature) = parameter.unwrap_ref().heap_type() else {
            unreachable!()
        };
        let state_ref = Arc::downgrade(state);
        let invoke = Func::try_new(
            &mut self.store,
            signature.clone(),
            move |mut caller, arguments, results| {
                let state = state_ref
                    .upgrade()
                    .filter(|state| !state.retired.load(Ordering::SeqCst))
                    .ok_or_else(|| wasmtime::Error::msg("Native value owner has retired"))?;
                let endpoint = capability(caller.as_context_mut(), arguments[0])?
                    .ok_or_else(|| wasmtime::Error::msg("Invalid native invocation capability"))?;
                let profile = registry_lock(&state.profile)
                    .clone()
                    .ok_or_else(|| wasmtime::Error::msg("No active native value profile"))?;
                let mut view = profile.bind(caller.as_context_mut());
                let _values = view.native_values_scope();
                let result = view.invoke_foreign(&endpoint, arguments[1]);
                match result {
                    Ok(value) => {
                        results[0] = value.val(&mut view.store.as_context_mut());
                        Ok(())
                    }
                    Err(SessionError::Trap(error)) => Err(error),
                    Err(error) => view.throw_evaluation_error(error),
                }
            },
        )?;
        *registry_lock(&state.values.invoke) = Some(invoke);
        Ok(invoke)
    }
    fn invoke_foreign(
        &mut self,
        endpoint: &Arc<ForeignValue>,
        arguments: Val,
    ) -> Result<SessionValue, SessionError> {
        if !matches!(&endpoint.kind, NativeKind::Function { .. }) {
            return Err(wasmtime::Error::msg("Native value is not callable").into());
        }
        self.charge_host_work(1)?;
        let values = {
            let mut roots = RootScope::new(&mut self.store);
            let array = arguments
                .unwrap_anyref()
                .unwrap()
                .as_array(&roots)?
                .ok_or_else(|| wasmtime::Error::msg("Invalid native invocation arguments"))?;
            let count = array.len(&roots)?;
            SessionHost::consume_host_work(
                roots.as_context_mut(),
                u64::from(count) + 1,
                &self.interrupt,
            )?;
            let mut values = Vec::with_capacity(count as usize);
            for index in 0..count {
                let value = array.get(&mut roots, index)?;
                values.push(own(&mut roots, value, self.identity, &self.handles)?);
            }
            values
        };
        self.call_foreign(endpoint, values.iter(), None)?.ok_or(SessionError::ForeignValue)
    }

    /// The expander has authenticated this imported function against the
    /// defining macro root. Construct its full &env in the owning Store.
    pub(crate) fn invoke_catalog_macro(
        &mut self,
        function: &SessionValue,
        arguments: &[&SessionValue],
        context: crate::portable::ExpansionContext<'_>,
        inspecting: bool,
    ) -> Result<Option<SessionValue>, SessionError> {
        let endpoint = self.native_value_endpoint(function)?.ok_or(SessionError::ForeignValue)?;
        if !matches!(endpoint.kind, NativeKind::Function { .. }) {
            return Err(SessionError::ForeignValue);
        }
        self.charge_host_work(arguments.len() as u64 + 3)?;
        let _values = self.native_values_scope();
        self.call_foreign(&endpoint, arguments.iter().copied(), Some((context, inspecting)))
    }

    fn call_foreign<'a>(
        &mut self,
        endpoint: &ForeignValue,
        values: impl ExactSizeIterator<Item = &'a SessionValue>,
        catalog: Option<(crate::portable::ExpansionContext<'_>, bool)>,
    ) -> Result<Option<SessionValue>, SessionError> {
        let mut arguments = Vec::with_capacity(values.len());
        for value in values {
            arguments.push(self.export_value(value)?);
        }
        let namespace = self.export_function_namespace()?;
        let result = endpoint.with_source(self, |source, function| {
            let mut values = Vec::with_capacity(arguments.len() + usize::from(catalog.is_some()));
            for argument in arguments {
                values.push(source.import_value(argument)?);
            }
            let inspecting = matches!(&catalog, Some((_, true)));
            if let Some((context, _)) = catalog {
                let bridge = endpoint.active_source("Native macro owner has retired")?.bridge(source)?;
                let mut graph = crate::portable_macro_graph::AnalysisGraph::new(&bridge, source);
                values.insert(1, graph.expansion_with_compiler_catalog(context)?);
            }
            let checkpoint = source.enter_function_namespace(namespace)?;
            let result = source.invoke_callable(function, &values.iter().collect::<Vec<_>>());
            let restoration = source.leave_compilation_namespace(&checkpoint);
            // Inspect before with_source transfers a thrown payload into the caller.
            let result = crate::portable::expansion::transformer_result(result, inspecting)?;
            restoration?;
            result.map(|value| source.export_value(&value)).transpose()
        })?;
        result.map(|value| self.import_value(value)).transpose()
    }
    pub(in super::super) fn construct_foreign_function(
        &mut self,
        value: &SessionValue,
    ) -> Result<Option<SessionValue>, SessionError> {
        let Some(endpoint) = self.native_value_endpoint(value)? else {
            return Ok(None);
        };
        if !matches!(&endpoint.kind, NativeKind::Function { .. }) {
            return Ok(None);
        }
        let constructed = endpoint.with_source(self, |source, function| {
            let value = source.materialize_native_function(function)?;
            source.export_value(&value)
        })?;
        self.import_value(constructed).map(Some)
    }
}

impl ForeignValue {
    pub(super) fn with_source<T>(
        &self,
        caller: &mut SessionHost<'_>,
        operation: impl FnOnce(&mut SessionHost<'_>, &SessionValue) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let state = self.active_source("Native value source has retired")?;
        let context = caller.evaluation_math_context()?;
        let allowance = caller.operation_fuel_remaining()?;
        let interrupt = caller.host_work_interrupt();
        let mut context = Some(context);
        let mut operation = Some(operation);
        let mut run = |source: &mut SessionHost<'_>| {
            if source.identity != self.owner
                || !source
                    .evaluation
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &state))
            {
                return Err(SessionError::ForeignValue);
            }
            let function = source.root_value(&self.root)?;
            let result = operation.take().unwrap()(source, &function);
            result.map_err(|error| match error {
                SessionError::Language(ref value) => match state
                    .bridge(source)
                    .and_then(|bridge| bridge.transfer_exception(source, value))
                {
                    Ok(payload) => SessionError::Host(wasmtime::Error::new(payload)),
                    Err(SessionError::Language(_)) => SessionError::Host(wasmtime::Error::msg(
                        "Cannot transfer native callback exception payload",
                    )),
                    Err(error) => error,
                },
                error => error,
            })
        };
        let (result, spent) = suspended::scope(caller, || {
            if let Some(result) = suspended::with_host(self.owner, |source| {
                let _budget = source.operation_budget_scope()?;
                let _relay = crate::portable_macros::InterruptRelay::start(
                    interrupt.clone(),
                    source.interrupt_handle(),
                )?;
                let before = source.operation_fuel_remaining()?;
                let limit =
                    source.cap_operation_fuel(allowance.min(source.options.fuel_per_operation))?;
                let bridge = source.value_state()?.bridge(source)?;
                let result =
                    match source.enter_evaluation_math_context(context.take().unwrap(), &bridge) {
                        Ok(checkpoint) => {
                            let result = run(source);
                            let restoration = source.leave_evaluation_math_context(&checkpoint);
                            match result {
                                Err(error) => Err(error),
                                Ok(value) => restoration.map(|()| value),
                            }
                        }
                        Err(error) => Err(error),
                    };
                let spent = limit.saturating_sub(source.operation_fuel_remaining()?);
                source.settle_nested_fuel(before, spent)?;
                Ok::<_, SessionError>((result, spent))
            }) {
                return result;
            }
            self.service
                .as_ref()
                .ok_or_else(|| wasmtime::Error::msg("Native value source is not active"))?
                .with_value_request(allowance, context.take().unwrap(), interrupt, run)
        })?;
        caller.settle_nested_fuel(allowance, spent)?;
        result
    }
}
