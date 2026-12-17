//! Public typed future.read via a real Wasmtime FutureProducer. Original Suss
//! fixture, MIT OR Apache-2.0. A pending sibling outlives cancellation of a read.
use crate::{
    typed_endpoints,
    typed_wit::{drive, engine},
};
use std::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use wasmtime::{
    AsContextMut, Store, StoreContextMut,
    component::{Component, FutureProducer, FutureReader, Linker},
};

#[derive(Default)]
struct State {
    waker: Option<Waker>,
    released: bool,
    cancelled: bool,
    delivered: bool,
    injected_failures: u32,
    deliver_on_cancel: bool,
}
#[derive(Default, Clone)]
struct Gate(Arc<Mutex<State>>);
impl Gate {
    fn pending(&self) -> bool {
        self.0.lock().unwrap().waker.is_some()
    }
    fn cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }
    fn release(&self) -> wasmtime::Result<()> {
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
struct Producer<T>(Gate, Option<T>);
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

async fn wait_until<T>(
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

const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [first-reader gate sibling]
  (future
    (let [a (suss.wit.future/read first-reader)
          b (suss.wit.future/read gate)
          c (suss.wit.future/read sibling)
          stale (try (suss.wit.future/read first-reader) false (catch :default error true))
          forged (try (suss.wit.future/read 0) false (catch :default error true))
          protected (and (try (suss.async/resolve! a 42) false (catch :default e true))
                         (try (suss.async/reject! a :forged) false (catch :default e true)))
          text (await b)
          initial (suss.async/cancel! a)
          duplicate (suss.async/cancel! a)
          caught (try (await a) false (catch :default error true))
          wide (await c)]
      [text wide stale (and forged protected) initial duplicate caught])))"#;
const WIT: &str = "package test:typed-read@1.0.0;
world api {
  export run: async func(a:future<u64>, b:future<string>, c:future<u64>)
    ->tuple<string,u64,bool,bool,bool,bool,bool>;
}";

#[test]
fn public_typed_future_reads_preserve_pending_sibling_during_cancel_ack() {
    let scopes = typed_endpoints::scopes();
    for (observed, bytes) in
        typed_endpoints::variants("typed-read-cancel", SOURCE, WIT, &["run"], &[])
    {
        let component = Component::new(engine(), &bytes).unwrap();
        for native in [true, false] {
            fault(&component, native);
        }
        let mut store = Store::new(engine(), ());
        let result = exercise(&mut store, &component, observed, scopes);
        drop(store);
        result.expect("Source cancellation and canonical acknowledgment");
        println!(
            "typed-read-cancel observed={observed} scopes={scopes} pending-readers={} external-releases={} producer-cancel-ack={scopes} duplicate-cancel-noops={scopes} stale-and-forged-rejections={} independent-wide-string-decode=true",
            scopes * 3,
            scopes * 2,
            scopes * 2
        );
    }
}

fn exercise(
    store: &mut Store<()>,
    component: &Component,
    observed: bool,
    scopes: u32,
) -> wasmtime::Result<()> {
    store.set_fuel(200_000_000)?;
    let instance = drive(Linker::new(engine()).instantiate_async(&mut *store, component))?;

    let run = instance.get_typed_func::<Inputs, Output>(&mut *store, "run")?;
    let stats = observed
        .then(|| typed_endpoints::Counters::get(store, instance, 1))
        .transpose()?;
    for scope in 0..scopes {
        store.set_fuel(200_000_000)?;
        let wide = u64::MAX - u64::from(scope);
        let text = if scope % 7 == 0 {
            String::new()
        } else {
            format!("λ\0🦀{scope}")
        };
        let [a, b, c] = [Gate::default(), Gate::default(), Gate::default()];
        let inputs = (
            FutureReader::new(&mut *store, Producer(a.clone(), Some(17u64)))?,
            FutureReader::new(&mut *store, Producer(b.clone(), Some(text.clone())))?,
            FutureReader::new(&mut *store, Producer(c.clone(), Some(wide)))?,
        );
        drive(store.run_concurrent(async |accessor| {
            let mut call = pin!(run.call_concurrent(accessor, inputs));
            wait_until(call.as_mut(), || a.pending() && b.pending() && c.pending()).await?;
            accessor.with(|mut s| s.as_context_mut().gc(None))?;
            b.release()?;
            wait_until(call.as_mut(), || a.cancelled() && c.pending()).await?;
            accessor.with(|mut s| s.as_context_mut().gc(None))?;
            c.release()?;
            let (actual,) = call.await?;
            wasmtime::ensure!(
                actual == (text, wide, true, true, true, false, true),
                "wrong result for scope {scope}: {actual:?}"
            );
            Ok::<_, wasmtime::Error>(())
        }))??;
        store.gc(None)?;
        if let Some(stats) = &stats {
            stats.retired(store, 4, 0)?;
        }
        if (scope + 1) % 1000 == 0 {
            println!(
                "typed-read-cancel observed={observed} completed-scopes={}",
                scope + 1
            );
        }
    }
    Ok(())
}

#[path = "support/typed_future_owners.rs"]
mod owners;

type Inputs = (FutureReader<u64>, FutureReader<String>, FutureReader<u64>);
type Output = ((String, u64, bool, bool, bool, bool, bool),);

fn fault(component: &Component, native: bool) {
    let [a, b, c] = [Gate::default(), Gate::default(), Gate::default()];
    let mut store = Store::new(engine(), ());
    let result = (|| -> wasmtime::Result<()> {
        store.set_fuel(200_000_000)?;
        let instance = drive(Linker::new(engine()).instantiate_async(&mut store, component))?;
        let run = instance.get_typed_func::<Inputs, Output>(&mut store, "run")?;
        let args = (
            FutureReader::new(&mut store, Producer(a.clone(), Some(1_u64)))?,
            FutureReader::new(
                &mut store,
                Producer(b.clone(), (!native).then(|| "fault".to_string())),
            )?,
            FutureReader::new(&mut store, Producer(c.clone(), Some(3_u64)))?,
        );
        drive(store.run_concurrent(async |accessor| {
            let mut call = pin!(run.call_concurrent(accessor, args));
            wait_until(call.as_mut(), || a.pending() && b.pending() && c.pending()).await?;
            if !native {
                accessor.with(|mut s| s.as_context_mut().set_fuel(0))?;
            }
            b.release()?;
            call.await
        }))??;
        Ok(())
    })();
    // No diagnostic calls, callbacks, retry, collection or guest cleanup may
    // run after a transport failure. Only interrogate the Native trace here.
    drop(store);
    let err = result.unwrap_err();
    let state = b.0.lock().unwrap();
    assert!(state.released);
    assert_eq!(state.injected_failures, u32::from(native));
    if native {
        assert!(
            format!("{err:#}").contains("injected typed producer failure"),
            "{err:#}"
        );
    } else {
        assert_eq!(
            err.downcast_ref::<wasmtime::Trap>(),
            Some(&wasmtime::Trap::OutOfFuel),
            "{err:#}"
        );
    }
    assert!(a.pending() && c.pending());
}
