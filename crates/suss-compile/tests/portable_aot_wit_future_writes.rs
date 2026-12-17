//! Public Suss writer with an explicitly chosen cancellation value.
//! Original Suss fixture, MIT OR Apache-2.0.
use crate::{
    portable_aot_wit_future_readers::canonical_stats,
    typed_wit::{drive, engine},
};
use std::{
    future::poll_fn,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store, StoreContextMut,
    component::{Component, FutureConsumer, FutureReader, Linker, Source},
};

const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn send [payload fallback cancel]
  (future
    (let [pair (suss.wit.future/write "u64" payload fallback)
          reader (nth pair 0)
          writer (nth pair 1)]
      (if cancel
        (if (suss.async/cancel! writer)
          (if (suss.async/cancel! writer) (throw "duplicate cancellation") nil)
          (throw "writer must still be pending"))
        nil)
      reader)))
(defn local [payload close]
  (future
    (let [bad-value (try (suss.wit.future/write "u64" -1 0) false (catch :default e true))
          bad-fallback (try (suss.wit.future/write "u64" payload -1) false (catch :default e true))
          unknown (try (suss.wit.future/write "bogus" payload 0) false (catch :default e true))
          pair (suss.wit.future/write "u64" payload 0)
          reader (nth pair 0)
          writer (nth pair 1)
          got (if close (do (suss.resource/close! reader) 0)
                        (await (suss.wit.future/read reader)))
          delivered (await writer)]
      [got delivered bad-value bad-fallback unknown])))"#;
const WIT: &str = "package test:typed-write@1.0.0;
world api {
 export send: async func(payload:u64, fallback:u64, cancel:bool)->future<u64>;
 export local: async func(payload:u64, close:bool)->tuple<u64,bool,bool,bool,bool>;
}";

#[derive(Default, Clone)]
struct Capture(Arc<Mutex<Option<u64>>>);
impl FutureConsumer<()> for Capture {
    type Item = u64;
    fn poll_consume(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        mut store: StoreContextMut<'_, ()>,
        mut source: Source<'_, u64>,
        _: bool,
    ) -> Poll<wasmtime::Result<()>> {
        let mut value = None;
        source.read(&mut store, &mut value)?;
        if value.is_none() || self.0.lock().unwrap().replace(value.unwrap()).is_some() {
            return Poll::Ready(Err(wasmtime::Error::msg(
                "expected exactly one future payload",
            )));
        }
        Poll::Ready(Ok(()))
    }
}

#[test]
fn public_typed_future_write_returns_reader_and_preserves_explicit_terminal_value() {
    let tmp = tempfile::tempdir().unwrap();
    let out = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&out).unwrap();
    let source = out.join("typed-write.sus");
    let wit = out.join("typed-write.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let bytes = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: ["send", "local"]
                .into_iter()
                .map(|name| (name.into(), Symbol::namespaced("app", name)))
                .collect(),
            ..Default::default()
        },
    )
    .expect("compile public typed writes");
    let stats = canonical_stats::instrument(&bytes);
    let scopes =
        std::env::var("SUSS_TYPED_FUTURE_SCOPES").map_or(10_000, |s| s.parse::<u32>().unwrap());
    assert!(scopes > 0);
    for (observed, bytes) in [(false, bytes), (true, stats)] {
        std::fs::write(out.join(format!("typed-write-{observed}.wasm")), &bytes).unwrap();
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = exercise(&mut store, &component, observed, scopes);
        drop(store);
        result.expect("Source writer and terminal delivery");
        println!(
            "typed-write observed={observed} scopes={scopes} exported-readers={} external-fallbacks={scopes} local-rendezvous={scopes} dropped-readers={scopes} invalid-before-transfer={}",
            scopes * 2,
            scopes * 6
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
    let send =
        instance.get_typed_func::<(u64, u64, bool), (FutureReader<u64>,)>(&mut *store, "send")?;
    let local = instance
        .get_typed_func::<(u64, bool), ((u64, bool, bool, bool, bool),)>(&mut *store, "local")?;
    let stats = observed
        .then(|| instance.get_typed_func::<(), (u64,)>(&mut *store, "canonical-stats"))
        .transpose()?;
    for scope in 0..scopes {
        let payload = u64::MAX - u64::from(scope);
        let fallback = (1u64 << 60) + u64::from(scope);
        for cancel in [false, true] {
            store.set_fuel(200_000_000)?;
            let (reader,) = drive(store.run_concurrent(async |accessor| {
                send.call_concurrent(accessor, (payload, fallback, cancel))
                    .await
            }))??;
            store.gc(None)?;
            let capture = Capture::default();
            reader.pipe(&mut *store, capture.clone())?;
            let got = drive(store.run_concurrent(async |_| {
                poll_fn(|cx| {
                    if let Some(value) = *capture.0.lock().unwrap() {
                        Poll::Ready(value)
                    } else {
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                })
                .await
            }))?;
            wasmtime::ensure!(
                got == if cancel { fallback } else { payload },
                "wrong terminal payload for scope {scope}"
            );
            let (outcome,) = drive(store.run_concurrent(async |accessor| {
                local.call_concurrent(accessor, (payload, cancel)).await
            }))??;
            wasmtime::ensure!(
                outcome == (if cancel { 0 } else { payload }, !cancel, true, true, true),
                "local send mismatch: {outcome:?}"
            );
            store.gc(None)?;
            if let Some(stats) = stats {
                wasmtime::ensure!(
                    drive(stats.call_async(&mut *store, ()))? == (0,),
                    "leaked transfer storage"
                );
            }
        }
        if (scope + 1) % 1000 == 0 {
            println!(
                "typed-write observed={observed} completed-scopes={}",
                scope + 1
            );
        }
    }
    Ok(())
}
