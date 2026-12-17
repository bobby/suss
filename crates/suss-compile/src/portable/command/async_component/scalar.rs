//! Scalar-only WIT checks and host ownership.
use super::*;

pub(crate) fn check_scalar(
    resolve: &Resolve,
    function: &wit_parser::Function,
) -> Result<(), Diagnostic> {
    fn scalar(resolve: &Resolve, mut ty: Type) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        while let Type::Id(id) = ty {
            if !seen.insert(id) {
                return false;
            }
            match resolve.types[id].kind {
                TypeDefKind::Type(next) => ty = next,
                _ => return false,
            }
        }
        ty == Type::U32
    }
    if function.kind != FunctionKind::AsyncFreestanding
        || function.params.len() != 1
        || !scalar(resolve, function.params[0].ty)
        || !function.result.is_some_and(|ty| scalar(resolve, ty))
    {
        return Err(diagnostic(
            "Serial async component requires async func(u32) -> u32",
        ));
    }
    Ok(())
}

/// Native host ownership for the generated serial scalar component.
/// A concurrent component trap can poison Wasmtime's task state. This owner
/// preserves the original error and retains the Store without attempting guest
/// reentry or replay. Dispose of the owner explicitly to retire uncertain roots.
#[cfg(suss_host)]
pub struct ScalarHost<T: Send + 'static> {
    store: wasmtime::Store<T>,
    run: wasmtime::component::TypedFunc<(u32,), (u32,)>,
    quarantined: bool,
}
#[cfg(suss_host)]
impl<T: Send + 'static> ScalarHost<T> {
    pub fn new(
        mut store: wasmtime::Store<T>,
        instance: wasmtime::component::Instance,
        export: &str,
    ) -> wasmtime::Result<Self> {
        let run = instance.get_typed_func::<(u32,), (u32,)>(&mut store, export)?;
        Ok(Self {
            store,
            run,
            quarantined: false,
        })
    }
    pub fn is_quarantined(&self) -> bool {
        self.quarantined
    }
    pub fn data(&self) -> &T {
        self.store.data()
    }
    /// All errors retain the Store and prevent subsequent calls. In particular,
    /// OutOfFuel is preserved as OutOfFuel; core recovery tests do not authorize
    /// automatic recovery of a trapped concurrent component call.
    pub async fn call(&mut self, value: u32) -> wasmtime::Result<u32> {
        if self.quarantined {
            wasmtime::bail!("scalar component ownership is quarantined; retire this host");
        }
        // Dropping the Rust call future does not cancel a Wasmtime guest task.
        // Latch before suspension so an abandoned call cannot permit reentry.
        self.quarantined = true;
        let run = self.run;
        let result = self
            .store
            .run_concurrent(async |accessor| run.call_concurrent(accessor, (value,)).await)
            .await;
        match result {
            Ok(Ok((value,))) => {
                self.quarantined = false;
                Ok(value)
            }
            Ok(Err(error)) | Err(error) => {
                self.quarantined = true;
                Err(error)
            }
        }
    }
}
