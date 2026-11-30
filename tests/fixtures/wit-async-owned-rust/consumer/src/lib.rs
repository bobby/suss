//! Original independent async caller, MIT OR Apache-2.0.
use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::async_owned::storage::{Counter, statistics};
struct Consumer;

fn packet(
    scope: u32,
    ticket: u32,
    kind: u32,
) -> (Option<Vec<Parcel>>, Vec<(u32, u64, (u64, String))>) {
    if kind == 1 {
        return (Some(vec![]), vec![]);
    }
    if kind == 2 {
        return (None, vec![]);
    }
    let values = [
        [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope as usize % 5],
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
    let mut expected = vec![];
    let packet = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let owner = Counter::new(value);
            let info = (
                value.wrapping_add(17),
                format!("nested-λ𝄞-{ticket}-{index}-{scope}"),
            );
            expected.push((owner.identity(), owner.read(), info.clone()));
            Parcel { owner, info }
        })
        .collect();
    (Some(packet), expected)
}
fn dispose(
    reply: Result<Option<Vec<Parcel>>, String>,
    expected: Vec<(u32, u64, (u64, String))>,
    ticket: u32,
    kind: u32,
    fail: bool,
) {
    if fail {
        assert!(matches!(reply,Err(ref message) if message==&format!("nested-error-λ𝄞-{ticket}")));
        return;
    }
    let packet = reply.unwrap();
    if kind == 2 {
        assert!(packet.is_none());
        return;
    }
    let packet = packet.unwrap();
    assert_eq!(packet.len(), expected.len());
    for (parcel, (id, value, info)) in packet.into_iter().zip(expected) {
        assert_eq!((parcel.owner.identity(), parcel.owner.read()), (id, value));
        assert_eq!(parcel.info, info);
        drop(parcel.owner);
    }
}
impl Guest for Consumer {
    async fn exercise(scope: u32) -> (u32, u32) {
        let initial = statistics();
        assert_eq!(initial.live, 0);
        let kinds = [scope % 3, (scope / 3) % 3];
        let errors = [scope % 11 == 0, scope % 13 == 0];
        let (a_input, a_expected) = packet(scope, 10, kinds[0]);
        let (b_input, b_expected) = packet(scope, 20, kinds[1]);
        let owners = (a_expected.len() + b_expected.len()) as u32;
        let a_owners = a_expected.len() as u32;
        let b_owners = b_expected.len() as u32;
        let mut a = pin!(run(a_input, 10, errors[0]));
        let mut b = pin!(run(b_input, 20, errors[1]));
        poll_fn(|cx| {
            assert!(
                a.as_mut().poll(cx).is_pending(),
                "first Suss export must suspend"
            );
            assert!(
                b.as_mut().poll(cx).is_pending(),
                "second Suss export must suspend"
            );
            let current = statistics();
            assert_eq!(current.live, owners);
            if current.started == initial.started + 2 && gate() {
                Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await;
        if scope % 2 == 0 {
            dispose(a.await, a_expected, 10, kinds[0], errors[0]);
            let middle = statistics();
            assert_eq!(middle.live, b_owners);
            assert_eq!(middle.returned, initial.returned + 1);
            assert!(
                gate(),
                "acknowledge first owner disposal before releasing sibling"
            );
            dispose(b.await, b_expected, 20, kinds[1], errors[1]);
        } else {
            dispose(b.await, b_expected, 20, kinds[1], errors[1]);
            let middle = statistics();
            assert_eq!(middle.live, a_owners);
            assert_eq!(middle.returned, initial.returned + 1);
            assert!(
                gate(),
                "acknowledge first owner disposal before releasing sibling"
            );
            dispose(a.await, a_expected, 10, kinds[0], errors[0]);
        }
        let end = statistics();
        assert_eq!(end.live, 0);
        assert_eq!(end.opened - initial.opened, owners);
        assert_eq!(end.dropped - initial.dropped, owners);
        assert_eq!(end.started - initial.started, 2);
        assert_eq!(end.returned - initial.returned, 2);
        (owners, 2)
    }
}
export!(Consumer);
