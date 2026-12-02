//! Original independent recursive incoming-borrow provider, MIT OR Apache-2.0.
use std::sync::atomic::{AtomicU32, Ordering};
wit_bindgen::generate!({path:"../api.wit",world:"rust-provider"});
use exports::test::incoming_borrow_nested_rust::storage::{
    CounterBorrow, Counters, Guest, GuestCounter, Packet, Report,
};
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
fn physical(counter: &CounterBorrow<'_>) -> (u32, u64, u64) {
    let state = counter.get::<CounterState>();
    (
        state.id,
        state.value,
        state as *const CounterState as usize as u64,
    )
}
fn leaves(packet: &Packet<'_>) -> Vec<(u32, u64, u64)> {
    let anchor = physical(&packet.anchor);
    assert_eq!(packet.value, anchor.1);
    assert!(packet.label.contains("λ𝄞") && packet.label.contains('\0'));
    let mut all = vec![anchor];
    if let Some(views) = &packet.payload {
        for view in views {
            all.push(physical(&view.first));
            for counter in &view.rest {
                all.push(physical(counter));
            }
            if let Some(counter) = &view.maybe {
                all.push(physical(counter));
            }
            match &view.outcome {
                Ok(counter) => all.push(physical(counter)),
                Err(label) => assert!(label.starts_with(&packet.label)),
            }
            all.push(physical(&view.pair.0));
            assert!(view.pair.1.starts_with(&packet.label));
            assert_eq!(view.value, packet.value);
            assert!(view.label.starts_with(&packet.label));
        }
    }
    assert!(all.iter().all(|v| *v == anchor));
    all
}
async fn gather(packet: Packet<'_>, ticket: u32, fail: bool) -> Result<Report, String> {
    let before = leaves(&packet);
    STARTED.fetch_add(1, Ordering::Relaxed);
    assert!(wait(ticket).await);
    RETURNED.fetch_add(1, Ordering::Relaxed);
    assert_eq!(leaves(&packet), before);
    if fail {
        return Err(packet.label);
    }
    let items = packet.payload.as_ref().map_or_else(Vec::new, |v| {
        v.iter().map(|x| (x.value, x.label.clone())).collect()
    });
    Ok(Report {
        identity: before[0].0,
        value: before[0].1,
        address: before[0].2,
        label: packet.label,
        items,
    })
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
    fn address(&self) -> u64 {
        self as *const Self as usize as u64
    }
    async fn inspect(
        &self,
        packet: Packet<'_>,
        ticket: u32,
        fail: bool,
        _source_error: bool,
    ) -> Result<Report, String> {
        let before = (self.id, self.value, self as *const Self as usize as u64);
        assert_eq!(physical(&packet.anchor), before);
        let reply = gather(packet, ticket, fail).await;
        assert_eq!(
            (self.id, self.value, self as *const Self as usize as u64),
            before
        );
        reply
    }
    async fn gather(
        packet: Packet<'_>,
        ticket: u32,
        fail: bool,
        _source_error: bool,
    ) -> Result<Report, String> {
        gather(packet, ticket, fail).await
    }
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
