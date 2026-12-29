use crate::portable_session::gc::*;
use super::*;

impl SessionHost<'_> {
    /// Build a language array, an object array (#425), from already rooted
    /// values, preserving element identities.
    pub(crate) fn data_array(
        &mut self,
        values: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.data_array_of(values, "object-array-new")
    }
    /// An object array (#378) of already rooted values, as vectors hold.
    pub(crate) fn data_object_array(
        &mut self,
        values: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.data_array_of(values, "object-array-new")
    }
    pub(super) fn data_array_of(
        &mut self,
        values: &[&SessionValue],
        constructor: &str,
    ) -> Result<SessionValue, SessionError> {
        let length = i32::try_from(values.len()).map_err(|_| {
            SessionError::Host(wasmtime::Error::msg(
                "Compiler data array exceeds runtime length",
            ))
        })?;
        self.budget()?;
        self.check_data_input_owners(values)?;
        let interrupt = self.host_work_interrupt();
        let mut scope = RootScope::new(&mut self.store);
        let mut result = [Val::null_any_ref()];
        self.runtime
            .get_func(&mut scope, "args-new")
            .expect("shared runtime argument constructor")
            .call_rooted(&mut scope, &[Val::I32(length)], &mut result)?;
        let array = result[0]
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut scope)?
            .expect("runtime argument array");
        for (index, value) in values.iter().enumerate() {
            Self::consume_host_work(scope.as_context_mut(), 1, &interrupt)?;
            let value = Val::from(value.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            array.set(&mut scope, index as u32, value)?;
        }
        let function = self
            .runtime
            .get_func(&mut scope, constructor)
            .expect("shared runtime array constructor");
        call(
            &mut scope,
            self.runtime,
            function,
            &result,
            self.identity,
            &self.handles,
        )
    }
    /// Follow the compiler's `new` path using a captured canonical class value.
    pub(crate) fn data_construct(
        &mut self,
        class: &SessionValue,
        arguments: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.check(class)?;
        self.budget()?;
        self.check_data_input_owners(arguments)?;
        let (_, plan) = self.data_constructor_plan(class)?;
        self.data_construct_from_plan(&plan, arguments)
    }
    /// The interned keyword equal to `keyword`, as guest construction
    /// interns them (#361), so host-built keywords are identical to literals.
    pub(crate) fn data_keyword_intern(&mut self, keyword: &SessionValue) -> Result<SessionValue, SessionError> {
        self.check(keyword)?;
        let mut scope = RootScope::new(&mut self.store);
        let function = self
            .runtime
            .get_func(&mut scope, "keyword-intern")
            .expect("shared runtime keyword interning");
        let value = Val::from(keyword.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        call(&mut scope, self.runtime, function, &[value], self.identity, &self.handles)
    }
    pub(super) fn data_constructor_plan(
        &mut self,
        class: &SessionValue,
    ) -> Result<(SessionValue, SessionValue), SessionError> {
        {
            let mut scope = RootScope::new(&mut self.store);
            let function = self
                .runtime
                .get_func(&mut scope, "constructor-descriptor")
                .expect("shared runtime class descriptor");
            let value = Val::from(class.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            let descriptor = call(
                &mut scope,
                self.runtime,
                function,
                &[value],
                self.identity,
                &self.handles,
            )?;
            let function = self
                .runtime
                .get_func(&mut scope, "source-constructor-plan")
                .expect("shared runtime constructor preflight");
            let value = Val::from(descriptor.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            let plan = call(
                &mut scope,
                self.runtime,
                function,
                &[value],
                self.identity,
                &self.handles,
            )?;
            Ok((descriptor, plan))
        }
    }
    pub(super) fn data_construct_from_plan(
        &mut self,
        plan: &SessionValue,
        arguments: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        let length = i32::try_from(arguments.len()).map_err(|_| {
            SessionError::Host(wasmtime::Error::msg("Too many invocation arguments"))
        })?;
        let interrupt = self.host_work_interrupt();
        let mut scope = RootScope::new(&mut self.store);
        let mut values = [Val::null_any_ref()];
        self.runtime
            .get_func(&mut scope, "args-new")
            .unwrap()
            .call_rooted(&mut scope, &[Val::I32(length)], &mut values)?;
        let array = values[0]
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut scope)?
            .unwrap();
        for (index, value) in arguments.iter().enumerate() {
            Self::consume_host_work(scope.as_context_mut(), 1, &interrupt)?;
            let value = Val::from(value.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            array.set(&mut scope, index as u32, value)?;
        }
        let function = self
            .runtime
            .get_func(&mut scope, "source-construct-from-plan")
            .expect("shared runtime constructor plan invocation");
        let plan = Val::from(plan.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        call(
            &mut scope,
            self.runtime,
            function,
            &[plan, values[0].clone()],
            self.identity,
            &self.handles,
        )
    }
    pub(crate) fn data_descriptor(
        &mut self,
        value: &SessionValue,
        class: bool,
    ) -> Result<SessionValue, SessionError> {
        self.check(value)?;
        let mut scope = RootScope::new(&mut self.store);
        let value = value.object()?.to_rooted(&mut scope);
        if class {
            let function = self
                .runtime
                .get_func(&mut scope, "constructor-descriptor")
                .expect("shared runtime class descriptor");
            call(
                &mut scope,
                self.runtime,
                function,
                &[Val::from(value)],
                self.identity,
                &self.handles,
            )
        } else {
            let object = value.rooted_struct(&mut scope)?.expect("canonical compiler object");
            let descriptor = object.rooted_field(&mut scope, 0)?;
            own(&mut scope, descriptor, self.identity, &self.handles)
        }
    }
    /// Retain the field values of an already checked canonical compiler object.
    pub(crate) fn data_fields(
        &mut self,
        value: &SessionValue,
    ) -> Result<Vec<SessionValue>, SessionError> {
        self.check(value)?;
        if let Some(fields) = self.native_live_fields(value)? { return Ok(fields); }
        let mut scope = RootScope::new(&mut self.store);
        let value = value.object()?.to_rooted(&mut scope);
        let object = value.rooted_struct(&mut scope)?.ok_or_else(|| {
            SessionError::Host(wasmtime::Error::msg("Compiler data needs object storage"))
        })?;
        let storage = object
            .rooted_field(&mut scope, 1)?
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut scope)?
            .ok_or_else(|| {
                SessionError::Host(wasmtime::Error::msg("Compiler data needs field storage"))
            })?;
        let fields = storage.rooted_elements(&mut scope)?;
        fields
            .into_iter()
            .map(|field| own(&mut scope, field, self.identity, &self.handles))
            .collect()
    }
    pub fn invoke(
        &mut self,
        function: &SessionValue,
        arguments: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        self.invoke_with_export(function, arguments, "invoke")
    }
    /// Native transported functions include canonical metadata wrappers. Use
    /// the ordinary language IFn spread path rather than the closure-only ABI.
    pub(crate) fn invoke_callable(&mut self, function: &SessionValue, arguments: &[&SessionValue]) -> Result<SessionValue, SessionError> {
        self.invoke_with_export(function, arguments, "call-spread")
    }
    pub(super) fn invoke_with_export(&mut self, function: &SessionValue, arguments: &[&SessionValue], export: &str) -> Result<SessionValue, SessionError> {
        self.check(function)?;
        let length = i32::try_from(arguments.len()).map_err(|_| {
            SessionError::Host(wasmtime::Error::msg("Too many invocation arguments"))
        })?;
        self.budget()?;
        self.check_data_input_owners(arguments)?;
        let interrupt = self.host_work_interrupt();
        let mut scope = RootScope::new(&mut self.store);
        let mut result = [Val::null_any_ref()];
        self.runtime
            .get_func(&mut scope, "args-new")
            .unwrap()
            .call_rooted(&mut scope, &[Val::I32(length)], &mut result)?;
        let array = result[0]
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut scope)?
            .unwrap();
        for (index, value) in arguments.iter().enumerate() {
            Self::consume_host_work(scope.as_context_mut(), 1, &interrupt)?;
            let value = Val::from(value.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            array.set(&mut scope, index as u32, value)?;
        }
        let function = Val::from(function.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        let invoke = self.runtime.get_func(&mut scope, export).unwrap();
        call(
            &mut scope,
            self.runtime,
            invoke,
            &[function, result[0].clone()],
            self.identity,
            &self.handles,
        )
    }
}
