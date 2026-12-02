//! Independent owning caller of Source-defined resources, MIT OR Apache-2.0.
use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use service::{Counter, Packet, queued, retained, signal, statistics};
struct Consumer;
fn parts(scope: u32, value: u64, label: &str) -> Vec<(u64, String)> {
    (0..scope % 5)
        .map(|i| (value.wrapping_sub(u64::from(i)), label.into()))
        .collect()
}
fn packet(owner: Counter, scope: u32, value: u64, label: &str) -> Packet {
    Packet {
        owner: Some(owner),
        value,
        label: label.into(),
        parts: parts(scope, value, label),
    }
}
fn start(packet: Packet, ticket: u32, mode: u32) -> Pin<Box<dyn Future<Output = Packet>>> {
    if mode % 2 == 0 {
        Box::pin(service::relay(packet, ticket))
    } else {
        Box::pin(Counter::relay(packet, ticket))
    }
}
fn check(packet: Packet, scope: u32, id: u32, value: u64, label: &str) -> Counter {
    assert_eq!((packet.value, packet.label.as_str()), (value, label));
    assert_eq!(packet.parts, parts(scope, value, label));
    let owner = packet.owner.expect("Source lost nested owning result");
    assert_eq!(owner.identity(), id);
    assert_eq!(owner.read(), (value, label.into()));
    owner
}
fn active(ticket: u32, value: u64, label: &str) {
    assert_eq!(retained(ticket), Ok((value, label.into())));
}
fn expired(ticket: u32) {
    assert_eq!(retained(ticket), Err("expired".into()));
}
impl Guest for Consumer {
    async fn exercise(scope: u32, mode: u32) -> u32 {
        assert!(mode < 4);
        let initial = statistics();
        assert_eq!(initial.live, 0);
        let values = [
            u64::MAX - u64::from(scope % 5),
            (1u64 << 63) + 7 + u64::from(scope % 7),
        ];
        let labels = [
            format!("local-rust-own-left:{scope}:λ🦀\0é"),
            format!("local-rust-own-right:{scope}:雪\0✓"),
        ];
        let a_owner = Counter::new(values[0], &labels[0]);
        let b_owner = Counter::new(values[1], &labels[1]);
        let ids = [a_owner.identity(), b_owner.identity()];
        assert_ne!(ids[0], ids[1]);
        assert_eq!(a_owner.read(), (values[0], labels[0].clone()));
        assert_eq!(b_owner.read(), (values[1], labels[1].clone()));
        // These moves consume the only Rust wrappers; no handed-off handle is reused.
        let mut a = start(packet(a_owner, scope, values[0], &labels[0]), 10, mode);
        let mut b = start(packet(b_owner, scope + 1, values[1], &labels[1]), 20, mode);
        poll_fn(|cx| {
            assert!(a.as_mut().poll(cx).is_pending());
            assert!(b.as_mut().poll(cx).is_pending());
            let now = statistics();
            assert_eq!(now.live, 2);
            if now.started == initial.started + 2 && (mode < 2 || (queued(10) && queued(20))) {
                active(10, values[0], &labels[0]);
                active(20, values[1], &labels[1]);
                if gate() {
                    return Poll::Ready(());
                }
            }
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await;
        if scope % 2 == 0 {
            if mode >= 2 {
                assert!(signal(10));
            }
            let owner = check(a.await, scope, ids[0], values[0], &labels[0]);
            expired(10);
            assert_eq!(statistics().live, 2);
            drop(owner);
            let now = statistics();
            assert_eq!(now.live, 1);
            assert_eq!(now.dropped, initial.dropped + 1);
            assert_eq!(now.returned, initial.returned + 1);
            active(20, values[1], &labels[1]);
            poll_fn(|cx| {
                assert!(b.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            assert!(gate());
            if mode >= 2 {
                assert!(signal(20));
            }
            let owner = check(b.await, scope + 1, ids[1], values[1], &labels[1]);
            expired(20);
            drop(owner);
        } else {
            if mode >= 2 {
                assert!(signal(20));
            }
            let owner = check(b.await, scope + 1, ids[1], values[1], &labels[1]);
            expired(20);
            assert_eq!(statistics().live, 2);
            drop(owner);
            let now = statistics();
            assert_eq!(now.live, 1);
            assert_eq!(now.dropped, initial.dropped + 1);
            assert_eq!(now.returned, initial.returned + 1);
            active(10, values[0], &labels[0]);
            poll_fn(|cx| {
                assert!(a.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            assert!(gate());
            if mode >= 2 {
                assert!(signal(10));
            }
            let owner = check(a.await, scope, ids[0], values[0], &labels[0]);
            expired(10);
            drop(owner);
        }
        let end = statistics();
        assert_eq!(end.live, 0);
        assert_eq!(end.opened, initial.opened + 2);
        assert_eq!(end.dropped, initial.dropped + 2);
        assert_eq!(end.started, initial.started + 2);
        assert_eq!(end.returned, initial.returned + 2);
        2
    }
}
export!(Consumer);
