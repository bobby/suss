//! Public Suss writer with an explicitly chosen cancellation value.
//! Original Suss fixture, MIT OR Apache-2.0.
use crate::{
    typed_endpoints,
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
    component::{Component, ErrorContext, FutureConsumer, FutureReader, Linker, Source},
};

const SOURCE: &str = r#"(ns app (:require [suss.async] [suss.wit.v2]) (:require-macros [suss.async :refer [future await]]))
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
          guarded-writer (and (try (suss.async/resolve! writer true) false (catch :default e true))
                              (try (suss.async/reject! writer :forged) false (catch :default e true)))
          got (if close (do (suss.resource/close! reader) 0)
                        (await (suss.wit.future/read reader)))
          delivered (await writer)]
      (list got delivered bad-value bad-fallback
       (and unknown guarded-writer
            (not (suss.async/resolve! writer true))
            (not (suss.async/reject! writer :late)))))))"#;
const WIT: &str = "package test:typed-write@1.0.0;
world api {
 export send: async func(payload:u64, fallback:u64, cancel:bool)->future<u64>;
 export local: async func(payload:u64, close:bool)->tuple<u64,bool,bool,bool,bool>;
}";

struct Capture<T>(Arc<Mutex<Option<T>>>);
impl<T: Send + 'static + wasmtime::component::Lift> FutureConsumer<()> for Capture<T> {
    type Item = T;
    fn poll_consume(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        mut store: StoreContextMut<'_, ()>,
        mut source: Source<'_, T>,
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

fn receive<T: Send + 'static + wasmtime::component::Lift>(
    store: &mut Store<()>,
    reader: FutureReader<T>,
) -> wasmtime::Result<T> {
    let slot = Arc::new(Mutex::new(None));
    reader.pipe(&mut *store, Capture(slot.clone()))?;
    drive(store.run_concurrent(async |_| {
        poll_fn(|cx| {
            if let Some(value) = slot.lock().unwrap().take() {
                Poll::Ready(value)
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await
    }))
}

#[test]
fn public_typed_future_write_returns_reader_and_preserves_explicit_terminal_value() {
    let scopes = typed_endpoints::scopes();
    for (observed, bytes) in
        typed_endpoints::variants("typed-write", SOURCE, WIT, &["send", "local"], &[])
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
        .then(|| typed_endpoints::Counters::get(store, instance, 2))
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
            let got = receive(store, reader)?;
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
    let scopes = typed_endpoints::scopes();
    for (observed, bytes) in
        typed_endpoints::variants("typed-write-sdk", PROGRAM, API, &["offer"], &["receive"])
    {
        let combined = connect(&sdk, &bytes, 1, "typed-write-sdk", Some("receive"));
        typed_endpoints::save(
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
                .then(|| typed_endpoints::Counters::get(&mut store, instance, 1))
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
        type report=future<tuple<error-context,error-context,error-context>>;
        export produce:async func(value:string)->tuple<outer,report,bool>;
        export consume:async func(nested:outer)->string;
        export verify:async func()->bool;
    }";
    const PROGRAM: &str = r#"(ns app (:require [suss.async] [suss.wit.v2]) (:require-macros [suss.async :refer [future await]]))
    (def sent (atom nil))
    (defn produce [value]
      (future
        (let [unit (suss.wit.future/write "void" nil nil)
              primary (suss.wit.future/write "string" value "first")
              fallback (suss.wit.future/write "string" "fallback" "second")
              wrong (try (suss.wit.future/write "future<string>" (nth primary 0) (nth unit 0))
                         false (catch :default e true))
              nested (suss.wit.future/write "future<string>" (nth primary 0) (nth fallback 0))
              owned (suss.error-context/new value)
              other (suss.error-context/new value)
              report (suss.wit.future/write "tuple<error-context,error-context,error-context>"
                       (list owned owned other) (list other owned other))
              _ (do (suss.error-context/close! owned) (suss.error-context/close! other))
              closed (try (suss.error-context/debug-message owned) false (catch :default error true))
              ready (await (suss.wit.future/read (nth unit 0)))]
          (reset! sent [(nth unit 1) (nth primary 1) (nth fallback 1) (nth nested 1) (nth report 1)])
          (list (nth nested 0) (nth report 0) (and wrong closed (nil? ready))))))
    (defn consume [nested]
      (future
        (let [incoming (await (suss.wit.future/read nested))]
          (await (suss.wit.future/read incoming)))))
    (defn verify []
      (future
        (let [completed [(await (nth @sent 0)) (await (nth @sent 1)) (await (nth @sent 2))
                         (await (nth @sent 3)) (await (nth @sent 4))]]
          (reset! sent nil)
          (= completed [true true false true true]))))"#;
    let scopes = typed_endpoints::scopes();
    for (observed, bytes) in typed_endpoints::variants(
        "typed-nested",
        PROGRAM,
        API,
        &["produce", "consume", "verify"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = (|| -> wasmtime::Result<()> {
            store.set_fuel(200_000_000)?;
            let linker = Linker::new(engine());
            let sender = drive(linker.instantiate_async(&mut store, &component))?;
            let receiver = drive(linker.instantiate_async(&mut store, &component))?;
            type Nested = FutureReader<FutureReader<String>>;
            type Report = FutureReader<(ErrorContext, ErrorContext, ErrorContext)>;
            let produce = sender
                .get_typed_func::<(String,), ((Nested, Report, bool),)>(&mut store, "produce")?;
            let consume = receiver.get_typed_func::<(Nested,), (String,)>(&mut store, "consume")?;
            let verify = sender.get_typed_func::<(), (bool,)>(&mut store, "verify")?;
            let mut counters = vec![];
            if observed {
                for (instance, drops) in [(sender, 2), (receiver, 0)] {
                    counters.push((
                        drops,
                        typed_endpoints::Counters::get(&mut store, instance, 3)?,
                        instance.get_typed_func::<(), (u64,)>(&mut store, "error-context-drops")?,
                    ));
                }
            }
            for scope in 0..scopes {
                store.set_fuel(200_000_000)?;
                let value = if scope % 3 == 0 {
                    String::new()
                } else {
                    format!("λ\0{scope}🦀")
                };
                let ((nested, report, ok),) = drive(store.run_concurrent(async |a| {
                    produce.call_concurrent(a, (value.clone(),)).await
                }))??;
                store.gc(None)?;
                // Wasmtime 51.0.0-rc.1 cannot copy contexts from guest
                // to guest through future.read. The native consumer can
                // compare their identities without lowering them again.
                let (a, b, c) = receive(&mut store, report)?;
                let id = a.into_val();
                wasmtime::ensure!(
                    id == b.into_val() && id != c.into_val(),
                    "context identity at {scope}"
                );
                let (text,) = drive(
                    store.run_concurrent(async |a| consume.call_concurrent(a, (nested,)).await),
                )??;
                let (delivered,) =
                    drive(store.run_concurrent(async |a| verify.call_concurrent(a, ()).await))??;
                wasmtime::ensure!(
                    text == value && ok && delivered,
                    "lost nested reader or context at {scope}"
                );
                store.gc(None)?;
                for (drops, stats, count) in &counters {
                    stats.retired(&mut store, 8, 1)?;
                    wasmtime::ensure!(
                        drive(count.call_async(&mut store, ()))?.0 == drops * u64::from(scope + 1),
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

#[test]
fn wit_v2_futures_distinguish_identical_record_layouts() {
    let api = "package test:records;
    world api {
      record left { id: u64 }
      record right { id: u64 }
      type left-reader = future<result<option<left>,string>>;
      type right-reader = future<result<option<right>,string>>;
      export send: async func(n: u64) -> tuple<left-reader,right-reader,bool>;
      export check: async func(a: left-reader, b: right-reader, n: u64) -> bool;
      export sent: async func() -> bool;
    }";
    let source = r#"(ns app (:require [suss.async] [suss.wit.v2 :as wit] [suss.result :as result])
                            (:require-macros [suss.async :refer [future await]]))
        (def writers (atom nil))
        (defn send [n]
          (future
            (let [x (result/ok (wit/->Left n))
                  y (result/ok (wit/->Right n))
                  failure (result/err "cancelled")
                  rejected (try (suss.wit.future/write "result<option<right>,string>" x failure)
                                false (catch :default e true))
                  a (suss.wit.future/write "result<option<left>,string>" x failure)
                  b (suss.wit.future/write "result<option<right>,string>" y failure)]
              (reset! writers [(nth a 1) (nth b 1)])
              (list (first a) (first b) rejected))))
        (defn check [a b n]
          (future
            (let [x (await (suss.wit.future/read a))
                  y (await (suss.wit.future/read b))]
              (and (= x (result/ok (wit/->Left n)))
                   (= y (result/ok (wit/->Right n))) (not= x y)))))
        (defn sent []
          (future
            (let [a (await (first @writers)) b (await (nth @writers 1))]
              (reset! writers nil)
              (and a b))))"#;
    #[derive(
        wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
    )]
    #[component(record)]
    struct Row {
        id: u64,
    }
    type Reader = FutureReader<Result<Option<Row>, String>>;
    for (observed, bytes) in typed_endpoints::variants(
        "record-readers",
        source,
        api,
        &["send", "check", "sent"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(200_000_000).unwrap();
        // Wasmtime cannot rendezvous a nonnumeric payload inside one instance.
        let linker = Linker::new(engine());
        let sender = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let receiver = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let send = sender
            .get_typed_func::<(u64,), ((Reader, Reader, bool),)>(&mut store, "send")
            .unwrap();
        let check = receiver
            .get_typed_func::<(Reader, Reader, u64), (bool,)>(&mut store, "check")
            .unwrap();
        let sent = sender
            .get_typed_func::<(), (bool,)>(&mut store, "sent")
            .unwrap();
        let ((a, b, rejected),) =
            drive(store.run_concurrent(async |a| send.call_concurrent(a, (u64::MAX,)).await))
                .unwrap()
                .unwrap();
        assert!(rejected);
        store.gc(None).unwrap();
        assert!(
            drive(store.run_concurrent(async |access| {
                check.call_concurrent(access, (a, b, u64::MAX)).await
            }))
            .unwrap()
            .unwrap()
            .0
        );
        assert!(
            drive(store.run_concurrent(async |access| sent.call_concurrent(access, ()).await))
                .unwrap()
                .unwrap()
                .0
        );
        if observed {
            for instance in [sender, receiver] {
                typed_endpoints::Counters::get(&mut store, instance, 3)
                    .unwrap()
                    .retired(&mut store, 4, 1)
                    .unwrap();
            }
        }
    }
}
