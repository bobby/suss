//! Synchronous, operation-scoped controls for compiled transformer execution.
//! The analyzer supplies lexical context at each call. Inspection follows that
//! same path, including nested expansion and preparation of dependencies.
use super::{Diagnostic, ExpansionHost, SourceOrigin, SourcePosition};
use crate::portable_session::{InterruptHandle, Session, SessionError, SessionHost};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};
use suss_reader::forms::Form;

/// Catch only an actual transformer throw during explicit macroexpand.
/// The payload stays in the invoking Store. Errors while preparing its
/// arguments, transferring its result, or settling fuel still propagate.
pub(crate) fn transformer_result<T>(
    result: Result<T, SessionError>, inspecting: bool,
) -> Result<Option<T>, SessionError> {
    match result {
        Err(SessionError::Language(_)) if inspecting => Ok(None),
        other => other.map(Some),
    }
}

#[derive(Debug)]
pub struct Invocation {
    pub namespace: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub position: Option<SourcePosition>,
    pub caller: Form,
    pub result: Form,
}

#[derive(Default)]
struct Cancellation {
    requested: bool,
    active: Option<InterruptHandle>,
}

/// One-shot cancellation for this operation, including an AOT compiler's
/// otherwise private Macro Store. A retired handle cannot interrupt another input.
#[derive(Clone, Default)]
pub struct CancelExpansion(Arc<Mutex<Cancellation>>);
impl CancelExpansion {
    pub fn cancel(&self) {
        let mut token = self.0.lock().unwrap_or_else(|e| e.into_inner());
        token.requested = true;
        if let Some(handle) = &token.active {
            handle.interrupt();
        }
    }
}

/// An additional cumulative limit on invocation and transport inside the
/// existing compilation allowance. Each operation is consumed exactly once.
#[derive(Default)]
pub struct Expansion {
    fuel: Option<u64>,
    cancel: CancelExpansion,
}

struct Scope {
    remaining: Cell<Option<u64>>,
    cancel: CancelExpansion,
    trace: Option<Rc<RefCell<Vec<Invocation>>>>,
    invoking: Cell<bool>,
}

thread_local! {
    // Operations are synchronous and may re-enter the compiler through another
    // Store. Keep the scope on the calling thread, never on a reusable engine.
    static SCOPES: RefCell<Vec<Rc<Scope>>> = const { RefCell::new(Vec::new()) };
}

struct Entered;
impl Drop for Entered {
    fn drop(&mut self) {
        SCOPES.with_borrow_mut(|scopes| scopes.pop());
    }
}

impl Expansion {
    pub fn limited(fuel: u64) -> Self {
        Self {
            fuel: Some(fuel),
            ..Self::default()
        }
    }

    pub fn cancellation(&self) -> CancelExpansion {
        self.cancel.clone()
    }

    /// Run an ordinary AOT build, definition, or REPL input with this policy.
    /// Entering another scope cannot replace an enclosing allowance.
    pub fn run<T>(self, operation: impl FnOnce() -> T) -> T {
        self.scoped(None, operation)
    }

    fn scoped<T>(
        self,
        trace: Option<Rc<RefCell<Vec<Invocation>>>>,
        operation: impl FnOnce() -> T,
    ) -> T {
        SCOPES.with_borrow_mut(|scopes| {
            scopes.push(Rc::new(Scope {
                remaining: Cell::new(self.fuel),
                cancel: self.cancel,
                trace,
                invoking: Cell::new(false),
            }))
        });
        let _guard = Entered;
        operation()
    }

    fn inspect(
        self,
        prepare: impl FnOnce() -> Result<(), SessionError>,
    ) -> Result<Vec<Invocation>, SessionError> {
        let trace = Rc::default();
        self.scoped(Some(Rc::clone(&trace)), prepare)?;
        Ok(trace.take())
    }

    /// Prepare a file with the AOT compiler, including compiled macros and
    /// dependencies. No Runtime component is instantiated.
    pub fn inspect_file(
        self,
        path: &Path,
        roots: &[PathBuf],
    ) -> Result<Vec<Invocation>, SessionError> {
        let source = crate::portable::memory::read_source(path)
            .map_err(|e| wasmtime::Error::msg(format!("Reading {}: {e}", path.display())))?;
        self.inspect(|| {
            crate::portable_aot::prepare_source(&source, Some(path.to_owned()), roots).map(drop)
        })
    }

