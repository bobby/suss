//! Original Suss pinned SDK future control, MIT OR Apache-2.0.
use core::future::{Future, IntoFuture, poll_fn};
use core::pin::pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::Poll;
use wit_bindgen::rt::async_support::{FutureReader, FutureWriteCancel, FutureWriter};
wit_bindgen::generate!({path:"../api.wit",world:"control"});
static FALLBACKS: AtomicU32 = AtomicU32::new(0);
fn fallback() -> u64 {
    FALLBACKS.fetch_add(1, Ordering::SeqCst);
    u64::MAX - 31
}
async fn rendezvous(
    writer: FutureWriter<u64>,
    reader: FutureReader<u64>,
    value: u64,
) -> (u64, u32, u32) {
    let mut write = pin!(writer.write(value));
    let mut read = pin!(reader.into_future());
    let (mut sent, mut got, mut wp, mut rp) = (false, None, 0, 0);
    poll_fn(|cx| {
        if !sent {
            match write.as_mut().poll(cx) {
                Poll::Ready(result) => {
                    result.unwrap();
                    sent = true
                }
                Poll::Pending => wp += 1,
            }
        }
        if got.is_none() {
            match read.as_mut().poll(cx) {
                Poll::Ready(value) => got = Some(value),
                Poll::Pending => rp += 1,
            }
        }
        if sent && got.is_some() {
            Poll::Ready((got.take().unwrap(), wp, rp))
        } else {
            Poll::Pending
        }
    })
    .await
}
struct Control;
impl Guest for Control {
    async fn receive(value: FutureReader<u64>) -> u64 {
        value.await
    }
    async fn exercise(scope: u32, mode: u32) -> Outcome {
        assert!(mode < 6);
        let before = FALLBACKS.load(Ordering::SeqCst);
        let value = u64::MAX - u64::from(scope);
        let (writer, reader) = wit_future::new::<u64>(fallback);
        let (result, wp, rp) = match mode {
            0 => rendezvous(writer, reader, value).await,
            1 => {
                drop(writer);
                (reader.await, 0, 0)
            }
            2 => {
                drop(reader);
                let error = writer.write(value).await.unwrap_err();
                assert_eq!(error.value, value);
                (error.value, 0, 0)
            }
            3 | 4 => {
                let mut pending = pin!(writer.write(value));
                let mut count = 0;
                if mode == 4 {
                    poll_fn(|cx| {
                        assert!(pending.as_mut().poll(cx).is_pending());
                        count += 1;
                        Poll::Ready(())
                    })
                    .await;
                }
                let (value, writer) = match pending.as_mut().cancel() {
                    FutureWriteCancel::Cancelled(value, writer) => (value, writer),
                    other => panic!("unexpected cancellation: {other:?}"),
                };
                let (value, wp, rp) = rendezvous(writer, reader, value).await;
                (value, wp + count, rp)
            }
            5 => {
                let mut pending = pin!(reader.into_future());
                let mut count = 0;
                poll_fn(|cx| {
                    assert!(pending.as_mut().poll(cx).is_pending());
                    count += 1;
                    Poll::Ready(())
                })
                .await;
                let reader = pending
                    .as_mut()
                    .cancel()
                    .expect_err("read must cancel before any writer starts");
                let (value, wp, rp) = rendezvous(writer, reader, value).await;
                (value, wp, rp + count)
            }
            _ => unreachable!(),
        };
        let fallbacks = FALLBACKS.load(Ordering::SeqCst) - before;
        assert_eq!(fallbacks, u32::from(mode == 1));
        assert_eq!(result, if mode == 1 { u64::MAX - 31 } else { value });
        if mode == 4 {
            assert!(wp >= 1)
        }
        if mode == 5 {
            assert!(rp >= 1)
        }
        Outcome {
            scope,
            mode,
            value: result,
            write_pending: wp,
            read_pending: rp,
            fallbacks,
        }
    }
}
export!(Control);
