//! Original independent async ownership oracle, MIT OR Apache-2.0.
//! Generated canonical glue is pinned wit-bindgen 0.61.1, not Suss adapters.
use std::sync::atomic::{AtomicU32, Ordering};
wit_bindgen::generate!({ path: "../api.wit", world: "rust-provider" });
use exports::test::async_owned::storage::{Counter, Counters, Guest, GuestCounter, Parcel};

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
}
fn physical(owner: &Counter) -> (u32, u64, usize) {
    let state = owner.get::<CounterState>();
    (
        state.id,
        state.value,
        (state as *const CounterState) as usize,
    )
}
async fn suspend(ticket: u32) {
    STARTED.fetch_add(1, Ordering::Relaxed);
    assert!(wait(ticket).await);
    RETURNED.fetch_add(1, Ordering::Relaxed);
}
impl Guest for Provider {
    type Counter = CounterState;
    async fn relay(value: Counter, ticket: u32) -> Counter {
        let before = physical(&value);
        suspend(ticket).await;
        assert_eq!(physical(&value), before);
        value
    }
    async fn consume(value: Counter, ticket: u32, fail: bool) -> Result<u64, String> {
        let before = physical(&value);
        suspend(ticket).await;
        assert_eq!(physical(&value), before);
        let answer = before.1;
        drop(value);
        if fail {
            Err(format!("typed-λ𝄞-{ticket}-{answer}"))
        } else {
            Ok(answer)
        }
    }
    async fn nested(
        value: Option<Vec<Parcel>>,
        ticket: u32,
        fail: bool,
    ) -> Result<Option<Vec<Parcel>>, String> {
        let before: Vec<_> = value
            .iter()
            .flatten()
            .map(|parcel| (physical(&parcel.owner), parcel.info.clone()))
            .collect();
        suspend(ticket).await;
        let after: Vec<_> = value
            .iter()
            .flatten()
            .map(|parcel| (physical(&parcel.owner), parcel.info.clone()))
            .collect();
        assert_eq!(
            before, after,
            "generated Rust future changed physical resource backing"
        );
        if fail {
            drop(value);
            Err(format!("nested-error-λ𝄞-{ticket}"))
        } else {
            Ok(value)
        }
    }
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