    /// Use the live lexical and Macro environment. Discard provisional
    /// declarations even on success. Already executed transformer effects persist.
    pub fn inspect_input(
        self,
        session: &mut Session,
        source: &str,
        host: &mut dyn ExpansionHost,
    ) -> Result<Vec<Invocation>, SessionError> {
        self.inspect(|| {
            let forms = crate::portable_repl::read_script_forms(source)?;
            let origin = SourceOrigin::new(source, None);
            session.attach_expander(host);
            let ((_, completed), checkpoint) =
                session.prepare_source_input(host, |snapshot, host| {
                    crate::portable_repl::prepare_script_module(
                        snapshot.clone(),
                        host,
                        forms,
                        source.len(),
                        &origin,
                    )
                })?;
            session.reserve_source_identities(&completed.environment);
            session.finish_source_input(checkpoint, host, false)
        })
    }
}

pub(crate) fn active() -> bool {
    SCOPES.with_borrow(|scopes| !scopes.is_empty())
}

// The outer invocation's physical Store fuel already includes nested calls
// (including debits relayed between Stores). Account for that delta once.
struct Running(Vec<Rc<Scope>>);
impl Drop for Running {
    fn drop(&mut self) {
        for scope in &self.0 {
            scope
                .cancel
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active = None;
            scope.invoking.set(false);
        }
    }
}

pub(crate) fn invoke<T>(
    session: &mut SessionHost<'_>,
    form: &Form,
    call: impl FnOnce(&mut SessionHost<'_>) -> Result<T, SessionError>,
) -> Result<T, SessionError> {
    session.with_operation_budget(|session| {
        let running = Running(SCOPES.with_borrow(|scopes| {
            scopes
                .iter()
                .filter(|s| !s.invoking.replace(true))
                .cloned()
                .collect()
        }));
        if running.0.is_empty() {
            return call(session);
        }
        let saved = session.operation_fuel_remaining()?;
        let mut limit = saved;
        for scope in &running.0 {
            let mut token = scope.cancel.0.lock().unwrap_or_else(|e| e.into_inner());
            if token.requested {
                return Err(wasmtime::Error::from(wasmtime::Trap::Interrupt).into());
            }
            token.active = Some(session.interrupt_handle());
            if let Some(remaining) = scope.remaining.get() {
                limit = limit.min(remaining);
            }
        }
        let before = session.cap_operation_fuel(limit)?;
        let result = call(session);
        let spent = before.saturating_sub(session.operation_fuel_remaining()?);
        for scope in &running.0 {
            scope
                .remaining
                .update(|fuel| fuel.map(|n| n.saturating_sub(spent)));
        }
        session.settle_nested_fuel(saved, spent)?;
        if limit < saved && spent == limit {
            let exhausted = match &result {
                Err(SessionError::Trap(e)) => e.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel),
                Err(SessionError::Compile(e)) => e.message.contains("all fuel consumed by WebAssembly"),
                _ => false,
            };
            if exhausted {
                return Err(SessionError::Compile(Diagnostic {
                    span: form.span.clone(),
                    message: "Expansion fuel exhausted during compiled transformer invocation or transport (--expansion-fuel)".into(),
                }));
            }
        }
        result
    })
}

pub(crate) fn record(
    session: &mut SessionHost<'_>,
    namespace: &str,
    name: &str,
    origin: Option<&SourceOrigin>,
    caller: &Form,
    result: &Form,
) -> Result<(), SessionError> {
    SCOPES.with_borrow(|scopes| {
        for trace in scopes.iter().filter_map(|scope| scope.trace.as_ref()) {
            let mut meter = |work| {
                session.charge_host_work(work).map_err(|error| Diagnostic {
                    span: caller.span.clone(),
                    message: error.to_string(),
                })
            };
            let mut copy =
                |form| super::clone_form_metered(form, &mut meter).map_err(SessionError::Compile);
            trace.borrow_mut().push(Invocation {
                namespace: namespace.to_owned(),
                name: name.to_owned(),
                path: origin.and_then(SourceOrigin::path).map(Path::to_owned),
                position: origin.and_then(|source| source.position(caller.span.start)),
                caller: copy(caller)?,
                result: copy(result)?,
            });
        }
        Ok(())
    })
}
