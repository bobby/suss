//! Original independent Rust caller with pinned wit-bindgen async imports.
//! `gate` belongs to this test caller world, never to the generated Suss world.
use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};
wit_bindgen::generate!({ path: "api.wit", world: "rust-consumer" });
struct Consumer;
impl Guest for Consumer {
    async fn exercise(distinct: bool) -> (u32, u32, u32) {
        let before = peek();
        let mut a = pin!(run(11));
        let mut b = pin!(async {
            if distinct {
                run_alt(29).await
            } else {
                run(29).await
            }
        });
        let (mut av, mut bv, mut snapshot) = (None, None, None);
        poll_fn(|cx| {
            if av.is_none() {
                if let Poll::Ready(value) = a.as_mut().poll(cx) {
                    av = Some(value);
                }
            }
            if bv.is_none() {
                if let Poll::Ready(value) = b.as_mut().poll(cx) {
                    bv = Some(value);
                }
            }
            if snapshot.is_none() {
                assert!(
                    av.is_none() && bv.is_none(),
                    "both Suss invocations must suspend"
                );
                let current = peek();
                assert!(current >= before && current <= before + 2);
                if current == before + 2 && gate() {
                    snapshot = Some(current);
                } else {
                    // Actual native polling happens after lowering these imports.
                    // Retry this readiness handshake without releasing either call.
                    cx.waker().wake_by_ref();
                }
            }
            if let (Some(a), Some(b), Some(snapshot)) = (av, bv, snapshot) {
                assert_eq!(a, 111);
                assert_eq!(b, if distinct { 229 } else { 129 });
                assert_eq!(snapshot, before + 2);
                Poll::Ready((a, b, snapshot))
            } else {
                Poll::Pending
            }
        })
        .await
    }
}
export!(Consumer);
