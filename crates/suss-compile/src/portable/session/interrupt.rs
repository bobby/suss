//! Cancellation shared by a session and the guest Stores it owns.
use super::*;

/// Interrupts one session's running operation from any thread (design section 7:
/// explicit cancellation). A request made while the session is idle is discarded
/// when its next operation starts; the handle stays valid across `reset`.
/// Requires an engine with epoch interruption, as the shared session engine has.
#[derive(Clone)]
pub struct InterruptHandle {
    pub(super) engine: Engine,
    pub(super) requested: Arc<AtomicBool>,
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
    /// A Store whose guest code this session's interrupts also stop. Requests
    /// come from signal handlers, so both Stores must share one engine.
    pub fn guest_store<T: 'static>(&self, data: T) -> Store<T> {
        let mut store = Store::new(&self.engine, data);
        install_interrupt(&mut store, &self.requested);
        store
    }
    pub fn engine(&self) -> &Engine {
        &self.engine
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
pub(super) fn install_interrupt<T: 'static>(store: &mut Store<T>, requested: &Arc<AtomicBool>) {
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
