//! Original independent zero-import recursive caller, MIT OR Apache-2.0.
use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::incoming_borrow_nested_rust::storage::{Counter, Packet, Report, View, statistics};
struct Consumer;
fn views<'a>(owner: &'a Counter, scope: u32, value: u64, label: &str) -> Option<Vec<View<'a>>> {
    let shape = scope % 4;
    if shape == 0 {
        return None;
    }
    let count = if shape == 1 {
        0
    } else if shape == 2 {
        1
    } else {
        2
    };
    Some(
        (0..count)
            .map(|i| {
                let variant = ((scope / 4) + i) % 4;
                View {
                    first: owner,
                    rest: (0..variant).map(|_| owner).collect(),
                    maybe: if variant == 0 { None } else { Some(owner) },
                    outcome: if variant == 1 {
                        Err(format!("{label}:error"))
                    } else {
                        Ok(owner)
                    },
                    pair: (owner, format!("{label}:pair")),
                    value,
                    label: format!("{label}:view-{i}"),
                }
            })
            .collect(),
    )
}
fn packet<'a>(owner: &'a Counter, scope: u32, value: u64, label: String) -> Packet<'a> {
    Packet {
        anchor: owner,
        payload: views(owner, scope, value, &label),
        value,
        label,
    }
}
fn count(scope: u32) -> u32 {
    let mut n = 1;
    let shape = scope % 4;
    let size = if shape < 2 {
        0
    } else if shape == 2 {
        1
    } else {
        2
    };
    for i in 0..size {
        let v = ((scope / 4) + i) % 4;
        n += 2 + v + u32::from(v != 0) + u32::from(v != 1)
    }
    n
}
fn start<'a>(
    owner: &'a Counter,
    scope: u32,
    value: u64,
    label: String,
    ticket: u32,
    fail: bool,
    error: bool,
    mode: u32,
) -> Pin<Box<dyn Future<Output = Result<Report, String>> + 'a>> {
    let packet = packet(owner, scope, value, label);
    if mode == 1 && ticket == 20 {
        Box::pin(run_alt(packet, ticket, fail, error))
    } else {
        Box::pin(run(packet, ticket, fail, error))
    }
}
fn check(
    reply: Result<Report, String>,
    scope: u32,
    id: u32,
    value: u64,
    address: u64,
    label: &str,
    ticket: u32,
    fail: bool,
    error: bool,
) {
    if fail {
        assert_eq!(reply.err().unwrap(), label);
        return;
    }
    if error {
        assert_eq!(reply.err().unwrap(), format!("caught-source-{ticket}"));
        return;
    }
    let report = reply.unwrap();
    assert_eq!(
        (report.identity, report.value, report.address),
        (id, value, address)
    );
    assert_eq!(report.label, format!("{label}✓"));
    let shape = scope % 4;
    let n = if shape < 2 {
        0
    } else if shape == 2 {
        1
    } else {
        2
    };
    let mut expected = (0..n)
        .map(|i| (value, format!("{label}:view-{i}")))
        .collect::<Vec<_>>();
    expected.push((value, format!("tail-{label}")));
    assert_eq!(report.items, expected);
}
impl Guest for Consumer {
    async fn exercise(scope: u32, mode: u32) -> (u32, u32) {
        assert!(mode <= 1);
        let initial = statistics();
        assert_eq!(initial.live, 0);
        let values = [
            [u64::MAX, 1u64 << 63, 9007199254740993, 0, 29][scope as usize % 5],
            [
                u64::MAX - 17,
                (1u64 << 63) + 11,
                9007199254740995,
                1,
                88,
                1024,
                57,
            ][scope as usize % 7],
        ];
        let caller_a = Counter::new(values[0]);
        let caller_b = Counter::new(values[1]);
        let ids = [caller_a.identity(), caller_b.identity()];
        let addresses = [caller_a.address(), caller_b.address()];
        assert_ne!(ids[0], ids[1]);
        assert_ne!(addresses[0], addresses[1]);
        let labels = [
            format!("nested-rust-λ𝄞-\0-{scope}-10"),
            format!("nested-rust-λ𝄞-\0-{scope}-20"),
        ];
        let fail = [scope % 11 == 0, scope % 13 == 0];
        let error = [scope % 3 == 1, scope % 7 == 2];
        let mut a = start(
            &caller_a,
            scope,
            values[0],
            labels[0].clone(),
            10,
            fail[0],
            error[0],
            mode,
        );
        let mut b = start(
            &caller_b,
            scope,
            values[1],
            labels[1].clone(),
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
            if queued(10) && queued(20) {
                assert_eq!(
                    (now.started, now.returned),
                    (initial.started, initial.returned)
                );
                for (ticket, value) in [(10, values[0]), (20, values[1])] {
                    for leaf in 0..count(scope) {
                        assert_eq!(
                            retained(ticket, leaf),
                            Ok(value),
                            "saved incoming leaf was not active before first release"
                        );
                    }
                }
                if gate() {
                    return Poll::Ready(());
                }
            }
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await;
        let first = if scope % 2 == 0 { 10 } else { 20 };
        assert!(signal(first));
        assert!(!signal(first));
        if scope % 2 == 0 {
            check(
                a.await,
                scope,
                ids[0],
                values[0],
                addresses[0],
                &labels[0],
                10,
                fail[0],
                error[0],
            );
            assert_eq!(statistics().live, 2);
            assert_eq!(
                (caller_a.read(), caller_a.address()),
                (values[0], addresses[0])
            );
            for i in 0..count(scope) {
                assert_eq!(retained(10, i), Err("expired".into()));
            }
            drop(caller_a);
            let middle = statistics();
            assert_eq!(middle.live, 1);
            assert_eq!(
                (middle.started, middle.returned),
                (initial.started, initial.returned)
            );
            assert!(!queued(10));
            assert!(!signal(10));
            assert!(queued(20));
            for leaf in 0..count(scope) {
                assert_eq!(retained(20, leaf), Ok(values[1]));
            }
            assert!(gate());
            assert!(signal(20));
            assert!(!signal(20));
            check(
                b.await,
                scope,
                ids[1],
                values[1],
                addresses[1],
                &labels[1],
                20,
                fail[1],
                error[1],
            );
            assert_eq!(
                (caller_b.read(), caller_b.address()),
                (values[1], addresses[1])
            );
            for i in 0..count(scope) {
                assert_eq!(retained(20, i), Err("expired".into()));
            }
            drop(caller_b);
        } else {
            check(
                b.await,
                scope,
                ids[1],
                values[1],
                addresses[1],
                &labels[1],
                20,
                fail[1],
                error[1],
            );
            assert_eq!(statistics().live, 2);
            assert_eq!(
                (caller_b.read(), caller_b.address()),
                (values[1], addresses[1])
            );
            for i in 0..count(scope) {
                assert_eq!(retained(20, i), Err("expired".into()));
            }
            drop(caller_b);
            let middle = statistics();
            assert_eq!(middle.live, 1);
            assert_eq!(
                (middle.started, middle.returned),
                (initial.started, initial.returned)
            );
            assert!(!queued(20));
            assert!(!signal(20));
            assert!(queued(10));
            for leaf in 0..count(scope) {
                assert_eq!(retained(10, leaf), Ok(values[0]));
            }
            assert!(gate());
            assert!(signal(10));
            assert!(!signal(10));
            check(
                a.await,
                scope,
                ids[0],
                values[0],
                addresses[0],
                &labels[0],
                10,
                fail[0],
                error[0],
            );
            assert_eq!(
                (caller_a.read(), caller_a.address()),
                (values[0], addresses[0])
            );
            for i in 0..count(scope) {
                assert_eq!(retained(10, i), Err("expired".into()));
            }
            drop(caller_a);
        }
        let end = statistics();
        assert_eq!(end.live, 0);
        assert_eq!(
            (
                end.opened - initial.opened,
                end.dropped - initial.dropped,
                end.started - initial.started,
                end.returned - initial.returned
            ),
            (2, 2, 0, 0)
        );
        (2, 2)
    }
}
export!(Consumer);
