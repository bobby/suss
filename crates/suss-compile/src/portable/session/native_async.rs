//! Native-profile source imports enqueue owned requests, never execute I/O or
//! source callbacks. Each Store installation owns fresh ABI2 closure handles.
use crate::portable_session::gc::*;
use super::*;
use std::collections::VecDeque;
use wasmtime::{Caller, HeapType};

const CAPACITY: usize = 64;
const MAX_ARITY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NativeRequestId {
    pub session_identity: u64,
    pub generation: u64,
}
/// Arguments that are not longs arrive as `None`.
type ScalarCallback = Arc<dyn Fn(u64, &[Option<i64>]) -> wasmtime::Result<i64> + Send + Sync>;

/// A scalar import refused its arguments before the call. Suss code can catch
/// it, as it can the packaged component's boundary error.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InvalidArguments(pub String);

fn throw_message(
    caller: &mut Caller<'_, ()>,
    runtime: Instance,
    message: &str,
) -> wasmtime::Result<()> {
    let units: Vec<_> = message.encode_utf16().collect();
    let mut value = [Val::null_any_ref()];
    let new = runtime.get_func(&mut *caller, "string-new").unwrap();
    new.call_rooted(&mut *caller, &[Val::I32(i32::try_from(units.len())?)], &mut value)?;
    let array = value[0].unwrap_anyref().unwrap().rooted_array(&mut *caller)?.unwrap();
    for (index, unit) in units.into_iter().enumerate() {
        array.set(&mut *caller, index as u32, Val::I32(i32::from(unit)))?;
    }
    let new = runtime.get_func(&mut *caller, "language-error-new").unwrap();
    let mut error = [Val::null_any_ref()];
    new.call_rooted(&mut *caller, &value, &mut error)?;
    let tag = runtime.get_tag(&mut *caller, "language-exception").unwrap();
    let ty = wasmtime::ExnType::new(caller.engine(), tag.ty(&*caller).ty().params())?;
    let allocator = wasmtime::ExnRefPre::new(&mut *caller, ty);
    let exception = wasmtime::ExnRef::new(&mut *caller, &allocator, &tag, &error)?;
    caller.as_context_mut().throw(exception)
}
struct Cancellation {
    requested: AtomicBool,
    hook: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
    attached: AtomicBool,
}
impl Cancellation {
    fn cancel(&self) {
        self.requested.store(true, Ordering::Release);
        let hook = registry_lock(&self.hook).take();
        if let Some(hook) = hook {
            hook();
        }
    }
}
/// Owned arguments and completion storage. Completion must use the originating
/// Session's resolve_future/reject_future; old identities are rejected on reset.
pub struct NativeRequest {
    pub id: NativeRequestId,
    pub args: Vec<SessionValue>,
    pub future: SessionValue,
    /// Cancellation observed when drained. Use is_cancelled for later changes.
    pub cancelled: bool,
    cancellation: Arc<Cancellation>,
}
impl NativeRequest {
    pub fn is_cancelled(&self) -> bool {
        self.cancellation.requested.load(Ordering::Acquire)
    }
    /// Attach nonblocking native teardown after the controller starts an I/O
    /// operation. An already-cancelled request invokes it immediately, once.
    pub fn set_cancel_hook(
        &self,
        hook: impl FnOnce() + Send + 'static,
    ) -> Result<(), SessionError> {
        if self.cancellation.attached.swap(true, Ordering::AcqRel) {
            return Err(
                wasmtime::Error::msg("Native request already has a cancellation hook").into(),
            );
        }
        let mut slot = registry_lock(&self.cancellation.hook);
        if slot.is_some() {
            return Err(
                wasmtime::Error::msg("Native request already has a cancellation hook").into(),
            );
        }
        if self.is_cancelled() {
            drop(slot);
            hook();
        } else {
            *slot = Some(Box::new(hook));
        }
        Ok(())
    }
}
struct QueueState {
    next: u64,
    requests: VecDeque<NativeRequest>,
}
/// A bounded queue shared across reinstalls. Draining performs no Wasm or I/O.
#[derive(Clone)]
pub struct NativeRequestQueue(Arc<Mutex<QueueState>>);
impl NativeRequestQueue {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(QueueState {
            next: 1,
            requests: VecDeque::new(),
        })))
    }
    pub fn drain(&self) -> Vec<NativeRequest> {
        let mut state = registry_lock(&self.0);
        state
            .requests
            .drain(..)
            .map(|mut request| {
                request.cancelled = request.is_cancelled();
                request
            })
            .collect()
    }
    pub fn pending(&self) -> usize {
        registry_lock(&self.0).requests.len()
    }
    fn discard(&self, identity: u64) {
        let mut state = registry_lock(&self.0);
        state.requests.retain(|request| {
            if request.id.session_identity == identity {
                request
                    .cancellation
                    .requested
                    .store(true, Ordering::Release);
                false
            } else {
                true
            }
        });
    }
}
#[derive(Clone)]
pub(super) struct FactoryProfile {
    symbol: suss_reader::Symbol,
    arity: usize,
    queue: NativeRequestQueue,
    scalar: Option<ScalarCallback>,
}
fn host_value(
    caller: &mut Caller<'_, ()>,
    value: Val,
    identity: u64,
    handles: &Arc<AtomicUsize>,
) -> wasmtime::Result<SessionValue> {
    let reference = value
        .anyref()
        .ok_or_else(|| wasmtime::Error::msg("Expected a reference Value"))?;
    let value = reference
        .map(|reference| reference.to_owned_rooted(&mut *caller))
        .transpose()?;
    handles.fetch_add(1, Ordering::Relaxed);
    Ok(SessionValue {
        thrown_at: None,
        identity,
        value,
        handles: handles.clone(),
    })
}

