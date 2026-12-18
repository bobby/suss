//! Original Suss future-reader interoperability fixture, MIT OR Apache-2.0.
use core::future::{Future, IntoFuture, poll_fn};
use core::pin::pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::Poll;
wit_bindgen::generate!({path:"../api.wit",world:"rust-caller"});
static FALLBACKS: AtomicU32 = AtomicU32::new(0);
fn fallback() -> u64 {
    FALLBACKS.fetch_add(1, Ordering::SeqCst);
    u64::MAX - 31
}
struct Caller;
impl Guest for Caller {
    async fn exercise(scope: u32, abandon: bool) -> u64 {
        let before = FALLBACKS.load(Ordering::SeqCst);
        let closes = api::closes();
        let value = u64::MAX - u64::from(scope);
        let (writer, reader) = wit_future::new::<u64>(fallback);
        let result = if abandon {
            assert_eq!(api::abandon(reader), closes + 1);
            assert!(api::stale());
            assert!(api::stale());
            let error = writer.write(value).await.unwrap_err();
            assert_eq!(error.value, value);
            error.value
        } else {
            let reader = api::echo(reader);
            assert!(api::stale());
            assert!(api::stale());
            assert_eq!(api::closes(), closes);
            let mut write = pin!(writer.write(value));
            let mut read = pin!(reader.into_future());
            let (mut sent, mut got, mut pending) = (false, None, 0);
            let result = poll_fn(|cx| {
                if !sent {
                    match write.as_mut().poll(cx) {
                        Poll::Ready(result) => {
                            result.unwrap();
                            sent = true
                        }
                        Poll::Pending => pending += 1,
                    }
                }
                if got.is_none() {
                    match read.as_mut().poll(cx) {
                        Poll::Ready(value) => got = Some(value),
                        Poll::Pending => (),
                    }
                }
                if sent && got.is_some() {
                    Poll::Ready(got.take().unwrap())
                } else {
                    Poll::Pending
                }
            })
            .await;
            assert!(pending >= 1);
            result
        };
        assert_eq!(result, value);
        assert_eq!(FALLBACKS.load(Ordering::SeqCst), before);
        assert_eq!(api::closes(), closes + u32::from(abandon));
        result
    }
}
export!(Caller);
