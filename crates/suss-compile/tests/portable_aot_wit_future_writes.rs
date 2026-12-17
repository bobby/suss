//! Public Suss writer with an explicitly chosen cancellation value.
//! Original Suss fixture, MIT OR Apache-2.0.
use crate::{
    typed_futures,
    typed_wit::{drive, engine},
};
use std::{
    future::poll_fn,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use wasmtime::{
    Store, StoreContextMut,
    component::{Component, FutureConsumer, FutureReader, Linker, Source},
};

const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def guarded (try (suss.wit.future/write "u64" 1 2) false (catch :default error true)))
(defn send [payload fallback cancel]
  (future
    (if guarded nil (throw "initializer started a transfer"))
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
    (let [order (atom 0)
          record (fn [n x] (swap! order (fn [v] (+ (* v 10) n))) x)
          bad-value (try (suss.wit.future/write (record 1 "u64") (record 2 -1) (record 3 0))
                         false (catch :default e (= 123 @order)))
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
    let scopes = typed_futures::scopes();
    for (observed, bytes) in
        typed_futures::variants("typed-write", SOURCE, WIT, &["send", "local"], &[])
    {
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
        .then(|| typed_futures::Counters::get(store, instance, 2))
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
            if let Some(stats) = &stats {
                stats.retired(store, 2, 0)?;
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

#[test]
fn public_typed_future_writer_transfers_to_independent_generated_rust_reader() {
    use crate::typed_wit::{connect, verified_component};

    let sdk = verified_component(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/wit-future-controls"),
        "control",
    );
    const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (defn offer [value fallback]
      (future
        (let [pair (suss.wit.future/write "u64" value fallback)
              response (host/receive (nth pair 0))
              got (await response)]
          [got (await (nth pair 1))])))"#;
    const API: &str = "package test:typed-send@1.0.0; world api {
        import receive:async func(value:future<u64>)->u64;
        export offer:async func(value:u64,fallback:u64)->tuple<u64,bool>;
    }";
    let scopes = typed_futures::scopes();
    for (observed, bytes) in
        typed_futures::variants("typed-write-sdk", PROGRAM, API, &["offer"], &["receive"])
    {
        let combined = connect(&sdk, &bytes, 1, "typed-write-sdk", Some("receive"));
        typed_futures::save(
            &format!("typed-write-sdk-composed-{observed}.wasm"),
            &combined,
        );
        let component = Component::new(engine(), &combined).unwrap();
        let mut store = Store::new(engine(), ());
        let result = (|| -> wasmtime::Result<()> {
            store.set_fuel(200_000_000)?;
            let instance = drive(Linker::new(engine()).instantiate_async(&mut store, &component))?;
            let view = instance
                .get_export_index(&mut store, None, "caller-view")
                .ok_or_else(|| wasmtime::Error::msg("missing Source component"))?;
            let export = instance
                .get_export_index(&mut store, Some(&view), "offer")
                .ok_or_else(|| wasmtime::Error::msg("missing offer"))?;
            let offer =
                instance.get_typed_func::<(u64, u64), ((u64, bool),)>(&mut store, export)?;
            let stats = observed
                .then(|| typed_futures::Counters::get(&mut store, instance, 1))
                .transpose()?;
            for scope in 0..scopes {
                store.set_fuel(200_000_000)?;
                let value = u64::MAX - u64::from(scope);
                let result = drive(store.run_concurrent(async |a| {
                    offer.call_concurrent(a, (value, u64::from(scope))).await
                }))??;
                wasmtime::ensure!(
                    result == ((value, true),),
                    "SDK observed the wrong payload at {scope}"
                );
                store.gc(None)?;
                if let Some(stats) = &stats {
                    stats.retired(&mut store, 3, 0)?;
                }
                if (scope + 1) % 1000 == 0 {
                    println!(
                        "typed-write-sdk observed={observed} completed-scopes={}",
                        scope + 1
                    );
                }
            }
            Ok(())
        })();
        drop(store);
        result.expect("SDK consumption of a Suss future");
        println!(
            "typed-write-sdk observed={observed} scopes={scopes} exact-SDK-wide-decodes={scopes} primary-deliveries={scopes}"
        );
    }
}

#[test]
fn public_typed_future_unit_nested_and_context_payloads_remain_distinct() {
    const API: &str = "package test:nested-future@1.0.0;world api {
        type unit-end=future;
        type inner=future<string>;
        type outer=future<inner>;
        type report=future<error-context>;
        export run:async func(value:string)->tuple<string,string,bool>;
    }";
    const PROGRAM: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (defn run [value]
      (future
        (let [unit (suss.wit.future/write "void" nil nil)
              primary (suss.wit.future/write "string" value "first")
              fallback (suss.wit.future/write "string" "fallback" "second")
              nested (suss.wit.future/write "future<string>" (nth primary 0) (nth fallback 0))
              owned (suss.error-context/new value)
              report (suss.wit.future/write "error-context" owned owned)
              _ (suss.error-context/close! owned)
              closed (try (suss.error-context/debug-message owned) false (catch :default error true))
              ready (await (suss.wit.future/read (nth unit 0)))
              incoming (await (suss.wit.future/read (nth nested 0)))
              text (await (suss.wit.future/read incoming))
              context (await (suss.wit.future/read (nth report 0)))
              message (suss.error-context/debug-message context)
              completed [(await (nth unit 1)) (await (nth primary 1)) (await (nth fallback 1))
                         (await (nth nested 1)) (await (nth report 1))]]
          (suss.error-context/close! context)
          [text message (and closed (nil? ready) (= completed [true true false true true]))])))"#;
    let scopes = typed_futures::scopes();
    for (observed, bytes) in typed_futures::variants("typed-nested", PROGRAM, API, &["run"], &[]) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = (|| -> wasmtime::Result<()> {
            store.set_fuel(200_000_000)?;
            let instance = drive(Linker::new(engine()).instantiate_async(&mut store, &component))?;
            let run = instance
                .get_typed_func::<(String,), ((String, String, bool),)>(&mut store, "run")?;
            let stats = observed
                .then(|| typed_futures::Counters::get(&mut store, instance, 1))
                .transpose()?;
            let drops = observed
                .then(|| instance.get_typed_func::<(), (u64,)>(&mut store, "error-context-drops"))
                .transpose()?;
            for scope in 0..scopes {
                store.set_fuel(200_000_000)?;
                let value = if scope % 3 == 0 {
                    String::new()
                } else {
                    format!("λ\0{scope}🦀")
                };
                let ((text, message, ok),) =
                    drive(store.run_concurrent(async |a| {
                        run.call_concurrent(a, (value.clone(),)).await
                    }))??;
                wasmtime::ensure!(
                    text == value && message == value && ok,
                    "lost nested reader or context identity at {scope}"
                );
                store.gc(None)?;
                if let Some(stats) = &stats {
                    stats.retired(&mut store, 8, 1)?;
                }
                if let Some(count) = drops {
                    wasmtime::ensure!(
                        drive(count.call_async(&mut store, ()))?.0 == u64::from(scope + 1) * 2,
                        "wrong context drop count"
                    );
                }
                if (scope + 1) % 1000 == 0 {
                    println!(
                        "typed-nested observed={observed} completed-scopes={}",
                        scope + 1
                    );
                }
            }
            Ok(())
        })();
        drop(store);
        result.expect("nested typed reader");
    }
}
