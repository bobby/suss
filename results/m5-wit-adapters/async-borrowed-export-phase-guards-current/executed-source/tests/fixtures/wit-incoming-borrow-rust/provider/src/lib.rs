//! Original independent incoming asynchronous borrow oracle, MIT OR Apache-2.0.
//! Generated canonical glue is pinned wit-bindgen 0.61.1, not Suss adapters.
use std::sync::atomic::{AtomicU32, Ordering};
wit_bindgen::generate!({ path: "../api.wit", world: "rust-provider" });
use exports::test::incoming_borrow_rust::storage::{Counters, Guest, GuestCounter};

static OPENED: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
static LIVE: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicU32 = AtomicU32::new(0);
static RETURNED: AtomicU32 = AtomicU32::new(0);

struct Provider;
struct CounterState {
    id: u32,
    value: u64,
}
impl Drop for CounterState {
    fn drop(&mut self) {
        assert!(LIVE.fetch_sub(1, Ordering::Relaxed) > 0);
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}
impl GuestCounter for CounterState {
    fn new(value: u64) -> Self {
        LIVE.fetch_add(1, Ordering::Relaxed);
        Self {
            id: OPENED.fetch_add(1, Ordering::Relaxed) + 1,
            value,
        }
    }
    fn read(&self) -> u64 {
        self.value
    }
    fn identity(&self) -> u32 {
        self.id
    }
    async fn inspect(
        &self,
        ticket: u32,
        label: String,
        fail: bool,
    ) -> Result<(u32, u64, String), String> {
        let before = (self.id, self.value, self as *const Self as usize);
        let label_before = label.clone();
        suspend(ticket).await;
        assert_eq!((self.id, self.value, self as *const Self as usize), before);
        assert_eq!(label, label_before);
        assert!(label.contains("λ𝄞") && label.contains('\0'));
        if fail {
            Err(label)
        } else {
            Ok((self.id, self.value, label))
        }
    }
}
async fn suspend(ticket: u32) {
    STARTED.fetch_add(1, Ordering::Relaxed);
    assert!(wait(ticket).await);
    RETURNED.fetch_add(1, Ordering::Relaxed);
}
impl Guest for Provider {
    type Counter = CounterState;
    fn statistics() -> Counters {
        Counters {
            opened: OPENED.load(Ordering::Relaxed),
            dropped: DROPPED.load(Ordering::Relaxed),
            live: LIVE.load(Ordering::Relaxed),
            started: STARTED.load(Ordering::Relaxed),
            returned: RETURNED.load(Ordering::Relaxed),
        }
    }
}
export!(Provider);
