//! Session-owned, fuel-metered provider graph. Only Runtime scalar calls
//! cross this bridge. Components never borrow the caller's GC references.
use std::sync::{Arc, Mutex};
use suss_compile::portable_session::{InterruptHandle, InvalidArguments, Session};
use suss_deps::{
    Basis,
    contracts::{bindings::Bindings, composition::Plan},
};
use wasmtime::{
    Error, ResourceLimiter, Store, Trap,
    component::{Component, Instance, Linker, Val},
};

#[derive(Debug)]
pub struct Graph {
    bindings: Bindings,
    plan: Plan,
    bytes: Vec<u8>,
}

/// Bounds one memory and the graph's memories and tables together.
#[derive(Default)]
struct Limits {
    total: usize,
    /// The growth just allowed. Wasmtime can still fail to perform it.
    last: usize,
}
impl Limits {
    fn grow(&mut self, bytes: usize) -> bool {
        let total = self.total.saturating_add(bytes);
        let fits = total <= 256 << 20;
        self.last = 0;
        if fits {
            (self.total, self.last) = (total, bytes);
        }
        fits
    }
    fn undo(&mut self) {
        self.total -= std::mem::take(&mut self.last);
    }
}
impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let limit = maximum.unwrap_or(usize::MAX).min(64 << 20);
        self.last = 0;
        Ok(desired <= limit && self.grow(desired - current))
    }
    fn memory_grow_failed(&mut self, _: Error) -> wasmtime::Result<()> {
        self.undo();
        Ok(())
    }
    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.last = 0;
        // No element representation is larger than 16 bytes.
        Ok(desired <= maximum.unwrap_or(usize::MAX) && self.grow((desired - current).saturating_mul(16)))
    }
    fn table_grow_failed(&mut self, _: Error) -> wasmtime::Result<()> {
        self.undo();
        Ok(())
    }
    fn instances(&self) -> usize {
        512
    }
}

struct Owner {
    identity: u64,
    store: Store<Limits>,
    instance: Instance,
    stopped: bool,
}

/// Keep an interrupt recognizable. Describe every other failure.
fn failure(context: &str, error: Error) -> Error {
    if error.downcast_ref::<Trap>() == Some(&Trap::Interrupt) {
        return error;
    }
    Error::msg(format!("{context}: {error:#}"))
}

impl Owner {
    fn new(
        identity: u64,
        component: &Component,
        interrupt: &InterruptHandle,
        fuel: u64,
    ) -> wasmtime::Result<Self> {
        let engine = component.engine();
        let mut store = interrupt.guest_store(Limits::default());
        store.limiter(|state| state);
        store.set_fuel(fuel)?;
        let instance = Linker::new(engine)
            .instantiate(&mut store, component)
            .map_err(|e| failure("provider initialization", e))?;
        Ok(Self {
            identity,
            store,
            instance,
            stopped: false,
        })
    }

    fn call(&mut self, export: &str, params: &[Val], fuel: u64) -> wasmtime::Result<i64> {
        if self.stopped {
            return Err(Error::msg(
                "provider stopped after an earlier failure. Reset the session to start it again, or clone a new nREPL session",
            ));
        }
        self.store.set_fuel(fuel)?;
        let function = self
            .instance
            .get_func(&mut self.store, export)
            .ok_or_else(|| Error::msg(format!("missing {export}")))?;
        let mut result = [Val::S64(0)];
        function
            .call(&mut self.store, params, &mut result)
            .map_err(|e| {
                self.stopped = true;
                failure("provider trapped", e)
            })?;
        match &result[0] {
            Val::U32(n) => Ok(i64::from(*n)),
            Val::S32(n) => Ok(i64::from(*n)),
            Val::S64(n) => Ok(*n),
            _ => Err(Error::msg("unexpected provider return type")),
        }
    }
}

impl Graph {
    pub fn resolve(basis: &Basis, build: &str) -> Result<Self, String> {
        let (bindings, plan, bytes) = basis
            .session_component(build)
            .map_err(|e| format!("build {build}: {e}"))?;
        Ok(Self {
            bindings,
            plan,
            bytes,
        })
    }

    pub fn install(&self, session: &mut Session, fuel: Option<u64>) -> Result<(), String> {
        let fuel = fuel.unwrap_or(10_000_000);
        let interrupt = session.interrupt_handle();
        let component = Component::new(interrupt.engine(), &self.bytes)
            .map_err(|e| format!("live provider graph: {e:#}"))?;
        let shared = Arc::new(Mutex::new(None::<Owner>));
        for (name, d) in &self.bindings.imports {
            let (ns, var) = d.var.split_once('/').ok_or("invalid provider binding")?;
            let export = format!("call-{name}");
            let edge = self
                .plan
                .edges
                .iter()
                .find(|e| e.consumer == "@application" && &e.import == name)
                .ok_or("missing live provider edge")?;
            let library = &self.plan.instances[&edge.provider];
            let context = format!(
                "{} -> {library}.{} ({})",
                d.var, edge.export, self.plan.digests[library]
            );
            let component = component.clone();
            let shared = shared.clone();
            let interrupt = interrupt.clone();
            let parameters = d.parameters.clone();
            session
                .install_scalar_import(
                    suss_reader::Symbol::namespaced(ns, var),
                    parameters.len(),
                    move |identity, args| {
                        let params = args
                            .iter()
                            .zip(&parameters)
                            .map(|(n, (label, ty))| {
                                match ty.as_str() {
                                    "s32" => n.and_then(|n| i32::try_from(n).ok()).map(Val::S32),
                                    "s64" => n.map(Val::S64),
                                    "u32" => n.and_then(|n| u32::try_from(n).ok()).map(Val::U32),
                                    _ => None,
                                }
                                .ok_or_else(|| {
                                    let message = format!("{context}: {label} is not a valid {ty}");
                                    Error::new(InvalidArguments(message))
                                })
                            })
                            .collect::<wasmtime::Result<Vec<_>>>()?;
                        let mut slot = shared
                            .lock()
                            .map_err(|_| Error::msg(format!("{context}: provider unavailable")))?;
                        if slot.as_ref().is_none_or(|state| state.identity != identity) {
                            *slot = Some(
                                Owner::new(identity, &component, &interrupt, fuel)
                                    .map_err(|e| failure(&context, e))?,
                            );
                        }
                        slot.as_mut()
                            .unwrap()
                            .call(&export, &params, fuel)
                            .map_err(|e| failure(&context, e))
                    },
                )
                .map_err(|e| format!("{}: {e}", d.var))?;
        }
        Ok(())
    }
}