impl SessionHost<'_> {
    /// Install an explicit Runtime-only native-profile function with fixed arity.
    /// Filesystem source must be absent; errors and ambiguity never select native
    /// fallback. The returned controller survives reset with fresh Store roots.
    pub fn install_native_future_factory(
        &mut self,
        symbol: suss_reader::Symbol,
        arity: usize,
    ) -> Result<NativeRequestQueue, SessionError> {
        let profile = FactoryProfile {
            symbol,
            arity,
            scalar: None,
            queue: NativeRequestQueue::new(),
        };
        let queue = profile.queue.clone();
        self.install_native_profile(profile)?;
        Ok(queue)
    }
    /// Synchronous Runtime-only ABI. The generation identity separates
    /// provider instances across Store replacements. An interrupt trap from
    /// the callback ends the operation as an interrupt.
    pub fn install_scalar_import(&mut self, symbol:suss_reader::Symbol, arity:usize,
        call: impl Fn(u64, &[Option<i64>]) -> wasmtime::Result<i64> + Send + Sync + 'static
    ) -> Result<(),SessionError> {
        self.install_native_profile(FactoryProfile {
            symbol, arity, queue:NativeRequestQueue::new(), scalar:Some(Arc::new(call)),
        })
    }

    pub(super) fn install_native_profile(
        &mut self,
        profile: FactoryProfile,
    ) -> Result<(), SessionError> {
        if self.phase != Phase::Runtime {
            return Err(
                wasmtime::Error::msg("Native future factories require Runtime phase").into(),
            );
        }
        if profile.arity > MAX_ARITY {
            return Err(
                wasmtime::Error::msg("Native factory arity exceeds bounded profile").into(),
            );
        }
        let namespace =
            profile.symbol.namespace.as_deref().ok_or_else(|| {
                wasmtime::Error::msg("Native factory requires a qualified symbol")
            })?;
        if portable::resolve::locate_source_if_present(namespace, &self.options.source_paths, 0..0)
            .map_err(SessionError::Compile)?
            .is_some()
        {
            return Err(
                wasmtime::Error::msg("Native profile cannot replace filesystem source").into(),
            );
        }
        let own_namespace = registry_lock(&self.native_factories)
            .iter()
            .any(|p| p.symbol.namespace.as_deref() == Some(namespace));
        if !own_namespace
            && (registry_lock(&self.compiler).environment.has_namespace(self.phase, namespace) || namespace == "suss.async")
        {
            return Err(wasmtime::Error::msg(
                "Native profile cannot replace an existing namespace",
            )
            .into());
        }
        if registry_lock(&self.native_factories)
            .iter()
            .any(|p| p.symbol == profile.symbol)
        {
            return Err(wasmtime::Error::msg("Native factory is already installed").into());
        }
        if registry_lock(&self.compiler).environment
            .resolve(self.phase, &profile.symbol, 0..0)
            .is_ok()
        {
            return Err(
                wasmtime::Error::msg("Native factory target already has a source binding").into(),
            );
        }
        registry_lock(&self.native_factories)
            .try_reserve(1)
            .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        self.budget()?;
        let mut environment = registry_lock(&self.compiler).environment.clone();
        let cell_identity = environment
            .declare_cell(self.phase, namespace, &profile.symbol.name)
            .map_err(SessionError::Compile)?;
        let provided = ModuleIdentity::new(self.phase, namespace).map_err(SessionError::Compile)?;
        let closure_new = self
            .runtime
            .get_func(&mut self.store, "closure-new")
            .ok_or_else(|| wasmtime::Error::msg("Missing ABI2 closure constructor"))?;
        let parameter = closure_new.ty(&self.store).params().nth(1).unwrap();
        let HeapType::ConcreteFunc(invoke_type) = parameter.unwrap_ref().heap_type() else {
            return Err(wasmtime::Error::msg("Unexpected ABI2 invoke type").into());
        };
        let pending = self
            .scheduler
            .get_func(&mut self.store, "future-pending-new")
            .unwrap();
        let registry = self.pending_host_futures.clone();
        let queue = profile.queue.clone();
        let identity = self.identity;
        let handles = self.handles.clone();
        let arity = profile.arity;
        let scalar = profile.scalar.clone();
        let runtime = self.runtime;
        let factory = Func::try_new(
            &mut self.store,
            invoke_type.clone(),
            move |mut caller, params, results| {
                let array = params[1]
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut caller)?
                    .ok_or_else(|| {
                        wasmtime::Error::msg("Native factory requires ABI2 argument array")
                    })?;
                if array.len(&caller)? as usize != arity {
                    return Err(wasmtime::Error::msg("Native factory arity mismatch"));
                }
                if let Some(call) = &scalar {
                    let test = runtime.get_func(&mut caller, "long-test").unwrap();
                    let unbox = runtime.get_func(&mut caller, "long-unbox").unwrap();
                    let mut args = Vec::with_capacity(arity);
                    for i in 0..arity {
                        let value = array.rooted_get(&mut caller, i as u32)?;
                        let mut long = [Val::I32(0)];
                        test.call_rooted(&mut caller, &[value.clone()], &mut long)?;
                        if long[0].unwrap_i32() == 0 {
                            args.push(None);
                            continue;
                        }
                        let mut raw = [Val::I64(0)];
                        unbox.call_rooted(&mut caller, &[value], &mut raw)?;
                        args.push(Some(raw[0].unwrap_i64()));
                    }
                    let result = match call(identity, &args) {
                        Ok(result) => result,
                        Err(error) => match error.downcast_ref::<InvalidArguments>() {
                            Some(invalid) => return throw_message(&mut caller, runtime, &invalid.0),
                            None => return Err(error),
                        },
                    };
                    return runtime.get_func(&mut caller, "long-box").unwrap()
                        .call_rooted(&mut caller, &[Val::I64(result)], results);
                }
                // Reserve both publication containers before any Wasm call. Store
                // execution serializes producers; controllers only remove requests.
                {
                    let mut entries = registry_lock(&registry);
                    if entries.len() >= CAPACITY {
                        return Err(wasmtime::Error::msg("Native pending registry is full"));
                    }
                    entries
                        .try_reserve(1)
                        .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
                }
                let generation = {
                    let mut state = registry_lock(&queue.0);
                    if state.requests.len() >= CAPACITY {
                        return Err(wasmtime::Error::msg("Native request queue is full"));
                    }
                    state
                        .requests
                        .try_reserve(1)
                        .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
                    let generation = state.next;
                    state.next = generation.checked_add(1).ok_or_else(|| {
                        wasmtime::Error::msg("Native request generation exhausted")
                    })?;
                    generation
                };
                let mut args = Vec::new();
                args.try_reserve(arity)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
                for index in 0..arity {
                    let value = array.rooted_get(&mut caller, index as u32)?;
                    args.push(host_value(&mut caller, value, identity, &handles)?);
                }
                let mut result = [Val::null_any_ref()];
                pending.call_rooted(&mut caller, &[], &mut result)?;
                let future = host_value(&mut caller, result[0].clone(), identity, &handles)?;
                let cancellation = Arc::new(Cancellation {
                    requested: AtomicBool::new(false),
                    hook: Mutex::new(None),
                    attached: AtomicBool::new(false),
                });
                let signal = cancellation.clone();
                let entry = Arc::new(PendingHostFuture {
                    root: future.object()?.clone(),
                    cancel: Mutex::new(Some(Box::new(move || signal.cancel()))),
                });
                let request = NativeRequest {
                    id: NativeRequestId {
                        session_identity: identity,
                        generation,
                    },
                    args,
                    future,
                    cancelled: false,
                    cancellation,
                };
                // No Wasm, I/O, source callback or fallible action between these
                // native publications and returning the already-rooted GC value.
                registry_lock(&registry).push(entry);
                registry_lock(&queue.0).requests.push_back(request);
                results[0] = result[0].clone();
                Ok(())
            },
        )?;
        let mut scope = RootScope::new(&mut self.store);
        let nil = self.runtime.get_func(&mut scope, "nil").unwrap();
        let mut env = [Val::null_any_ref()];
        nil.call_rooted(&mut scope, &[], &mut env)?;
        let mut closure = [Val::null_any_ref()];
        closure_new.call_rooted(
            &mut scope,
            &[
                env[0].clone(),
                Val::FuncRef(Some(factory)),
                Val::I32(arity as i32),
                Val::I32(arity as i32),
            ],
            &mut closure,
        )?;
        // Initialize a private staged cell. No catalog, linker or profile
        // publication occurs until every fueled Wasm action has succeeded.
        let closure = closure[0].clone();
        let mut cell = [Val::null_any_ref()];
        self.runtime
            .get_func(&mut scope, "binding-unbound")
            .unwrap()
            .call_rooted(&mut scope, &[], &mut cell)?;
        let cell_type = cell[0]
            .unwrap_anyref()
            .unwrap()
            .rooted_struct(&mut scope)?
            .unwrap()
            .ty(&scope)?;
        let global = Global::new(
            &mut scope,
            GlobalType::new(
                ValType::Ref(RefType::new(false, cell_type.into())),
                Mutability::Const,
            ),
            cell[0].clone(),
        )?;
        let mut linker = registry_lock(&self.compiler).linker.clone();
        linker.define(
            &scope,
            cell_identity.import_module(),
            &cell_identity.import_name(),
            global,
        )?;
        self.runtime
            .get_func(&mut scope, "binding-set")
            .unwrap()
            .call_rooted(&mut scope, &[cell[0].clone(), closure], &mut [])?;
        drop(scope);
        {
            let mut code = registry_lock(&self.compiler);
            code.linker = linker;
            Arc::make_mut(&mut code.cells).insert(cell_identity, global);
            code.environment = environment;
            code.provided.insert(provided);
        }
        registry_lock(&self.native_factories).push(profile);
        Ok(())
    }
    /// Cancel producerless host requests only once source tasks and their
    /// cleanup have fully retired. No source callback is invoked by this sweep.
    pub fn request_cancel_pending_host_requests(&mut self) -> Result<(), SessionError> {
        if self.async_task_counts()? != (0, 0, 0)
            || self.pending_stream_operation_count()? != 0
        {
            return Err(SessionError::ResetPending);
        }
        self.budget()?;
        self.cancel_host_requests()
    }
    /// Use the compiled core entry point even if the public Vars were rebound.
    pub fn native_exception_info(
        &mut self,
        message: &SessionValue,
        data: &SessionValue,
    ) -> Result<SessionValue, SessionError> {
        self.check(message)?;
        self.check(data)?;
        self.budget()?;
        let core = registry_lock(&self.compiler).core;
        let mut scope = RootScope::new(&mut self.store);
        let constructor = core.get_func(&mut scope, "core-exception-info")
            .ok_or_else(|| wasmtime::Error::msg("Missing core ExceptionInfo export"))?;
        let args = [message, data].map(|arg|
            Val::from(arg.value.as_ref().map(|value| value.to_rooted(&mut scope))));
        call(&mut scope, self.runtime, constructor, &args, self.identity, &self.handles)
    }
    pub(super) fn sweep_native_requests(&self) {
        for profile in registry_lock(&self.native_factories).clone() {
            registry_lock(&profile.queue.0)
                .requests
                .retain(|request| !request.is_cancelled());
        }
    }
    pub(super) fn discard_native_requests(&self) {
        for profile in registry_lock(&self.native_factories).clone() {
            profile.queue.discard(self.identity);
        }
    }
}

