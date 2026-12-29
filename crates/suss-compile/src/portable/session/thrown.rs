//! Where the exception a session is handling was first thrown.
use super::*;
use std::cell::RefCell;
use wasmtime::AsContext;

struct Thrown {
    session: u64,
    value: OwnedRooted<AnyRef>,
    location: Option<String>,
}
thread_local! {
    // The guest throws on the thread that is running it, and the session
    // reads the location there as soon as the call returns.
    static LAST: RefCell<Option<Thrown>> = const { RefCell::new(None) };
}

fn is_last(store: impl AsContext, session: u64, value: wasmtime::Rooted<AnyRef>) -> bool {
    LAST.with_borrow(|last| last.as_ref().is_some_and(|last| last.session == session
        && wasmtime::Rooted::ref_eq(&store, &value, &last.value).unwrap_or(false)))
}

pub(super) fn install(store: &mut Store<()>, runtime: Instance, session: u64) -> Result<(), SessionError> {
    let ty = wasmtime::FuncType::new(store.engine(),
        [wasmtime::ValType::Ref(wasmtime::RefType::EQREF)], []);
    let observer = Func::new(&mut *store, ty, move |mut caller, args, _| {
        // A cleanup scope throws the same value again. Keep the first location.
        let Some(value) = args[0].anyref().flatten().copied() else { return Ok(()) };
        let value = value.to_rooted(&mut caller)?;
        // Small integers have no identity, so an equal one may be a new throw.
        if value.is_i31(&caller)? || !is_last(&caller, session, value) {
            let location = portable::emit::trace::location(&wasmtime::WasmBacktrace::capture(&caller));
            let value = value.to_owned_rooted(&mut caller)?;
            LAST.set(Some(Thrown { session, value, location }));
        }
        Ok(())
    });
    runtime.get_func(&mut *store, "throw-observer-install")
        .ok_or_else(|| wasmtime::Error::msg("Missing throw observer installer"))?
        .call_rooted(&mut *store, &[Val::FuncRef(Some(observer))], &mut [])?;
    Ok(())
}

/// Forget a throw that earlier code caught, as new input starts.
pub(super) fn forget() { LAST.take(); }

/// The location of an exception that left the guest, and forget it.
pub(super) fn take(store: impl AsContext, session: u64, value: wasmtime::Rooted<AnyRef>) -> Option<String> {
    is_last(store, session, value).then(|| LAST.take())?.and_then(|last| last.location)
}
