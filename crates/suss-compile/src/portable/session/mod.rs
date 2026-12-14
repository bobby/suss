//! Persistent native execution of portable fragments and source module plans.
//! No source history is replayed. The native command REPL uses this host.
mod lifecycle;
mod execution;
mod modules;
mod values;
pub mod analyze;
pub mod expression;
pub(crate) mod module_cache;
pub mod project;
pub mod repl;
use crate::{
    portable::{
        self, Diagnostic, PreparedFragment,
        modules::{ModuleDiagnostic, ModuleIdentity, PreparedModule},
        resolve::{Environment, Global as CellIdentity, Phase},
    },
    runtime_abi,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};
use wasmtime::{
    AnyRef, AsContextMut, Config, Engine, Func, Global, GlobalType, Instance, Linker, Memory,
    Mutability, OwnedRooted, RefType, RootScope, Store, StoreContextMut, Tag, UpdateDeadline, Val,
    ValType,
};

mod frontend;
pub use frontend::{AsyncDispatch, FutureState, FutureStatus};
mod native_async;
pub use native_async::{NativeRequest, NativeRequestId, NativeRequestQueue};
mod observation;
mod installation;
mod compiler_state;
use compiler_state::{CompilerState, SharedCompiler};
mod store_access;
mod reentry;
pub(crate) mod suspended;
mod evaluation;
pub(crate) use evaluation::EvaluationMathContext;
pub(crate) use reentry::ReentryProfile;
#[cfg(test)]
mod random_tests;

fn input_error(error: portable::modules::InputDiagnostic) -> SessionError {
    match error {
        portable::modules::InputDiagnostic::Compile(error) => SessionError::Compile(error),
        portable::modules::InputDiagnostic::Dependency(error) => SessionError::Module(error),
    }
}

#[derive(Clone, Debug)]
pub struct SessionOptions {
    pub source_paths: Vec<PathBuf>,
    /// One budget for the whole input/load/invocation, including dependencies.
    pub fuel_per_operation: u64,
}
impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            source_paths: vec![PathBuf::from("src")],
            fuel_per_operation: portable::DEFAULT_OPERATION_FUEL,
        }
    }
}

/// Interrupts one session's running operation from any thread (design section 7:
/// explicit cancellation). A request made while the session is idle is discarded
/// when its next operation starts; the handle stays valid across `reset`.
/// Requires an engine with epoch interruption, as the shared session engine has.
#[derive(Clone)]
pub struct InterruptHandle {
    engine: Engine,
    requested: Arc<AtomicBool>,
}
impl InterruptHandle {
    pub(crate) fn has_suspended_parent(&self, parent: &Arc<AtomicBool>) -> bool {
        suspended::observes_interrupt(parent, &self.engine)
    }

    /// Withdraw a request no guest code has consumed yet (#410): a SIGINT
    /// received while the REPL waits for input is that input's interrupt,
    /// not the next guest turn's.
    pub fn clear(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }
    pub fn interrupt(&self) {
        self.requested.store(true, Ordering::SeqCst);
        // Every Store on this engine checks its own request at the next epoch;
        // only the requesting session traps.
        self.engine.increment_epoch();
    }
}
/// Trap for this session or its synchronous suspended ancestors. Consume only
/// this session's request; ancestors consume theirs during their own unwind.
fn install_interrupt(store: &mut Store<()>, requested: &Arc<AtomicBool>) {
    let requested = requested.clone();
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |_| {
        if requested.swap(false, Ordering::SeqCst) || suspended::interrupt_requested() {
            Err(wasmtime::Trap::Interrupt.into())
        } else {
            Ok(UpdateDeadline::Continue(1))
        }
    });
}

#[derive(Debug)]
pub enum SessionError {
    Compile(Diagnostic),
    Module(ModuleDiagnostic),
    Language(SessionValue),
    Trap(wasmtime::Error),
    Host(wasmtime::Error),
    ForeignValue,
    /// Reset requested cancellation but bounded cleanup has not retired yet.
    ResetPending,
}
impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(error) => write!(f, "{error}"),
            Self::Module(error) => write!(f, "{error}"),
            Self::Language(_) => f.write_str("Uncaught language exception"),
            Self::Trap(_) if self.is_interrupt() => f.write_str("Interrupted"),
            Self::Trap(error) => write!(f, "Runtime trap: {error:#}"),
            Self::Host(error) => write!(f, "Host error: {error}"),
            Self::ForeignValue => {
                f.write_str("Value belongs to another session or a previous reset")
            }
            Self::ResetPending => {
                f.write_str("Reset pending: complete outstanding cleanup and retry")
            }
        }
    }
}
impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Compile(error) => Some(error),
            Self::Module(error) => Some(error),
            Self::Trap(error) | Self::Host(error) => Some(error.as_ref()),
            Self::Language(_) | Self::ForeignValue | Self::ResetPending => None,
        }
    }
}
impl SessionError {
    /// The operation was stopped through its session's `InterruptHandle`.
    pub fn is_interrupt(&self) -> bool {
        matches!(self, Self::Trap(error)
            if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt))
    }
}
impl From<wasmtime::Error> for SessionError {
    fn from(error: wasmtime::Error) -> Self {
        if error.is::<wasmtime::Trap>() {
            Self::Trap(error)
        } else {
            Self::Host(error)
        }
    }
}