// Cancel native producers and release registry/queued roots before Store field
// destruction. This performs no Wasm or source cleanup: reset uses retirement.
impl Drop for SessionHost<'_> {
    fn drop(&mut self) {
        if self.store.is_borrowed() { return; }
        if let Some(evaluation) = self.evaluation.take() { evaluation.clear(); }
        let requests = registry_lock(&self.pending_host_futures).clone();
        for request in requests {
            if let Some(hook) = request.take_cancel() {
                hook();
            }
        }
        self.discard_native_requests();
        registry_lock(&self.pending_host_futures).clear();
    }
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    use super::*;
    #[test]
    fn native_factory_installation_fuel_failures_leave_catalog_unchanged_and_retryable() {
        let mut failures = 0;
        let mut successes = 0;
        for fuel in (0..240).step_by(8).chain(std::iter::once(10_000)) {
            let mut session = Session::new().unwrap();
            let before = session.stats().binding_cells;
            session.options.fuel_per_operation = fuel;
            let symbol = suss_reader::Symbol::namespaced("native.factory", "read");
            let installed = session.install_native_future_factory(symbol.clone(), 0);
            session.options.fuel_per_operation = 1_000_000;
            let queue =
                match installed {
                    Ok(queue) => {
                        successes += 1;
                        queue
                    }
                    Err(_) => {
                        failures += 1;
                        assert_eq!(session.stats().binding_cells, before, "fuel={fuel}");
                        assert!(
                            !registry_lock(&session.compiler).environment
                                .has_namespace(Phase::Runtime, "native.factory")
                        );
                        assert!(registry_lock(&session.native_factories).is_empty());
                        assert!(!registry_lock(&session.compiler).provided.contains(
                            &ModuleIdentity::new(Phase::Runtime, "native.factory").unwrap()
                        ));
                        session.collect().unwrap();
                        session.install_native_future_factory(symbol, 0).unwrap()
                    }
                };
            session.eval("(native.factory/read)").unwrap();
            assert_eq!(queue.pending(), 1);
            session.reset().unwrap();
            assert_eq!(queue.pending(), 0);
        }
        assert!(failures > 0 && successes > 0);
    }
}

