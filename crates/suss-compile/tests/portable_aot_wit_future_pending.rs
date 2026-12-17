//! Public typed future.read via a real Wasmtime FutureProducer. Original Suss
//! fixture, MIT OR Apache-2.0. A pending sibling outlives cancellation of a read.
use crate::{
    portable_aot_wit_future_readers::canonical_stats,
    typed_wit::{drive, engine},
};
use std::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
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
            Poll::Ready(Ok(None))
        } else if state.released {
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
          text (await b)
          initial (suss.async/cancel! a)
          duplicate (suss.async/cancel! a)
          caught (try (await a) false (catch :default error true))
          wide (await c)]
      [text wide stale forged initial duplicate caught])))"#;
const WIT: &str = "package test:typed-read@1.0.0;
world api {
  export run: async func(a:future<u64>, b:future<string>, c:future<u64>)
    ->tuple<string,u64,bool,bool,bool,bool,bool>;
}";

#[test]
fn public_typed_future_reads_preserve_pending_sibling_during_cancel_ack() {
    let tmp = tempfile::tempdir().unwrap();
    let out = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&out).unwrap();
    let source = out.join("typed-read-cancel.sus");
    let wit = out.join("typed-read-cancel.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let bytes = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .expect("compile public typed reads");
    let stats = canonical_stats::instrument(&bytes);
    let scopes =
        std::env::var("SUSS_TYPED_FUTURE_SCOPES").map_or(10_000, |s| s.parse::<u32>().unwrap());
    assert!(scopes > 0);
    for (observed, bytes) in [(false, bytes), (true, stats)] {
        std::fs::write(
            out.join(format!("typed-read-cancel-{observed}.wasm")),
            &bytes,
        )
        .unwrap();
        let component = Component::new(engine(), &bytes).unwrap();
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
    type Inputs = (FutureReader<u64>, FutureReader<String>, FutureReader<u64>);
    type Output = ((String, u64, bool, bool, bool, bool, bool),);
    let run = instance.get_typed_func::<Inputs, Output>(&mut *store, "run")?;
    let stats = observed
        .then(|| instance.get_typed_func::<(), (u64,)>(&mut *store, "canonical-stats"))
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
        if let Some(stats) = stats {
            wasmtime::ensure!(
                drive(stats.call_async(&mut *store, ()))? == (0,),
                "leaked transfer storage"
            );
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
