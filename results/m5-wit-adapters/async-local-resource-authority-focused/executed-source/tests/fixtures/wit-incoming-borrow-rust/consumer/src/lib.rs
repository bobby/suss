//! Independent incoming-borrow caller, MIT OR Apache-2.0.
//! The caller retains ownership while two async callee scopes suspend.
use std::{
    future::{Future, poll_fn},
    task::Poll,
};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::incoming_borrow_rust::storage::statistics;
struct Consumer;
fn check(
    reply: Result<(u32, u64, String), String>,
    id: u32,
    value: u64,
    label: &str,
    fail: bool,
    source_error: bool,
    ticket: u32,
) {
    if fail {
        assert_eq!(reply.err().unwrap(), label);
    } else if source_error {
        assert_eq!(reply.err().unwrap(), format!("caught-source-{ticket}"));
    } else {
        assert_eq!(reply.unwrap(), (id, value, label.to_owned()));
    }
}
impl Guest for Consumer {
    async fn exercise(scope: u32) -> (u32, u32) {
        let initial = statistics();
        assert_eq!(initial.live, 0);
        let values = [
            [u64::MAX, 1 << 63, 9007199254740993, 0, 29][scope as usize % 5],
            [
                u64::MAX - 17,
                (1 << 63) + 11,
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
        assert_ne!(ids[0], ids[1]);
        let labels = [
            format!("incoming-rust-λ𝄞-\0-{scope}-10"),
            format!("incoming-rust-λ𝄞-\0-{scope}-20"),
        ];
        let fail = [scope % 11 == 0, scope % 13 == 0];
        let source_error = [scope % 3 == 1, scope % 7 == 2];
        // Owned boxes let each completed future drop its borrow before its caller owner
        // is explicitly disposed, while the independent sibling future remains pinned.
        let mut a = Box::pin(run(
            &caller_a,
            10,
            labels[0].clone(),
            fail[0],
            source_error[0],
        ));
        let mut b = Box::pin(run_alt(
            &caller_b,
            20,
            labels[1].clone(),
            fail[1],
            source_error[1],
        ));
        poll_fn(|cx| {
            assert!(a.as_mut().poll(cx).is_pending());
            assert!(b.as_mut().poll(cx).is_pending());
            let now = statistics();
            assert_eq!(now.live, 2);
            if now.started == initial.started + 2 && gate() {
                Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await;
        if scope % 2 == 0 {
            check(
                a.await,
                ids[0],
                values[0],
                &labels[0],
                fail[0],
                source_error[0],
                10,
            );
            assert_eq!(statistics().live, 2);
            assert_eq!(caller_a.read(), values[0]);
            assert_eq!(retained(10), Err("expired".into()));
            drop(caller_a);
            let middle = statistics();
            assert_eq!(middle.live, 1);
            assert_eq!(middle.returned, initial.returned + 1);
            assert!(gate());
            check(
                b.await,
                ids[1],
                values[1],
                &labels[1],
                fail[1],
                source_error[1],
                20,
            );
            assert_eq!(caller_b.read(), values[1]);
            assert_eq!(retained(20), Err("expired".into()));
            drop(caller_b);
        } else {
            check(
                b.await,
                ids[1],
                values[1],
                &labels[1],
                fail[1],
                source_error[1],
                20,
            );
            assert_eq!(statistics().live, 2);
            assert_eq!(caller_b.read(), values[1]);
            assert_eq!(retained(20), Err("expired".into()));
            drop(caller_b);
            let middle = statistics();
            assert_eq!(middle.live, 1);
            assert_eq!(middle.returned, initial.returned + 1);
            assert!(gate());
            check(
                a.await,
                ids[0],
                values[0],
                &labels[0],
                fail[0],
                source_error[0],
                10,
            );
            assert_eq!(caller_a.read(), values[0]);
            assert_eq!(retained(10), Err("expired".into()));
            drop(caller_a);
        }
        let end = statistics();
        assert_eq!(end.live, 0);
        assert_eq!(end.opened - initial.opened, 2);
        assert_eq!(end.dropped - initial.dropped, 2);
        assert_eq!(end.started - initial.started, 2);
        assert_eq!(end.returned - initial.returned, 2);
        (2, 2)
    }
}
export!(Consumer);