/// An owned GC root. Drop releases the root; reset invalidates its session identity.
#[derive(Debug)]
pub struct SessionValue {
    identity: u64,
    /// `None` is nil, which ABI v3 represents as a null reference.
    value: Option<OwnedRooted<AnyRef>>,
    handles: Arc<AtomicUsize>,
}
impl SessionValue {
    pub(crate) fn rooted(
        &self,
        store: &mut wasmtime::StoreContextMut<'_, ()>,
    ) -> Option<wasmtime::Rooted<AnyRef>> {
        self.value.as_ref().map(|value| value.to_rooted(store))
    }
    /// The referenced object; nil has none.
    pub(crate) fn object(&self) -> wasmtime::Result<&OwnedRooted<AnyRef>> {
        self.value
            .as_ref()
            .ok_or_else(|| wasmtime::Error::msg("Expected a non-nil reference"))
    }
    /// The value as a Wasm argument; nil is a null reference.
    pub(crate) fn val(&self, store: &mut wasmtime::StoreContextMut<'_, ()>) -> Val {
        Val::AnyRef(self.rooted(store))
    }
}
/// A compiler-owned object root, distinct from a caller-owned value handle.
/// The actual Store identity is retained so stale/cross-Store use remains an
/// ordinary ownership error before a Wasmtime root is opened.
#[derive(Clone)]
pub(crate) struct CompilerRoot {
    identity: u64,
    value: OwnedRooted<AnyRef>,
}
impl CompilerRoot {
    pub(crate) fn capture(value: &SessionValue) -> Result<Self, SessionError> {
        Ok(Self { identity: value.identity, value: value.object()?.clone() })
    }
    pub(crate) fn check(&self, session: &SessionHost<'_>) -> Result<(), SessionError> {
        if self.identity != session.identity { return Err(SessionError::ForeignValue); }
        Ok(())
    }
    pub(crate) fn value(&self, session: &mut SessionHost<'_>) -> Result<SessionValue, SessionError> {
        self.check(session)?;
        session.root_value(&self.value)
    }
    pub(crate) fn rooted(&self, store: &mut StoreContextMut<'_, ()>) -> Option<wasmtime::Rooted<AnyRef>> {
        Some(self.value.to_rooted(store))
    }
    pub(crate) fn val(&self, store: &mut StoreContextMut<'_, ()>) -> Val { Val::AnyRef(self.rooted(store)) }
}
impl Clone for SessionValue {
    fn clone(&self) -> Self {
        self.handles.fetch_add(1, Ordering::Relaxed);
        Self {
            identity: self.identity,
            value: self.value.clone(),
            handles: self.handles.clone(),
        }
    }
}
impl Drop for SessionValue {
    fn drop(&mut self) {
        self.handles.fetch_sub(1, Ordering::Relaxed);
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionStats {
    pub resident_fragments: usize,
    /// Input sizes of the shared runtime and its core binding initializer,
    /// separate from subsequently installed fragments; not native JIT memory.
    pub base_runtime_artifact_bytes: usize,
    /// Sum of input artifact sizes for resident instances, not retained raw Wasm
    /// or actual JIT memory usage.
    pub resident_artifact_bytes: usize,
    pub binding_cells: usize,
    pub loaded_modules: usize,
    pub external_value_handles: usize,
    /// Native pending-operation roots, independent of caller-owned handles.
    pub pending_host_requests: usize,
    /// Allocated GC heap capacity; this is not a live-object or leak counter.
    pub gc_heap_capacity: usize,
    /// Private runtime numeric memory capacity (stack/data/scratch), separate
    /// from GC language objects. Scratch retains a high-water capacity until reset.
    pub numeric_memory_capacity: usize,
}

/// An owned persistent host. Borrowed native views use the same implementation.
pub type Session = SessionHost<'static>;
pub struct SessionHost<'store> {
    evaluation: Option<Arc<evaluation::Evaluation>>,
    engine: Engine,
    phase: Phase,
    options: SessionOptions,
    identity: u64,
    handles: Arc<AtomicUsize>,
    interrupt: Arc<AtomicBool>,
    operation_budget_depth: Arc<AtomicUsize>,
    store: store_access::StoreAccess<'store>,
    runtime: Instance,
    scheduler: Instance,
    numeric_memory: Memory,
    compiler: SharedCompiler,
    base_runtime_artifact_bytes: usize,
    bootstrap_core: bool,
    pending_host_futures: SharedPendingRegistry,
    native_factories: Arc<Mutex<Vec<native_async::FactoryProfile>>>,
    last_async_recovered_owner: Arc<Mutex<Option<OwnedRooted<AnyRef>>>>,
}
// Own the depth rather than borrowing Session, so the closure can use &mut Session
// and unwinding still retires the scope without unsafe pointers or panic catching.
pub(crate) struct OperationBudgetScope(Arc<AtomicUsize>);
impl Drop for OperationBudgetScope {
    fn drop(&mut self) {
        end_operation_budget(&self.0);
    }
}
fn end_operation_budget(depth: &AtomicUsize) {
    depth
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |value| value.checked_sub(1))
        .expect("Operation budget scopes must be balanced");
}
struct PendingHostFuture {
    root: OwnedRooted<AnyRef>,
    cancel: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
}
type SharedPendingRegistry = Arc<Mutex<Vec<Arc<PendingHostFuture>>>>;
fn registry_lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
impl PendingHostFuture {
    fn take_cancel(&self) -> Option<Box<dyn FnOnce() + Send + 'static>> {
        registry_lock(&self.cancel).take()
    }
}
/// Binding/catalog transaction only: reachable object effects and resident code are retained.
pub(crate) struct BindingCheckpoint {
    environment: Environment,
    values: BTreeMap<CellIdentity, (Option<OwnedRooted<AnyRef>>, i32)>,
}
/// Metadata written by completed staged declarations, on the actual canonical
/// Var. Only still-current compiler writes are restored; other object effects
/// retain the existing source journal contract.
#[derive(Clone)]
pub(crate) struct VarMetadataCheckpoint {
    variable: OwnedRooted<AnyRef>,
    cell: Global,
    before: Option<OwnedRooted<AnyRef>>,
    before_staged: bool,
    written: Vec<Option<OwnedRooted<AnyRef>>>,
}
/// Owned compiler inputs permit macro expansion to execute in this same phase
/// Store while preparation reads an immutable namespace/module snapshot.
#[derive(Clone)]
pub(crate) struct CompilationSnapshot {
    pub(crate) environment: Environment,
    pub(crate) native_owner: Option<u64>,
    phase: Phase,
    pub(crate) source_paths: Vec<PathBuf>,
    pub(crate) provided: BTreeSet<ModuleIdentity>,
}
/// Declaration journals belong to one preparation through its linking result.
/// The operation excludes other threads without retaining a Macro Store lease.
pub(crate) struct SourcePreparation {
    authority: Option<crate::portable_macros::MacroAuthority>,
    _operation: Option<crate::portable_macros::MacroOperation>,
}
impl CompilationSnapshot {
    pub(crate) fn new(
        environment: Environment,
        phase: Phase,
        source_paths: Vec<PathBuf>,
        provided: BTreeSet<ModuleIdentity>,
    ) -> Self {
        Self {
            environment,
            native_owner: None,
            phase,
            source_paths,
            provided,
        }
    }
    pub(crate) fn prepare_source(&self, source: &str, expander: &mut dyn portable::ExpansionHost) -> Result<portable::modules::PreparedInput, SessionError> {
        let mut request = portable::ExpansionRequest::new(expander, 0..source.len()).map_err(SessionError::Compile)?;
        let forms = suss_reader::forms::read_forms_metered(source, &mut |work| {
            portable::ExpansionHost::charge_expansion_work(&mut request, work, 0..source.len()).map_err(|error| suss_reader::ParseError {
                message: error.message, span: error.span, expected: vec![],
            })
        }).map_err(|error| {
            SessionError::Compile(Diagnostic {
                span: error.span,
                message: error.message,
            })
        })?;
        portable::ExpansionHost::charge_expansion_work(&mut request, source.len() as u64, 0..source.len()).map_err(SessionError::Compile)?;
        let prepared = self.prepare_with_origin(
            forms,
            0..source.len(),
            &mut request,
            Some(&portable::SourceOrigin::new(source, None)),
        )?;
        drop(request);
        Ok(prepared)
    }
    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }
    pub(crate) fn prepare_with_origin(
        &self,
        forms: Vec<suss_reader::forms::Form>,
        span: std::ops::Range<usize>,
        expander: &mut dyn portable::ExpansionHost,
        origin: Option<&portable::SourceOrigin>,
    ) -> Result<portable::modules::PreparedInput, SessionError> {
        portable::modules::prepare_input_forms_with_origin(
            forms,
            span,
            &self.source_paths,
            &self.environment,
            self.phase,
            &self.provided,
            expander,
            origin,
        )
        .map_err(|error| match error {
            portable::modules::InputDiagnostic::Compile(error) => SessionError::Compile(error),
            portable::modules::InputDiagnostic::Dependency(error) => SessionError::Module(error),
        })
    }
}
/// Select wasmtime's GC collector for every Suss engine (ADR-0003,
/// "Collector"): copying by default, set explicitly because
/// `Collector::Auto` may change; `SUSS_GC=null` opts in to the null
/// collector, which never frees and traps when the heap is full, for
/// short-lived runs. Deferred reference counting is not offered: it cannot
/// collect cycles.
pub fn configure_collector(config: &mut Config) -> Result<(), String> {
    let (collector, initial) =
        collector_settings(std::env::var("SUSS_GC"), std::env::var("SUSS_GC_INITIAL_MIB"))?;
    config.collector(collector);
    config.gc_heap_initial_size(initial);
    Ok(())
}
/// The collector and initial heap bytes that `SUSS_GC` and
/// `SUSS_GC_INITIAL_MIB` select.
fn collector_settings(
    gc: Result<String, std::env::VarError>,
    initial: Result<String, std::env::VarError>,
) -> Result<(wasmtime::Collector, u64), String> {
    use std::env::VarError::NotPresent;
    let collector = match gc.as_deref() {
        Err(NotPresent) | Ok("copying") => wasmtime::Collector::Copying,
        Ok("null") => wasmtime::Collector::Null,
        Ok(other) => return Err(format!("SUSS_GC must be copying or null, not {other:?}")),
        Err(_) => return Err("SUSS_GC must be copying or null".into()),
    };
    let initial = match initial.as_deref() {
        Err(NotPresent) => GC_HEAP_INITIAL_SIZE,
        Ok(text) => match text.parse::<u64>() {
            Ok(mib) if mib <= 1 << 20 => mib << 20,
            _ => return Err(format!("SUSS_GC_INITIAL_MIB must be a size in MiB, not {text:?}")),
        },
        Err(_) => return Err("SUSS_GC_INITIAL_MIB must be a size in MiB".into()),
    };
    Ok((collector, initial))
}
/// Each store's initial GC heap, unless `SUSS_GC_INITIAL_MIB` sets it.
/// wasmtime 49 grows the heap only when a collection frees too little, so a
/// heap that live data nearly fills is collected every few allocations;
/// starting larger avoids that up to the initial size, at the cost of peak
/// RSS (ADR-0003).
pub const GC_HEAP_INITIAL_SIZE: u64 = 64 << 20;
fn engine() -> Result<Engine, SessionError> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            configure_collector(&mut config)?;
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .consume_fuel(true)
                .epoch_interruption(true);
            Engine::new(&config).map_err(|error| error.to_string())
        })
        .clone()
        .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))
}
/// The sentinel tag (`runtime_abi::NIL`, `FALSE`, `TRUE` or `UNDEFINED`) of
/// nil, a null reference, or of a false, true or undefined struct; `None` for
/// any other value. A sentinel is the only one-field `i32` struct.
pub fn sentinel_tag(
    mut store: impl AsContextMut,
    value: &Val,
) -> wasmtime::Result<Option<u32>> {
    let Some(reference) = value
        .anyref()
        .ok_or_else(|| wasmtime::Error::msg("Expected a reference Value"))?
    else {
        return Ok(Some(runtime_abi::NIL as u32));
    };
    let Some(structure) = reference.as_struct(&store)? else {
        return Ok(None);
    };
    let ty = structure.ty(&store)?;
    if ty.fields().len() != 1
        || !matches!(
            ty.field(0).map(|field| field.element_type().clone()),
            Some(wasmtime::StorageType::ValType(wasmtime::ValType::I32))
        )
    {
        return Ok(None);
    }
    match structure.field(&mut store, 0)? {
        Val::I32(tag) => Ok(Some(tag as u32)),
        _ => Ok(None),
    }
}
/// A runtime number: a long, held in an i31 or a one-field `i64` struct, or a
/// double, a one-field `f64` struct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RuntimeNumber {
    Long(i64),
    Double(f64),
}
impl RuntimeNumber {
    /// The number as a double, rounding a long beyond 2^53.
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Long(value) => value as f64,
            Self::Double(value) => value,
        }
    }
}
/// The long or double `value` holds; `None` for any other value.
pub fn runtime_number(
    mut store: impl AsContextMut,
    value: &Val,
) -> wasmtime::Result<Option<RuntimeNumber>> {
    let Some(Some(reference)) = value.anyref() else {
        return Ok(None);
    };
    if let Some(small) = reference.as_i31(&store)? {
        return Ok(Some(RuntimeNumber::Long(i64::from(small.get_i32()))));
    }
    let Some(structure) = reference.as_struct(&store)? else {
        return Ok(None);
    };
    if structure.ty(&store)?.fields().len() != 1 {
        return Ok(None);
    }
    Ok(match structure.field(&mut store, 0)? {
        Val::I64(value) => Some(RuntimeNumber::Long(value)),
        Val::F64(bits) => Some(RuntimeNumber::Double(f64::from_bits(bits))),
        _ => None,
    })
}
fn own<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    value: Val,
    identity: u64,
    handles: &Arc<AtomicUsize>,
) -> Result<SessionValue, SessionError> {
    let value = match value.anyref() {
        Some(object) => object.map(|object| object.to_owned_rooted(scope)).transpose()?,
        None => return Err(wasmtime::Error::msg("Expected a runtime reference Value").into()),
    };
    handles.fetch_add(1, Ordering::Relaxed);
    Ok(SessionValue {
        identity,
        value,
        handles: handles.clone(),
    })
}
// Either root may be nil (None) when no frame or join is active.
pub(crate) struct DynamicCheckpoint {
    frame: Option<OwnedRooted<AnyRef>>,
}
// Snapshot the caller's rooted dynamic context, including native interop calls.
fn dynamic_checkpoint<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
) -> Result<DynamicCheckpoint, SessionError> {
    let frame = runtime
        .get_global(&mut *scope, "dynamic-frame")
        .ok_or_else(|| wasmtime::Error::msg("Missing dynamic frame root"))?
        .get(&mut *scope);
    let frame = frame
        .anyref()
        .ok_or_else(|| wasmtime::Error::msg("Dynamic frame root is not a reference"))?
        .map(|frame| frame.to_owned_rooted(&mut *scope))
        .transpose()?;
    Ok(DynamicCheckpoint { frame })
}
fn restore_dynamic<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
    checkpoint: &DynamicCheckpoint,
) -> Result<(), SessionError> {
    // Host restoration also covers uncatchable Wasm fuel/cancellation traps.
    let global = runtime
        .get_global(&mut *scope, "dynamic-frame")
        .ok_or_else(|| wasmtime::Error::msg("Missing dynamic frame root"))?;
    let pop = runtime
        .get_func(&mut *scope, "dynamic-pop")
        .ok_or_else(|| wasmtime::Error::msg("Missing dynamic frame restoration"))?;
    let fuel = scope.as_context_mut().get_fuel()?;
    // Restoration executes only finite, checked runtime frame/cell operations,
    // never a source body or finally callback. Preserve the operation's fuel.
    scope.as_context_mut().set_fuel(u64::MAX)?;
    let result = suspended::restoring_dynamic(|| -> wasmtime::Result<()> {
        loop {
            let current = global.get(&mut *scope);
            let current = current
                .anyref()
                .ok_or_else(|| wasmtime::Error::msg("Dynamic frame root is not a reference"))?;
            let expected = checkpoint.frame.as_ref().map(|frame| frame.to_rooted(&mut *scope));
            let Some(current) = current else {
                if expected.is_none() {
                    return Ok(());
                }
                // Reaching nil before the checkpoint means a native callback invalidated it.
                return Err(wasmtime::Error::msg("Dynamic caller context was removed"));
            };
            if let Some(expected) = expected
                && wasmtime::Rooted::ref_eq(&*scope, current, &expected)?
            {
                return Ok(());
            }
            let current = Val::AnyRef(Some(*current));
            pop.call(&mut *scope, &[current], &mut [])?;
        }
    });
    scope.as_context_mut().set_fuel(fuel)?;
    if result.is_err() {
        scope.as_context_mut().take_pending_exception();
    }
    result.map_err(SessionError::Host)
}
fn call<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
    function: Func,
    args: &[Val],
    identity: u64,
    handles: &Arc<AtomicUsize>,
) -> Result<SessionValue, SessionError> {
    let checkpoint = dynamic_checkpoint(scope, runtime)?;
    let mut result = [Val::null_any_ref()];
    let outcome = match function.call(&mut *scope, args, &mut result) {
        Ok(()) => own(scope, result[0].clone(), identity, handles),
        Err(error) => Err(execution_error(scope, runtime, error, identity, handles)),
    };
    restore_dynamic(scope, runtime, &checkpoint)?;
    outcome
}
fn execution_error<C: AsContextMut<Data = ()>>(
    scope: &mut RootScope<C>,
    runtime: Instance,
    error: wasmtime::Error,
    identity: u64,
    handles: &Arc<AtomicUsize>,
) -> SessionError {
    // Wasmtime's epoch hook has read-only Store access. Exhaust the interrupted
    // operation here, once the guest has returned the unique mutable Store
    // borrow, before dynamic restoration temporarily borrows cleanup fuel.
    if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt) {
        if let Err(error) = scope.as_context_mut().set_fuel(0) { return error.into(); }
    }
    if !error.is::<wasmtime::ThrownException>() {
        // Native callbacks may translate an exception into an ordinary host error.
        // It must not leave the Store carrying a stale pending exception.
        scope.as_context_mut().take_pending_exception();
        return error.into();
    }
    let payload = (|| -> Result<SessionValue, SessionError> {
        let exception = scope
            .as_context_mut()
            .take_pending_exception()
            .ok_or_else(|| wasmtime::Error::msg("Thrown exception has no pending payload"))?;
        let tag = exception.tag(&mut *scope)?;
        let language_tag = runtime
            .get_tag(&mut *scope, "language-exception")
            .ok_or_else(|| wasmtime::Error::msg("Missing language exception tag"))?;
        if !Tag::eq(&tag, &language_tag, &*scope) {
            return Err(SessionError::Host(wasmtime::Error::msg(
                "Unexpected foreign exception tag",
            )));
        }
        let payload = exception.field(&mut *scope, 0)?;
        own(scope, payload, identity, handles)
    })();
    match payload {
        Ok(value) => SessionError::Language(value),
        Err(error) => error,
    }
}

