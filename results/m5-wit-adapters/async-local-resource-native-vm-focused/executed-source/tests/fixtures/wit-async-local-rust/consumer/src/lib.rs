//! Independent caller of Source-defined resources, MIT OR Apache-2.0.
use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use service::{Counter, Packet, Report, queued, retained, signal, statistics};
struct Consumer;
fn packet<'a>(owner: &'a Counter, scope: u32, value: u64, label: &str) -> Packet<'a> {
    Packet {
        anchor: owner,
        leaves: (0..scope % 5)
            .map(|i| (i % 2 == 0).then_some(owner))
            .collect(),
        tag: if scope % 2 == 0 {
            Ok((owner, label.into()))
        } else {
            Err(label.into())
        },
        value,
        label: label.into(),
    }
}
fn leaves(scope: u32, mode: u32) -> u32 {
    1 + (scope % 5 + 1) / 2 + u32::from(scope % 2 == 0) + u32::from(mode % 2 == 0)
}
fn start<'a>(
    owner: &'a Counter,
    scope: u32,
    value: u64,
    label: &str,
    ticket: u32,
    fail: bool,
    error: bool,
    mode: u32,
) -> Pin<Box<dyn Future<Output = Result<Report, String>> + 'a>> {
    let packet = packet(owner, scope, value, label);
    if mode % 2 == 0 {
        Box::pin(owner.inspect(packet, ticket, fail, error))
    } else {
        Box::pin(Counter::gather(packet, ticket, fail, error))
    }
}
fn check(
    reply: Result<Report, String>,
    id: u32,
    value: u64,
    label: &str,
    count: u32,
    fail: bool,
    error: bool,
) {
    if fail {
        assert_eq!(reply.err().unwrap(), format!("typed:{label}"));
        return;
    }
    if error {
        assert_eq!(reply.err().unwrap(), format!("caught:{label}"));
        return;
    }
    let report = reply.unwrap();
    assert_eq!((report.identity, report.value), (id, value));
    assert_eq!(report.label, format!("{label}✓"));
    assert_eq!(report.items, vec![(value, label.into()); count as usize]);
}
fn active(ticket: u32, value: u64, label: &str, count: u32) {
    for leaf in 0..count {
        assert_eq!(retained(ticket, leaf), Ok((value, label.into())));
    }
}
fn expired(ticket: u32, count: u32) {
    for leaf in 0..count {
        assert_eq!(retained(ticket, leaf), Err("expired".into()));
    }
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
            format!("local-rust-left:{scope}:λ🦀\0é"),
            format!("local-rust-right:{scope}:雪\0✓"),
        ];
        let a_owner = Counter::new(values[0], &labels[0]);
        let b_owner = Counter::new(values[1], &labels[1]);
        let ids = [a_owner.identity(), b_owner.identity()];
        assert_ne!(ids[0], ids[1]);
        assert_eq!(a_owner.read(), (values[0], labels[0].clone()));
        assert_eq!(b_owner.read(), (values[1], labels[1].clone()));
        let fail = [scope % 3 == 1, (scope + 1) % 3 == 1];
        let error = [scope % 3 == 2, (scope + 1) % 3 == 2];
        let counts = [leaves(scope, mode), leaves(scope + 1, mode)];
        let mut a = start(
            &a_owner, scope, values[0], &labels[0], 10, fail[0], error[0], mode,
        );
        let mut b = start(
            &b_owner,
            scope + 1,
            values[1],
            &labels[1],
            20,
            fail[1],
            error[1],
            mode,
        );
        poll_fn(|cx| {
            assert!(a.as_mut().poll(cx).is_pending());
            assert!(b.as_mut().poll(cx).is_pending());
            let now = statistics();
            assert_eq!(now.live, 2);
            if now.started == initial.started + 2 && (mode < 2 || (queued(10) && queued(20))) {
                active(10, values[0], &labels[0], counts[0]);
                active(20, values[1], &labels[1], counts[1]);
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
            check(
                a.await,
                ids[0],
                values[0],
                &labels[0],
                counts[0],
                fail[0],
                error[0],
            );
            expired(10, counts[0]);
            assert_eq!(a_owner.read(), (values[0], labels[0].clone()));
            assert_eq!(statistics().live, 2);
            drop(a_owner);
            assert_eq!(statistics().live, 1);
            assert_eq!(statistics().dropped, initial.dropped + 1);
            assert_eq!(statistics().returned, initial.returned + 1);
            active(20, values[1], &labels[1], counts[1]);
            poll_fn(|cx| {
                assert!(b.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            assert!(gate());
            if mode >= 2 {
                assert!(signal(20));
            }
            check(
                b.await,
                ids[1],
                values[1],
                &labels[1],
                counts[1],
                fail[1],
                error[1],
            );
            expired(20, counts[1]);
            assert_eq!(b_owner.read(), (values[1], labels[1].clone()));
            drop(b_owner);
        } else {
            if mode >= 2 {
                assert!(signal(20));
            }
            check(
                b.await,
                ids[1],
                values[1],
                &labels[1],
                counts[1],
                fail[1],
                error[1],
            );
            expired(20, counts[1]);
            assert_eq!(b_owner.read(), (values[1], labels[1].clone()));
            assert_eq!(statistics().live, 2);
            drop(b_owner);
            assert_eq!(statistics().live, 1);
            assert_eq!(statistics().dropped, initial.dropped + 1);
            assert_eq!(statistics().returned, initial.returned + 1);
            active(10, values[0], &labels[0], counts[0]);
            poll_fn(|cx| {
                assert!(a.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            assert!(gate());
            if mode >= 2 {
                assert!(signal(10));
            }
            check(
                a.await,
                ids[0],
                values[0],
                &labels[0],
                counts[0],
                fail[0],
                error[0],
            );
            expired(10, counts[0]);
            assert_eq!(a_owner.read(), (values[0], labels[0].clone()));
            drop(a_owner);
        }
        let end = statistics();
        assert_eq!(end.live, 0);
        assert_eq!(end.opened, initial.opened + 2);
        assert_eq!(end.dropped, initial.dropped + 2);
        assert_eq!(end.started, initial.started + 2);
        assert_eq!(end.returned, initial.returned + 2);
        counts[0] + counts[1]
    }
}
export!(Consumer);
