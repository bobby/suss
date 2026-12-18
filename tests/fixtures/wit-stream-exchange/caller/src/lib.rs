//! Original Suss SDK interoperability fixture, MIT OR Apache-2.0.
use core::future::{Future, poll_fn};
use core::pin::pin;
use core::task::Poll;
wit_bindgen::generate!({path:"../api.wit",world:"rust-caller"});

struct Caller;
impl Guest for Caller {
    async fn exercise(scope: u32, count: u32) -> (u64, u32, u32) {
        assert!(count <= 16);
        let start = u64::MAX - (u64::from(scope) << 12);
        let values: Vec<_> = (0..count).map(|i| start - u64::from(i)).collect();
        let (mut writer, reader) = wit_stream::new::<u64>();
        let mut pending = 0;
        let mut peer = pin!(api::exchange(reader));
        let mut send = pin!(async move {
            assert!(writer.write_all(values).await.is_empty());
            drop(writer);
        });
        let mut sent = false;
        let mut incoming = None;
        let mut output = poll_fn(|cx| {
            if !sent {
                match send.as_mut().poll(cx) {
                    Poll::Pending => pending += 1,
                    Poll::Ready(()) => sent = true,
                }
            }
            if incoming.is_none() {
                if let Poll::Ready(value) = peer.as_mut().poll(cx) {
                    incoming = Some(value);
                }
            }
            if sent && incoming.is_some() {
                Poll::Ready(incoming.take().unwrap())
            } else {
                Poll::Pending
            }
        })
        .await;
        // One-element buffers force partial writes for longer chunks.
        for i in 0..count {
            assert_eq!(output.next().await, Some(start - u64::from(i)));
        }
        assert_eq!(output.next().await, None);
        (start, count, pending)
    }
}
export!(Caller);
