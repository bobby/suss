use crate::portable_session::gc::*;
use super::*;

impl SessionHost<'_> {
    /// Run at most one queued compiled continuation under the operation budget.
    /// A runtime trap is returned after finite scheduler recovery; source effects
    /// are never replayed by recovery and the original trap remains observable.
    pub fn run_async_turn(&mut self) -> Result<bool, SessionError> {
        *registry_lock(&self.last_async_recovered_owner) = None;
        self.budget()?;
        #[cfg(all(test, not(suss_generator)))]
        let recovery_interrupt = self.interrupt_handle();
        let runtime = self.runtime;
        let mut scope = RootScope::new(&mut self.store);
        let checkpoint = dynamic_checkpoint(&mut scope, runtime)?;
        let runner = self.scheduler
            .get_func(&mut scope, "async-scheduler-run-one")
            .ok_or_else(|| wasmtime::Error::msg("Missing async scheduler"))?;
        let mut result = [Val::I32(0)];
        let outcome = runner.call_rooted(&mut scope, &[], &mut result);
        let mut recovered_owner = None;
        let outcome = match outcome {
            Ok(()) => Ok(result[0].unwrap_i32() != 0),
            Err(error) => {
                let original =
                    execution_error(&mut scope, runtime, error, self.identity, &self.handles);
                let recovery = (|| -> wasmtime::Result<()> {
                    let fuel = scope.as_context_mut().get_fuel()?;
                    // Both attempts execute checked runtime retirement only,
                    // never the consumed source continuation or its effects.
                    scope.as_context_mut().set_fuel(u64::MAX)?;
                    // Capture only owners still Pending at the trapped boundary.
                    // Recovery can transition exactly its active owner to the
                    // private marker, excluding unrelated earlier failures.
                    let candidates = native_async::recovery_candidates(&mut scope, self.scheduler);
                    let recovery = (|| -> wasmtime::Result<()> {
                        let function = self.scheduler
                            .get_func(&mut scope, "async-scheduler-recover")
                            .ok_or_else(|| wasmtime::Error::msg("Missing async recovery"))?;
                        #[cfg(all(test, not(suss_generator)))]
                        tests::before_async_recovery(&recovery_interrupt);
                        let result = function.call_rooted(&mut scope, &[], &mut []);
                        #[cfg(all(test, not(suss_generator)))]
                        tests::observe_async_recovery(&result);
                        if matches!(&result, Err(error)
                            if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt))
                        {
                            scope.as_context_mut().take_pending_exception();
                            self.interrupt.store(false, Ordering::SeqCst);
                            scope.as_context_mut().set_epoch_deadline(1);
                            return function.call_rooted(&mut scope, &[], &mut []);
                        }
                        result
                    })();
                    if recovery.is_ok() {
                        if let Ok(candidates) = candidates {
                            recovered_owner =
                                native_async::recovered_owner(&mut scope, self.scheduler, &candidates)
                                    .ok()
                                    .flatten();
                        }
                    }
                    scope.as_context_mut().set_fuel(fuel)?;
                    recovery
                })();
                if recovery.is_err() {
                    recovered_owner = None;
                    // A secondary recovery exception must not poison the Store
                    // or replace the source turn's original execution error.
                    scope.as_context_mut().take_pending_exception();
                }
                Err(original)
            }
        };
        let restoration = restore_dynamic(&mut scope, runtime, &checkpoint);
        if restoration.is_ok() && !scope.as_context_mut().has_pending_exception() {
            *registry_lock(&self.last_async_recovered_owner) = recovered_owner;
        }
        let outcome = match outcome {
            Err(original) => Err(original),
            Ok(value) => restoration.map(|()| value),
        };
        drop(scope);
        let retirement = self.retire_host_futures();
        if retirement.is_err() {
            *registry_lock(&self.last_async_recovered_owner) = None;
        }
        match outcome {
            Err(original) => Err(original),
            Ok(value) => retirement.map(|()| value),
        }
    }
    /// Create rooted pending storage for a host operation. Completion only
    /// publishes its outcome; compiled waiters run on later scheduler turns.
    pub fn pending_future(&mut self) -> Result<SessionValue, SessionError> {
        self.pending_future_with_cancel(|| {})
    }
    /// Root a Runtime-phase native operation until terminal settlement or reset.
    /// Cancellation hooks must be nonblocking and must not execute Suss source.
    /// Reset invokes each hook at most once, including across reset retries.
    pub fn pending_future_with_cancel(
        &mut self,
        cancel: impl FnOnce() + Send + 'static,
    ) -> Result<SessionValue, SessionError> {
        if self.phase == Phase::Macro {
            return Err(wasmtime::Error::msg("Native futures require the Runtime phase").into());
        }
        self.budget()?;
        let mut scope = RootScope::new(&mut self.store);
        let function = self
            .scheduler
            .get_func(&mut scope, "future-pending-new")
            .ok_or_else(|| wasmtime::Error::msg("Missing pending future storage"))?;
        let future = call(
            &mut scope,
            self.runtime,
            function,
            &[],
            self.identity,
            &self.handles,
        )?;
        registry_lock(&self.pending_host_futures).push(Arc::new(PendingHostFuture {
            root: future.object()?.clone(),
            cancel: Mutex::new(Some(Box::new(cancel))),
        }));
        Ok(future)
    }
    pub fn resolve_future(
        &mut self,
        future: &SessionValue,
        value: &SessionValue,
    ) -> Result<bool, SessionError> {
        self.complete_host_future(future, value, "future-resolve")
    }
    pub fn reject_future(
        &mut self,
        future: &SessionValue,
        value: &SessionValue,
    ) -> Result<bool, SessionError> {
        self.complete_host_future(future, value, "future-reject")
    }
    pub(super) fn complete_host_future(
        &mut self,
        future: &SessionValue,
        value: &SessionValue,
        operation: &str,
    ) -> Result<bool, SessionError> {
        self.check(future)?;
        self.check(value)?;
        self.budget()?;
        let ownership = self
            .scheduler
            .get_func(&mut self.store, "async-future-task-owned")
            .ok_or_else(|| wasmtime::Error::msg("Missing future ownership guard"))?;
        let stream_ownership = self
            .scheduler
            .get_func(&mut self.store, "stream-operation-owned")
            .ok_or_else(|| wasmtime::Error::msg("Missing stream ownership guard"))?;
        let task_owned = self.inspect(future, |mut store, future| {
            let mut result = [Val::I32(0)];
            ownership.call_rooted(&mut store, &[future], &mut result)?;
            if result[0].unwrap_i32() != 0 {
                return Ok(true);
            }
            stream_ownership.call_rooted(&mut store, &[future], &mut result)?;
            Ok(result[0].unwrap_i32() != 0)
        })?;
        if task_owned {
            let mut scope = RootScope::new(&mut self.store);
            let nil = self
                .runtime
                .get_func(&mut scope, "nil")
                .ok_or_else(|| wasmtime::Error::msg("Missing runtime nil"))?;
            let payload = call(
                &mut scope,
                self.runtime,
                nil,
                &[],
                self.identity,
                &self.handles,
            )?;
            return Err(SessionError::Language(payload));
        }
        let function = self
            .scheduler
            .get_func(&mut self.store, operation)
            .ok_or_else(|| wasmtime::Error::msg("Missing future completion"))?;
        {
            // Calling native completion transfers the finished producer, even if
            // Wasm publication later traps. Consume its hook before publication;
            // a retry may publish storage, but must never cancel completed I/O.
            let mut scope = RootScope::new(&mut self.store);
            let target = future.object()?.to_rooted(&mut scope);
            let requests = registry_lock(&self.pending_host_futures).clone();
            for request in requests {
                let candidate = request.root.to_rooted(&mut scope);
                if wasmtime::Rooted::ref_eq(&scope, &target, &candidate)? {
                    request.take_cancel();
                    break;
                }
            }
        }
        let completed = self.inspect(future, |mut store, future| {
            let value = Val::from(value.rooted(&mut store));
            let mut result = [Val::I32(0)];
            function.call_rooted(&mut store, &[future, value], &mut result)?;
            Ok(result[0].unwrap_i32() != 0)
        })?;
        self.retire_host_futures()?;
        Ok(completed)
    }
    /// Request cooperative cancellation. Cleanup may suspend, so acceptance
    /// of the request does not imply that the future is terminal yet.
    pub fn cancel_future(&mut self, future: &SessionValue) -> Result<bool, SessionError> {
        self.check(future)?;
        self.budget()?;
        let function = self
            .scheduler
            .get_func(&mut self.store, "async-task-cancel")
            .ok_or_else(|| wasmtime::Error::msg("Missing async cancellation"))?;
        self.inspect(future, |mut store, value| {
            let mut result = [Val::I32(0)];
            function.call_rooted(&mut store, &[value], &mut result)?;
            Ok(result[0].unwrap_i32() != 0)
        })
    }
    pub fn collect(&mut self) -> Result<(), SessionError> {
        let _request = self.operation_budget_scope()?;
        self.retire_host_futures()?;
        self.store.gc(None).map_err(Into::into)
    }
    /// Create the replacement before discarding the old Store. No replay or retained
    /// fragment state crosses reset, and old/foreign handles are checked before use.
    pub fn reset(&mut self) -> Result<(), SessionError> {
        if self.store.is_borrowed() {
            return Err(wasmtime::Error::msg("A borrowed phase cannot reset its owner").into());
        }
        let replacement = self.replacement()?;
        self.retire_for_reset()?;
        self.discard_native_requests();
        *self = replacement;
        Ok(())
    }
    pub(super) fn retire_host_futures(&mut self) -> Result<(), SessionError> {
        if self.phase == Phase::Macro { return Ok(()); }
        self.budget()?;
        let status = self
            .scheduler
            .get_func(&mut self.store, "future-status")
            .ok_or_else(|| wasmtime::Error::msg("Missing future status"))?;
        let mut scope = RootScope::new(&mut self.store);
        let requests = registry_lock(&self.pending_host_futures).clone();
        for request in requests {
            let future = request.root.to_rooted(&mut scope);
            let mut result = [Val::I32(0)];
            status.call_rooted(&mut scope, &[Val::from(future)], &mut result)?;
            if result[0].unwrap_i32() != 0 {
                // Consume before invoking native teardown; no lock spans a hook
                // or Wasm call, and retry cannot replay a completed hook.
                if let Some(hook) = request.take_cancel() {
                    hook();
                }
                registry_lock(&self.pending_host_futures)
                    .retain(|candidate| !Arc::ptr_eq(candidate, &request));
            }
        }
        drop(scope);
        self.sweep_native_requests();
        Ok(())
    }
    pub(super) fn cancel_host_requests(&mut self) -> Result<(), SessionError> {
        self.retire_host_futures()?;
        let cancel = self
            .scheduler
            .get_func(&mut self.store, "future-cancel")
            .ok_or_else(|| wasmtime::Error::msg("Missing future cancellation"))?;
        let mut scope = RootScope::new(&mut self.store);
        let requests = registry_lock(&self.pending_host_futures).clone();
        for request in requests {
            // Consume before invocation: interrupted settlement cannot replay a
            // host cancellation hook on the next reset attempt.
            if let Some(hook) = request.take_cancel() {
                hook();
            }
            let future = request.root.to_rooted(&mut scope);
            cancel.call_rooted(&mut scope, &[Val::from(future)], &mut [Val::I32(0)])?;
        }
        drop(scope);
        self.retire_host_futures()
    }
}