pub(super) fn recovery_candidates<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
) -> wasmtime::Result<Vec<OwnedRooted<AnyRef>>> {
    let mut result = [Val::null_any_ref()];
    runtime
        .get_func(&mut *scope, "async-scheduler-owner-snapshot")
        .unwrap()
        .call_rooted(&mut *scope, &[], &mut result)?;
    let array = result[0]
        .unwrap_anyref()
        .unwrap()
        .rooted_array(&mut *scope)?
        .unwrap();
    let mut candidates = Vec::new();
    for index in 0..array.len(&*scope)? {
        let value = array.rooted_get(&mut *scope, index)?;
        candidates.push(value.unwrap_anyref().unwrap().to_owned_rooted(&mut *scope)?);
    }
    Ok(candidates)
}
pub(super) fn recovered_owner<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
    candidates: &[OwnedRooted<AnyRef>],
) -> wasmtime::Result<Option<OwnedRooted<AnyRef>>> {
    let status = runtime.get_func(&mut *scope, "future-status").unwrap();
    let result = runtime.get_func(&mut *scope, "future-result").unwrap();
    let marker = runtime
        .get_func(&mut *scope, "async-runtime-trap-is")
        .unwrap();
    let mut owner = None;
    for candidate in candidates {
        let future = Val::from(candidate.to_rooted(&mut *scope));
        let mut state = [Val::I32(0)];
        status.call_rooted(&mut *scope, &[future.clone()], &mut state)?;
        if state[0].unwrap_i32() != 2 {
            continue;
        }
        let mut payload = [Val::null_any_ref()];
        result.call_rooted(&mut *scope, &[future], &mut payload)?;
        marker.call_rooted(&mut *scope, &payload, &mut state)?;
        if state[0].unwrap_i32() != 0 {
            if owner.is_some() {
                return Err(wasmtime::Error::msg("Ambiguous async recovery owner"));
            }
            owner = Some(candidate.clone());
        }
    }
    Ok(owner)
}
impl SessionHost<'_> {
    /// Evidence that the last turn failed an exact owner, retired its scheduler
    /// work and restored the caller without a pending exception. Cleared on entry.
    pub fn last_async_turn_recovered(&self) -> bool {
        registry_lock(&self.last_async_recovered_owner).is_some()
    }
    pub fn last_async_turn_recovered_owner(&self) -> Option<SessionValue> {
        registry_lock(&self.last_async_recovered_owner).as_ref().map(|owner| {
            self.handles.fetch_add(1, Ordering::Relaxed);
            SessionValue {
                thrown_at: None,
                identity: self.identity,
                value: Some(owner.clone()),
                handles: self.handles.clone(),
            }
        })
    }
    /// Exact private singleton identity. The marker cannot be constructed from
    /// an ordinary nominal shape; source may still transport an existing marker.
    pub fn is_async_runtime_trap(&mut self, payload: &SessionValue) -> Result<bool, SessionError> {
        self.check(payload)?;
        self.budget()?;
        let marker = self
            .scheduler
            .get_func(&mut self.store, "async-runtime-trap-is")
            .unwrap();
        self.inspect(payload, |mut store, value| {
            let mut result = [Val::I32(0)];
            marker.call_rooted(&mut store, &[value], &mut result)?;
            Ok(result[0].unwrap_i32() != 0)
        })
    }
}
