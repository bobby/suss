//! Original standalone ownership oracle, MIT OR Apache-2.0.
//! Canonical glue comes from pinned wit-bindgen 0.61.1.
use std::sync::atomic::{AtomicU32, Ordering};
wit_bindgen::generate!({path:"../api.wit",world:"rust-provider"});
use exports::test::standalone_owned::storage::{Guest as StorageGuest, GuestCounter};
static OPENED: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
static LIVE: AtomicU32 = AtomicU32::new(0);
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
    fn address(&self) -> u32 {
        (self as *const CounterState) as usize as u32
    }
}
impl StorageGuest for Provider {
    type Counter = CounterState;
}
impl Guest for Provider {
    fn statistics() -> (u32, u32, u32) {
        (
            OPENED.load(Ordering::Relaxed),
            DROPPED.load(Ordering::Relaxed),
            LIVE.load(Ordering::Relaxed),
        )
    }
}
export!(Provider);
