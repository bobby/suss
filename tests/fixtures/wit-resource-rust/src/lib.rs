//! Original independent oracle. Canonical resource glue comes from wit-bindgen.
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};
wit_bindgen::generate!({ path: "api.wit", world: "rust-provider" });
use exports::fixture::rust_resources::provider::{
    Bundle, Counter, CounterBorrow, Counters, Guest, GuestCounter, GuestOther,
};

static CALLS: AtomicU32 = AtomicU32::new(0);
static OPENED: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
static LIVE: AtomicU32 = AtomicU32::new(0);
static DROP_ORDER: Mutex<Vec<u32>> = Mutex::new(Vec::new());
fn called() {
    CALLS.fetch_add(1, Ordering::Relaxed);
}
fn opened() -> u32 {
    LIVE.fetch_add(1, Ordering::Relaxed);
    OPENED.fetch_add(1, Ordering::Relaxed) + 1
}
fn dropped(id: u32) {
    assert!(LIVE.fetch_sub(1, Ordering::Relaxed) > 0);
    DROPPED.fetch_add(1, Ordering::Relaxed);
    DROP_ORDER.lock().unwrap().push(id);
}
struct Oracle;
struct CounterState {
    id: u32,
    value: u64,
}
struct OtherState {
    id: u32,
}
impl Drop for CounterState {
    fn drop(&mut self) {
        dropped(self.id);
    }
}
impl Drop for OtherState {
    fn drop(&mut self) {
        dropped(self.id);
    }
}
impl GuestCounter for CounterState {
    fn new(value: u64) -> Self {
        called();
        Self {
            id: opened(),
            value,
        }
    }
    fn read(&self) -> u64 {
        called();
        self.value
    }
    fn identity(&self) -> u32 {
        called();
        self.id
    }
    fn echo(value: u64) -> u64 {
        called();
        value
    }
}
impl GuestOther for OtherState {
    fn new() -> Self {
        called();
        Self { id: opened() }
    }
}
impl Guest for Oracle {
    type Counter = CounterState;
    type Other = OtherState;
    fn trap() -> bool {
        called();
        core::arch::wasm32::unreachable()
    }
    fn relay(value: Counter) -> Counter {
        called();
        value
    }
    fn consume(value: Counter) -> u64 {
        called();
        value.get::<CounterState>().value
    }
    fn consume_error(value: Counter) -> Result<u64, String> {
        called();
        Err(format!("typed {}", value.get::<CounterState>().value))
    }
    fn checked(value: Counter, later: u8) -> u64 {
        called();
        value.get::<CounterState>().value + u64::from(later)
    }
    fn pair(left: Counter, right: Counter) -> (u64, u64) {
        called();
        (
            left.get::<CounterState>().value,
            right.get::<CounterState>().value,
        )
    }
    fn mixed(owner: Counter, alias: CounterBorrow<'_>) -> u64 {
        called();
        owner.get::<CounterState>().value ^ alias.get::<CounterState>().value
    }
    fn borrow_pair(left: CounterBorrow<'_>, right: CounterBorrow<'_>) -> (u32, u32) {
        called();
        (
            left.get::<CounterState>().id,
            right.get::<CounterState>().id,
        )
    }
    fn consume_bundle(values: Bundle) -> Vec<u64> {
        called();
        let mut result = vec![values.primary.get::<CounterState>().value];
        result.extend(
            values
                .extras
                .iter()
                .map(|value| value.get::<CounterState>().value),
        );
        result
    }
    fn statistics() -> Counters {
        Counters {
            calls: CALLS.load(Ordering::Relaxed),
            opened: OPENED.load(Ordering::Relaxed),
            dropped: DROPPED.load(Ordering::Relaxed),
            live: LIVE.load(Ordering::Relaxed),
            drop_order: DROP_ORDER.lock().unwrap().clone(),
        }
    }
}
export!(Oracle);
