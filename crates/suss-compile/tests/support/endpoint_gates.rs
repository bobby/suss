//! Native test producers. Only the independent host can release a blocked copy.
use std::{
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use wasmtime::{
    StoreContextMut,
    component::{Destination, FutureProducer, StreamProducer, StreamResult, VecBuffer},
};

#[derive(Default)]
pub(crate) struct State {
    waker: Option<Waker>,
    pub(crate) released: bool,
    cancelled: bool,
    pub(crate) delivered: bool,
    pub(crate) injected_failures: u32,
    pub(crate) deliver_on_cancel: bool,
}
#[derive(Default, Clone)]
pub(crate) struct Gate(pub(crate) Arc<Mutex<State>>);
impl Gate {
    pub(crate) fn pending(&self) -> bool {
        self.0.lock().unwrap().waker.is_some()
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }
    pub(crate) fn release(&self) -> wasmtime::Result<()> {
        let waker = {
            let mut s = self.0.lock().unwrap();
            wasmtime::ensure!(
                !s.released && !s.cancelled && !s.delivered,
                "invalid producer release"
            );
            s.released = true;
            s.waker
                .take()
                .ok_or_else(|| wasmtime::Error::msg("producer never suspended"))?
        };
        waker.wake();
        Ok(())
    }
}
pub(crate) struct Producer<T>(pub(crate) Gate, pub(crate) Option<T>);
impl<T: Unpin + Send + 'static> FutureProducer<()> for Producer<T> {
    type Item = T;
    fn poll_produce(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        _: StoreContextMut<'_, ()>,
        finish: bool,
    ) -> Poll<wasmtime::Result<Option<T>>> {
        let Producer(gate, payload) = self.get_mut();
        let mut state = gate.0.lock().unwrap();
        if state.cancelled || state.delivered {
            return Poll::Ready(Err(wasmtime::Error::msg(
                "producer polled twice after completion",
            )));
        }
        if finish {
            if state.waker.is_none() || state.released {
                return Poll::Ready(Err(wasmtime::Error::msg(
                    "cancellation did not retire a pending producer",
                )));
            }
            state.cancelled = true;
            state.waker = None;
            if state.deliver_on_cancel {
                state.delivered = true;
                Poll::Ready(Ok(payload.take()))
            } else {
                Poll::Ready(Ok(None))
            }
        } else if state.released {
            if payload.is_none() {
                state.injected_failures += 1;
                return Poll::Ready(Err(wasmtime::Error::msg("injected typed producer failure")));
            }
            state.delivered = true;
            Poll::Ready(Ok(payload.take()))
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

pub(crate) async fn wait_until<T>(
    mut call: Pin<&mut impl Future<Output = wasmtime::Result<T>>>,
    ready: impl Fn() -> bool,
) -> wasmtime::Result<()> {
    poll_fn(|cx| {
        if let Poll::Ready(returned) = call.as_mut().poll(cx) {
            return Poll::Ready(returned.and_then(|_| {
                Err(wasmtime::Error::msg(
                    "call returned while a producer was still gated",
                ))
            }));
        }
        if ready() {
            return Poll::Ready(Ok(()));
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

impl<T: Unpin + Send + Sync + 'static> StreamProducer<()> for Producer<Vec<T>> {
    type Item = T;
    type Buffer = VecBuffer<T>;
    fn poll_produce<'a>(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        store: StoreContextMut<'a, ()>,
        mut dst: Destination<'a, T, Self::Buffer>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        FutureProducer::poll_produce(self, cx, store, finish).map_ok(|items| {
            if let Some(items) = items {
                dst.set_buffer(items.into());
                StreamResult::Dropped
            } else {
                StreamResult::Cancelled
            }
        })
    }
}