impl SessionHost<'_> {
    pub(crate) fn execute_expression_artifact<T>(
        &mut self,
        artifact: crate::portable_expression::ExpressionArtifact,
        core_ready: impl FnOnce(&mut Self) -> Result<T, SessionError>,
    ) -> Result<(Option<SessionValue>, T), SessionError> {
        if self.phase != Phase::Runtime || !registry_lock(&self.compiler).resident.is_empty() {
            return Err(SessionError::Host(wasmtime::Error::msg(
                "Expression artifacts require an empty Runtime session",
            )));
        }
        // Preflight the complete bundle before the first initializer. Retain
        // dependency plans instead of flattening away their load-once identities.
        for bytes in artifact.modules() {
            runtime_abi::verify_artifact(bytes, &runtime_abi::Manifest::default())
                .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))?;
            portable::artifact_identity::verify(
                bytes,
                portable::artifact_identity::Expected {
                    phase: Some(Phase::Runtime),
                    ..Default::default()
                },
            )
            .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))?;
            crate::portable_module_cache::compile(&self.engine, bytes)?;
        }
        self.eval_prepared(portable::modules::PreparedInput {
            modules: Vec::new(),
            fragment: artifact.core,
        })?;
        self.bootstrap_core = true;
        self.install_evaluation()?;
        let core =
            ModuleIdentity::new(Phase::Runtime, "suss.core").map_err(SessionError::Compile)?;
        registry_lock(&self.compiler).provided.insert(core);
        let identity = self.identity;
        let observation = core_ready(self)?;
        if self.identity != identity {
            return Err(SessionError::ForeignValue);
        }
        let mut result = None;
        for input in artifact.inputs {
            result = Some(self.eval_prepared(input)?);
        }
        Ok((result, observation))
    }
    pub fn new() -> Result<Self, SessionError> {
        Self::with_options(SessionOptions::default())
    }
    /// Compiled core for the native REPL. This is the bounded, provenance-tracked
    /// bootstrap artifact, not complete portable core compatibility.
    pub fn new_repl() -> Result<Self, SessionError> {
        Self::new_repl_with_options(SessionOptions::default())
    }
    /// The shipped compiled core with caller-supplied source roots and fuel,
    /// for embedders that load namespaces from their own directories.
    pub fn new_repl_with_options(options: SessionOptions) -> Result<Self, SessionError> {
        let mut session = Self::with_options(options)?;
        session.provision_core()?;
        Ok(session)
    }
    /// Isolated compiled execution for macro bodies. This owns a separate Store
    /// and phase-qualified cells; it does not yet expand source defmacro forms.
    pub fn new_macro() -> Result<Self, SessionError> {
        Self::new_macro_with_options(SessionOptions::default())
    }
    /// The shipped compiled core in the Macro phase, with caller-supplied
    /// source roots and fuel.
    pub fn new_macro_with_options(options: SessionOptions) -> Result<Self, SessionError> {
        let mut session = Self::with_options_in(options, Phase::Macro)?;
        session.provision_core()?;
        Ok(session)
    }
    fn provision_core(&mut self) -> Result<(), SessionError> {
        let namespace = self.current_namespace().to_owned();
        let fragment = portable::bootstrap::shipped(self.phase)
            .map_err(SessionError::Compile)?
            .clone();
        self.eval_prepared(portable::modules::PreparedInput {
            modules: Vec::new(),
            fragment,
        })?;
        self.enter_namespace(&namespace)?;
        self.bootstrap_core = true;
        self.install_evaluation()?;
        Ok(())
    }
    pub fn with_options(options: SessionOptions) -> Result<Self, SessionError> {
        Self::with_options_in(options, Phase::Runtime)
    }
    /// Create a minimal session whose artifacts and cells use one fixed phase.
    pub fn with_options_in(options: SessionOptions, phase: Phase) -> Result<Self, SessionError> {
        Self::with_engine_in(engine()?, options, phase)
    }
    /// Caller-supplied engines must enable ABI features and fuel consumption;
    /// interruption additionally requires epoch interruption.
    pub fn with_engine(engine: Engine, options: SessionOptions) -> Result<Self, SessionError> {
        Self::with_engine_in(engine, options, Phase::Runtime)
    }
    pub fn with_engine_in(
        engine: Engine,
        options: SessionOptions,
        phase: Phase,
    ) -> Result<Self, SessionError> {
        Self::with_engine_interrupt(engine, options, phase, Arc::new(AtomicBool::new(false)))
    }
    fn with_engine_interrupt(
        engine: Engine,
        options: SessionOptions,
        phase: Phase,
        interrupt: Arc<AtomicBool>,
    ) -> Result<Self, SessionError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let identity = NEXT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| wasmtime::Error::msg("Session identity exhausted"))?;
        let mut store = Store::new(&engine, ());
        store.set_fuel(u64::MAX)?;
        install_interrupt(&mut store, &interrupt);
        let runtime_bytes = runtime_abi::module();
        runtime_abi::verify_artifact(&runtime_bytes, &runtime_abi::Manifest::default())
            .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))?;
        let runtime = Instance::new(
            &mut store,
            &crate::portable_module_cache::compile(&engine, &runtime_bytes)?,
            &[],
        )?;
        // Each session uses fresh operating-system entropy at execution time.
        // Failure propagates as a host error; no seed or constant substitutes it.
        let random = Func::wrap(&mut store, || -> wasmtime::Result<i64> {
            let mut bytes = [0; 8];
            getrandom::fill(&mut bytes)
                .map_err(|error| wasmtime::Error::msg(error.to_string()))?;
            Ok(i64::from_ne_bytes(bytes))
        });
        runtime
            .get_func(&mut store, "random-source-install")
            .ok_or_else(|| wasmtime::Error::msg("Missing random capability installer"))?
            .call(&mut store, &[Val::FuncRef(Some(random))], &mut [])?;
        let numeric_memory = runtime
            .get_memory(&mut store, "numeric-scratch-memory")
            .ok_or_else(|| wasmtime::Error::msg("Missing numeric scratch memory"))?;
        let mut linker = Linker::new(&engine);
        linker.instance(&mut store, "suss.runtime", runtime)?;
        let environment = Environment::default();
        let mut cells = BTreeMap::new();
        let bindings = portable::core_bindings::compile(phase).map_err(SessionError::Compile)?;
        runtime_abi::verify_artifact(&bindings.wasm, &runtime_abi::Manifest::default())
            .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))?;
        portable::artifact_identity::verify(
            &bindings.wasm,
            portable::artifact_identity::Expected {
                phase: Some(phase),
                macro_dependencies: Some(&[]),
                ..Default::default()
            },
        )
        .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))?;
        let module = crate::portable_module_cache::compile(&engine, &bindings.wasm)?;
        let initialized = linker.instantiate(&mut store, &module)?;
        // Runtime fragments retain the stable import names used by the
        // component adapter, but scheduler exports belong to compiled core.
        let scheduler = if phase == Phase::Runtime {
            linker.allow_shadowing(true);
            for export in module.exports() {
                let name = export.name();
                if name.starts_with("async-") || name.starts_with("stream-") || name.starts_with("future-") {
                    let func = initialized.get_func(&mut store, name).expect("scheduler entry point");
                    linker.define(&store, "suss.runtime", name, func)?;
                }
            }
            linker.allow_shadowing(false);
            initialized
        } else {
            runtime
        };
        for identity in bindings.cells {
            let global = initialized
                .get_global(&mut store, &identity.import_name())
                .ok_or_else(|| wasmtime::Error::msg("Missing compiled core binding"))?;
            linker.define(
                &store,
                identity.import_module(),
                &identity.import_name(),
                global,
            )?;
            cells.insert(identity, global);
        }
        let provided = BTreeSet::from([
            ModuleIdentity::new(phase, "suss.core").map_err(SessionError::Compile)?
        ]);
        Ok(Self {
            evaluation: None,
            engine,
            phase,
            options,
            identity,
            handles: Arc::new(AtomicUsize::new(0)),
            interrupt,
            operation_budget_depth: Arc::new(AtomicUsize::new(0)),
            store: store_access::StoreAccess::Owned(store),
            runtime,
            scheduler,
            numeric_memory,
            compiler: Arc::new(Mutex::new(CompilerState {
                core: initialized,
                linker,
                environment,
                cells: Arc::new(cells),
                native_function_cells: Arc::new(BTreeMap::new()),
                provided,
                resident: Vec::new(),
                artifact_bytes: 0,
            })),
            base_runtime_artifact_bytes: runtime_bytes.len() + bindings.wasm.len(),
            bootstrap_core: false,
            pending_host_futures: Arc::new(Mutex::new(Vec::new())),
            native_factories: Arc::new(Mutex::new(Vec::new())),
            last_async_recovered_owner: Arc::new(Mutex::new(None)),
        })
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn options(&self) -> &SessionOptions {
        &self.options
    }
    pub fn set_operation_fuel(&mut self, fuel: u64) {
        self.options.fuel_per_operation = fuel;
    }
    pub(crate) fn operation_fuel_remaining(&self) -> Result<u64, SessionError> {
        self.store.get_fuel().map_err(Into::into)
    }
    pub(crate) fn compilation_work_allowance(&self) -> u64 {
        if self.store.is_borrowed() || self.operation_budget_depth.load(Ordering::SeqCst) > 0 {
            // Reentry inherits the active allowance, including an owned source
            // entry's distinct compilation fuel. Never refill it from options.
            self.operation_fuel_remaining().unwrap_or(0)
        } else {
            self.options.fuel_per_operation
        }
    }
    /// An owned snapshot; native callbacks can publish namespace metadata.
    pub fn current_namespace(&self) -> String {
        registry_lock(&self.compiler).environment.current_namespace(self.phase).to_owned()
    }
    // Use the same binary64 formatter as compiled arithmetic. The REPL never
    // recompiles or re-evaluates the input to print its already-rooted result.
    pub(crate) fn number_text(&mut self, value: &SessionValue) -> Result<String, SessionError> {
        self.check(value)?;
        self.budget()?;
        let runtime = self.runtime;
        self.inspect(value, |mut store, value| {
            let function = runtime
                .get_func(&mut store, "coerce-string")
                .ok_or_else(|| wasmtime::Error::msg("Missing numeric formatter"))?;
            let mut result = [Val::null_any_ref()];
            function.call(&mut store, &[value], &mut result)?;
            let array = result[0]
                .unwrap_anyref()
                .unwrap()
                .as_array(&store)?
                .unwrap();
            let units = array
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>();
            String::from_utf16(&units).map_err(wasmtime::Error::from)
        })
    }
    pub fn enter_namespace(&mut self, namespace: &str) -> Result<(), SessionError> {
        registry_lock(&self.compiler).environment
            .enter_namespace(self.phase, namespace)
            .map_err(SessionError::Compile)
    }

    /// A thread-safe handle that interrupts this session's running operation.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        InterruptHandle {
            engine: self.engine.clone(),
            requested: self.interrupt.clone(),
        }
    }
    /// Shared gate for direct Session and two-phase compiled REPL reset.
    /// Cancellation effects persist on ResetPending; the old Store stays usable.
    pub(crate) fn retire_for_reset(&mut self) -> Result<(), SessionError> {
        self.budget()?;
        let cancel_all = self
            .scheduler
            .get_func(&mut self.store, "async-scheduler-cancel-all")
            .ok_or_else(|| wasmtime::Error::msg("Missing scheduler cancellation"))?;
        cancel_all.call(&mut self.store, &[], &mut [Val::I32(0)])?;
        self.cancel_host_requests()?;
        for _ in 0..64 {
            let ran = self.run_async_turn()?;
            self.cancel_host_requests()?;
            self.budget()?;
            let pending = self
                .scheduler
                .get_func(&mut self.store, "async-scheduler-pending-task-count")
                .ok_or_else(|| wasmtime::Error::msg("Missing scheduler task count"))?;
            let counts = self
                .scheduler
                .get_func(&mut self.store, "async-scheduler-counts")
                .ok_or_else(|| wasmtime::Error::msg("Missing scheduler counts"))?;
            let mut tasks = [Val::I32(-1)];
            let mut roots = [Val::I32(-1), Val::I32(-1)];
            pending.call(&mut self.store, &[], &mut tasks)?;
            counts.call(&mut self.store, &[], &mut roots)?;
            let streams = self
                .scheduler
                .get_func(&mut self.store, "stream-pending-count")
                .ok_or_else(|| wasmtime::Error::msg("Missing stream operation count"))?;
            let mut operations = [Val::I32(-1)];
            streams.call(&mut self.store, &[], &mut operations)?;
            if operations[0].unwrap_i32() == 0
                && tasks[0].unwrap_i32() == 0
                && roots.iter().all(|v| v.unwrap_i32() == 0)
                && registry_lock(&self.pending_host_futures).is_empty()
            {
                return Ok(());
            }
            if !ran && roots[1].unwrap_i32() == 0 {
                return Err(SessionError::ResetPending);
            }
        }
        Err(SessionError::ResetPending)
    }
    pub(crate) fn replacement(&self) -> Result<Self, SessionError> {
        if self.store.is_borrowed() {
            return Err(wasmtime::Error::msg("A borrowed phase cannot replace its owner").into());
        }
        let mut replacement =
            Self::with_engine_interrupt(self.engine.clone(), self.options.clone(), self.phase, self.interrupt.clone())?;
        if self.bootstrap_core {
            replacement.provision_core()?;
        }
        let profiles = registry_lock(&self.native_factories).clone();
        for profile in profiles {
            replacement.install_native_profile(profile)?;
        }
        Ok(replacement)
    }
    pub(crate) fn resolves_macro_definition(&self, symbol: &suss_reader::Symbol) -> bool {
        registry_lock(&self.compiler).environment
            .resolves_bootstrap_name(self.phase, symbol, "defmacro")
    }
    fn check(&self, value: &SessionValue) -> Result<(), SessionError> {
        if value.identity == self.identity {
            Ok(())
        } else {
            Err(SessionError::ForeignValue)
        }
    }
    /// No refill: callers establish the operation budget before this scan.
    /// Each reached foreign value fails before its own charge; a valid prefix
    /// can exhaust/cancel before a later foreign value is reached.
    fn check_data_input_owners(&mut self, values: &[&SessionValue]) -> Result<(), SessionError> {
        for value in values {
            self.check(value)?;
            self.charge_host_work(1)?;
        }
        Ok(())
    }
    /// Native inspection/interop in a bounded root scope. Do not return raw Rooted
    /// references from the callback; use ordinary observations or owned host data.
    pub fn inspect<R>(
        &mut self,
        value: &SessionValue,
        f: impl FnOnce(StoreContextMut<'_, ()>, Val) -> wasmtime::Result<R>,
    ) -> Result<R, SessionError> {
        self.check(value)?;
        let mut scope = RootScope::new(&mut self.store);
        let checkpoint = dynamic_checkpoint(&mut scope, self.runtime)?;
        let value = Val::AnyRef(value.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        let result = f(scope.as_context_mut(), value);
        let result = match result {
            Ok(_) if scope.as_context_mut().has_pending_exception() => Err(wasmtime::Error::msg(
                "Native callback returned success with a pending exception",
            )),
            result => result,
        };
        let outcome = result.map_err(|error| {
            execution_error(
                &mut scope,
                self.runtime,
                error,
                self.identity,
                &self.handles,
            )
        });
        restore_dynamic(&mut scope, self.runtime, &checkpoint)?;
        outcome
    }
    /// A single fueled operation inside the normal inspection/root/exception
    /// scope. Compiler-data decoding may call a captured source closure without
    /// escaping raw references or replenishing fuel per sequence element.
    pub(crate) fn data_identity_uid_call(&mut self) -> Func {
        self.runtime.get_func(&mut self.store, "identity-uid").unwrap()
    }
    pub(crate) fn data_live_sequence_calls(&mut self) -> (Func, Func, Func) {
        (self.runtime.get_func(&mut self.store, "native-value-kind").unwrap(),
         self.runtime.get_func(&mut self.store, "object-field-get").unwrap(),
         self.runtime.get_func(&mut self.store, "object-method-invoke-0").unwrap())
    }
    pub(crate) fn data_inspect_calls<R>(
        &mut self,
        value: &SessionValue,
        function: &SessionValue,
        f: impl FnOnce(
            StoreContextMut<'_, ()>,
            Val,
            wasmtime::Func,
            wasmtime::Func,
            wasmtime::Func,
            Val,
            Val,
        ) -> wasmtime::Result<R>,
    ) -> Result<R, SessionError> {
        self.check(function)?;
        self.budget()?;
        let args_new = self.runtime.get_func(&mut self.store, "args-new").expect("runtime args");
        let invoke = self.runtime.get_func(&mut self.store, "invoke").expect("runtime invoke");
        let closure_new = self.runtime.get_func(&mut self.store, "closure-new").expect("runtime closure-new");
        let runtime = self.runtime;
        self.inspect(value, |mut store, value| {
            let function = Val::AnyRef(function.rooted(&mut store));
            // The undefined sentinel, which reads in place of a source-array hole.
            let undefined = runtime
                .get_global(&mut store, "sentinel-undefined")
                .expect("runtime undefined")
                .get(&mut store);
            f(store, value, args_new, invoke, closure_new, function, undefined)
        })
    }
    fn budget(&mut self) -> Result<(), SessionError> {
        if self.store.is_borrowed() {
            return Self::consume_host_work(self.store.as_context_mut(), 0, &self.interrupt).map_err(Into::into);
        }
        self.refresh_evaluation_profile();
        if self.operation_budget_depth.load(Ordering::SeqCst) != 0 {
            return Ok(());
        }
        // A request made while idle does not cancel the next operation.
        self.interrupt.store(false, Ordering::SeqCst);
        self.store.set_epoch_deadline(1);
        self.store
            .set_fuel(self.options.fuel_per_operation)
            .map_err(Into::into)
    }
    /// One cumulative budget for host transport and every nested Wasm helper.
    /// Only the outermost scope starts an operation; errors and unwinding retire
    /// its scope, leaving the next operation free to establish its own budget.
    pub(crate) fn with_operation_budget<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let _scope = self.operation_budget_scope()?;
        f(self)
    }
    /// Owned request guard with no Session borrow, so a caller can guard an
    /// entire define/load path while continuing to use the host's other fields.
    /// Drop balances this entry on success, error and panic unwinding.
    pub(crate) fn operation_budget_scope(&mut self) -> Result<OperationBudgetScope, SessionError> {
        self.begin_operation_budget()?;
        Ok(OperationBudgetScope(self.operation_budget_depth.clone()))
    }
    /// Begin a compiler request that can include multiple recursive expansions.
    /// The caller must arrange a matching end on success, error and unwinding.
    pub(crate) fn begin_operation_budget(&mut self) -> Result<(), SessionError> {
        let depth = self.operation_budget_depth.load(Ordering::SeqCst);
        let next = depth.checked_add(1).ok_or_else(|| {
            SessionError::Host(wasmtime::Error::msg("Operation budget scope depth exhausted"))
        })?;
        if depth == 0 {
            self.budget()?;
        }
        self.operation_budget_depth.store(next, Ordering::SeqCst);
        Ok(())
    }
    /// End the matching request without refilling fuel or clearing cancellation.
    pub(crate) fn end_operation_budget(&mut self) {
        end_operation_budget(&self.operation_budget_depth);
    }
    pub(crate) fn record_macro_declaration(&mut self, namespace: &str, name: &str) {
        registry_lock(&self.compiler).environment.record_native_macro_definition(self.phase, namespace, name, self.identity);
    }
    pub(crate) fn native_macro_exports(&self, namespace: &str) -> Vec<String> {
        registry_lock(&self.compiler).environment.macro_export_names(self.phase, namespace)
    }
    /// Cap an already-active operation without starting/refilling its budget.
    pub(crate) fn cap_operation_fuel(&mut self, limit: u64) -> Result<u64, SessionError> {
        let remaining = self.operation_fuel_remaining()?.min(limit);
        self.store.set_fuel(remaining)?;
        self.charge_host_work(0)?;
        Ok(remaining)
    }
    /// Settle a suspended parent's budget once. A child can already have spent
    /// fuel by calling this ancestor, so subtracting again from the current
    /// physical balance would charge that same work twice.
    pub(crate) fn settle_nested_fuel(&mut self, saved: u64, spent: u64) -> Result<(), SessionError> {
        let remaining = saved.checked_sub(spent).ok_or_else(|| wasmtime::Error::from(wasmtime::Trap::OutOfFuel))?;
        self.store.set_fuel(remaining)?;
        self.charge_host_work(0)
    }
    /// Capture before borrowing the Store for compiler-data traversal. This is
    /// the same cancellation flag used by this Session's epoch callback.
    pub(crate) fn host_work_interrupt(&self) -> Arc<AtomicBool> {
        self.interrupt.clone()
    }
    /// Debit host work from the current operation, without replenishing fuel.
    pub(crate) fn charge_host_work(&mut self, units: u64) -> Result<(), SessionError> {
        Self::consume_host_work(self.store.as_context_mut(), units, &self.interrupt)
            .map_err(Into::into)
    }
    /// Store-context counterpart for decoders. Callers must pass the cancellation
    /// flag captured from this same Session, not another Store's flag.
    pub(crate) fn consume_host_work(
        mut store: StoreContextMut<'_, ()>,
        units: u64,
        interrupt: &AtomicBool,
    ) -> wasmtime::Result<()> {
        if interrupt.swap(false, Ordering::SeqCst) || suspended::interrupt_requested() {
            // Match the epoch callback's consumed request, but do not let a
            // caller catch cancellation and continue the same fueled operation.
            // Finite dynamic restoration saves/restores this exhausted budget.
            store.set_fuel(0)?;
            return Err(wasmtime::Trap::Interrupt.into());
        }
        let fuel = store.get_fuel()?;
        match fuel.checked_sub(units) {
            Some(remaining) => store.set_fuel(remaining),
            None => {
                store.set_fuel(0)?;
                Err(wasmtime::Trap::OutOfFuel.into())
            }
        }
    }
}

impl SessionHost<'static> {
    pub fn stats(&self) -> SessionStats {
        let code = registry_lock(&self.compiler);
        SessionStats {
            resident_fragments: code.resident.len(),
            base_runtime_artifact_bytes: self.base_runtime_artifact_bytes,
            resident_artifact_bytes: code.artifact_bytes,
            binding_cells: code.cells.len(),
            loaded_modules: code.provided.len() - 1,
            external_value_handles: self.handles.load(Ordering::Relaxed),
            pending_host_requests: registry_lock(&self.pending_host_futures).len(),
            gc_heap_capacity: self.store.owned().expect("Session stats require an owner").gc_heap_capacity(),
            numeric_memory_capacity: self.numeric_memory.data_size(&self.store),
        }
    }
}

#[cfg(all(test, not(suss_generator)))]
mod tests;
