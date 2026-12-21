//! Original Suss tests, MIT OR Apache-2.0. Public file AOT and exact component
//! composition. Native code checks the contents independently on every call.
use crate::{
    typed_endpoints::{self, Counters},
    typed_wit::{compose, drive, engine, verified_component},
};
use wasmtime::{
    Store,
    component::{Component, Linker, StreamReader},
};

fn scopes() -> u32 {
    let n = std::env::var("SUSS_TYPED_STREAM_SCOPES").map_or(10_000, |s| s.parse().unwrap());
    assert!(n > 0);
    n
}

const EXCHANGE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn exchange [items]
  (future
    (loop [reader items seen []]
      (let [chunk (await (suss.wit.stream/read reader 3))
            values (nth chunk 0)
            next-reader (nth chunk 1)
            collected (into seen values)]
        (if (= next-reader [:none])
          (nth (suss.wit.stream/write "u64" collected) 0)
          (recur (nth next-reader 1) collected))))))"#;

#[test]
fn public_wit_stream_sdk_forces_partial_writes_and_decodes_each_item() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-stream-exchange");
    let sdk = verified_component(&fixture, "caller");
    let api = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let scopes = scopes();
    for (observed, source) in typed_endpoints::world_variants(
        "stream-exchange",
        EXCHANGE,
        &api,
        "source-provider",
        &["api#exchange"],
        &[],
    ) {
        let combined = compose(&source, &sdk, 1, "stream-exchange");
        typed_endpoints::save(
            &format!("stream-exchange-composed-{observed}.wasm"),
            &combined,
        );
        let component = Component::new(engine(), &combined).unwrap();
        let mut store = Store::new(engine(), ());
        let result = (|| -> wasmtime::Result<u64> {
            store.set_fuel(500_000_000)?;
            let instance = drive(Linker::new(engine()).instantiate_async(&mut store, &component))?;
            let caller = instance
                .get_export_index(&mut store, None, "caller-view")
                .unwrap();
            let export = instance
                .get_export_index(&mut store, Some(&caller), "exercise")
                .unwrap();
            let exercise =
                instance.get_typed_func::<(u32, u32), ((u64, u32, u32),)>(&mut store, export)?;
            let stats = observed
                .then(|| Counters::in_view(&mut store, instance, 1, "source-view"))
                .transpose()?;
            let mut items = 0u64;
            for scope in 0..scopes {
                store.set_fuel(500_000_000)?;
                let count = scope % 17;
                let ((base, got, pending),) =
                    drive(store.run_concurrent(async |a| {
                        exercise.call_concurrent(a, (scope, count)).await
                    }))??;
                wasmtime::ensure!(
                    base == u64::MAX - (u64::from(scope) << 12)
                        && got == count
                        && (count == 0 || pending > 0),
                    "wrong SDK response at {scope}: {base}/{got}/{pending}"
                );
                items += u64::from(count);
                store.gc(None)?;
                if let Some(stats) = &stats {
                    stats.retired(&mut store, 2, 1)?;
                }
                progress("sdk", observed, scope);
            }
            Ok(items)
        })();
        drop(store);
        let items = result.expect("typed stream SDK exchange");
        println!(
            "typed-stream SDK observed={observed} scopes={scopes} exact-wide-values={items} EOF={scopes}"
        );
    }
}

fn progress(profile: &str, observed: bool, scope: u32) {
    if (scope + 1) % 1000 == 0 {
        println!(
            "typed-stream profile={profile} observed={observed} completed-scopes={}",
            scope + 1
        );
    }
}

const API: &str = "package test:typed-stream@1.0.0;
world api {
  type signals=stream; type payload=tuple<u64,string>;
  export collect:async func(items:stream<payload>,limit:u32)->list<payload>;
  export make:async func(values:list<payload>)->stream<payload>;
  export units:async func(n:u32)->tuple<u32,bool>;
}";
const SOURCE: &str = r#"(ns app (:require [suss.async] [suss.wit]) (:require-macros [suss.async :refer [future await]]))
(def guarded (try (suss.wit.stream/write "void" 1) false (catch :default e true)))
(defn protected [operation]
  (and (try (suss.async/resolve! operation [:sent 1]) false (catch :default e true))
       (try (suss.async/reject! operation :forged) false (catch :default e true))))
(defn collect [items limit]
  (future
    (let [bad (try (suss.wit.stream/read items 0) false (catch :default e true))
          high (try (suss.wit.stream/read items 17) false (catch :default e true))
          forged (try (suss.wit.stream/read 0 1) false (catch :default e true))]
      (if (and bad high forged) nil (throw "invalid read"))
      (loop [reader items seen []]
        (let [pending (suss.wit.stream/read reader limit)
              stale (try (suss.wit.stream/read reader 1) false (catch :default e true))
              safe (if (== (suss.internal.async/status pending) 0) (protected pending) true)
              chunk (await pending)
              values (nth chunk 0)
              more (nth chunk 1)
              collected (into seen values)]
          (if (and safe stale (<= (count values) limit)) nil (throw "invalid chunk"))
          (if (= more [:none]) collected (recur (nth more 1) collected)))))))
(defn make [values]
  (future
    (let [order (atom [])
          track (fn [x] (swap! order conj x) x)
          invalid (try (suss.wit.stream/write (track "tuple<u64,string>") (track [(list 0 "a") (list -1 "b")]))
                    false (catch :default e true))
          unknown (try (suss.wit.stream/write "missing" []) false (catch :default e true))]
      (if (and invalid unknown (= @order ["tuple<u64,string>" [(list 0 "a") (list -1 "b")]]))
        (nth (suss.wit.stream/write "tuple<u64,string>" values) 0)
        (throw "invalid writer")))))
(defn units [n]
  (future
    (let [oversize (try (suss.wit.stream/write "void" 268435456)
                     false
                     (catch :default e
                       (= (str e) "WIT stream write exceeds the maximum of 268435455 items")))
          abandoned (suss.wit.stream/write "void" 1)
          safe (protected (nth abandoned 1))
          alias (nth abandoned 0)
          _ (suss.resource/close! alias)
          closed (try (suss.wit.stream/read alias 1) false (catch :default e true))
          twice (try (suss.resource/close! alias) false (catch :default e true))
          abandoned-result (await (nth abandoned 1))
          pair (suss.wit.stream/write "void" n)
          total (loop [reader (nth pair 0) seen 0]
                  (let [chunk (await (suss.wit.stream/read reader 2))
                        more (nth chunk 1)
                        size (+ seen (nth chunk 0))]
                    (if (= more [:none]) size (recur (nth more 1) size))))
          outcome (await (nth pair 1))]
      (list total (and safe guarded oversize closed twice (= abandoned-result [:closed 0])
                  (= outcome [:sent n]))))))"#;

#[test]
fn public_wit_stream_reads_external_and_cross_instance_composite_chunks() {
    let scopes = scopes();
    for (observed, bytes) in typed_endpoints::variants(
        "stream-native",
        SOURCE,
        API,
        &["collect", "make", "units"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = run(&mut store, &component, observed, scopes);
        drop(store);
        result.expect("stream native transfers");
    }
}

fn run(
    store: &mut Store<()>,
    component: &Component,
    observed: bool,
    scopes: u32,
) -> wasmtime::Result<()> {
    type Payload = (u64, String);
    store.set_fuel(500_000_000)?;
    let linker = Linker::new(engine());
    let sender = drive(linker.instantiate_async(&mut *store, component))?;
    let receiver = drive(linker.instantiate_async(&mut *store, component))?;
    let make =
        sender.get_typed_func::<(Vec<Payload>,), (StreamReader<Payload>,)>(&mut *store, "make")?;
    let collect = receiver
        .get_typed_func::<(StreamReader<Payload>, u32), (Vec<Payload>,)>(&mut *store, "collect")?;
    let units = sender.get_typed_func::<(u32,), ((u32, bool),)>(&mut *store, "units")?;
    let mut counters = Vec::new();
    if observed {
        for instance in [sender, receiver] {
            counters.push(Counters::get(store, instance, 3)?);
        }
    }
    for scope in 0..scopes {
        store.set_fuel(500_000_000)?;
        let n = scope % 17;
        let values = (0..n)
            .map(|i| {
                (
                    u64::MAX - (u64::from(scope) << 16) - u64::from(i),
                    if i == 1 {
                        String::new()
                    } else {
                        format!("λ{scope}🦀\0{i}")
                    },
                )
            })
            .collect::<Vec<_>>();
        let limit = 1 + scope % 7;
        for external in [true, false] {
            let reader = if external {
                StreamReader::new(&mut *store, values.clone())?
            } else {
                drive(
                    store
                        .run_concurrent(async |a| make.call_concurrent(a, (values.clone(),)).await),
                )??
                .0
            };
            store.gc(None)?;
            let (result,) = drive(
                store.run_concurrent(async |a| collect.call_concurrent(a, (reader, limit)).await),
            )??;
            wasmtime::ensure!(
                result == values,
                "stream value mismatch scope={scope} external={external}"
            );
        }
        let (outcome,) =
            drive(store.run_concurrent(async |a| units.call_concurrent(a, (n,)).await))??;
        wasmtime::ensure!(
            outcome == (n, true),
            "wrong unit count or writer result: {outcome:?}"
        );
        store.gc(None)?;
        for stats in &counters {
            stats.retired(store, 4, 1)?;
        }
        progress("native", observed, scope);
    }
    Ok(())
}

#[test]
fn public_wit_stream_writes_multi_chunk_payloads_beyond_16_items() {
    type Payload = (u64, String);
    let (_, bytes) = typed_endpoints::variants(
        "stream-multi-chunk",
        SOURCE,
        API,
        &["collect", "make", "units"],
        &[],
    )
    .into_iter()
    .next()
    .unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(500_000_000).unwrap();
    let linker = Linker::new(engine());
    let sender = drive(linker.instantiate_async(&mut store, &component)).unwrap();
    let receiver = drive(linker.instantiate_async(&mut store, &component)).unwrap();
    let make = sender
        .get_typed_func::<(Vec<Payload>,), (StreamReader<Payload>,)>(&mut store, "make")
        .unwrap();
    let collect = receiver
        .get_typed_func::<(StreamReader<Payload>, u32), (Vec<Payload>,)>(&mut store, "collect")
        .unwrap();
    let units = sender
        .get_typed_func::<(u32,), ((u32, bool),)>(&mut store, "units")
        .unwrap();

    // 250 composite items (>16, >32 vector tail) read back in chunks of 16.
    let values: Vec<Payload> = (0..250_u64).map(|i| (i * 3, format!("item-{i}"))).collect();
    let (reader,) = drive(
        store.run_concurrent(async |a| make.call_concurrent(a, (values.clone(),)).await),
    )
    .unwrap()
    .unwrap();
    let (received,) = drive(
        store.run_concurrent(async |a| collect.call_concurrent(a, (reader, 16)).await),
    )
    .unwrap()
    .unwrap();
    assert_eq!(received, values);

    // 250 void items streamed across 125 chunks of 2 inside `units`.
    let (outcome,) = drive(store.run_concurrent(async |a| units.call_concurrent(a, (250,)).await))
        .unwrap()
        .unwrap();
    assert_eq!(outcome, (250, true));
}

#[path = "support/typed_stream_pending.rs"]
mod pending;

#[test]
fn csp_reads_canonical_endpoints_and_retires_early_close() -> wasmtime::Result<()> {
    let api = r#"package demo:csp;
world api {
  type signals = stream;
  export probe: async func(early: bool) -> u64;
  export send: async func(n: u64) -> stream<u64>;
  export later: async func(n: u64) -> future<u64>;
}"#;
    let source = r#"(ns app
  (:require [suss.async] [suss.core.async :as a])
  (:require-macros [suss.async :refer [future await]]
                   [suss.core.async :refer [go <!]]))
(defn send [n] (future (first (suss.wit.stream/write "u64" [n]))))
(defn later [n] (future (first (suss.wit.future/write "u64" n 0))))
(defn probe [early]
  (future
    (let [signals (suss.wit.stream/write "void" 3)
          events (a/chan)
          unit-pump (a/stream-reader->chan (first signals) events 2)
          units (await (a/chan->future (a/into [] events)))]
      (await unit-pump)
      (when-not (and (= (await (second signals)) [:sent 3])
                      (= units [:suss.core.async/unit :suss.core.async/unit :suss.core.async/unit]))
        (throw (ex-info "lost signal" {}))))
    (let [pair (suss.wit.stream/write "u64" [10 20 30 40 50])
          dst (a/chan)
          pump (a/stream-reader->chan (first pair) dst 2)
          result (if early
                   (let [v (await (a/chan->future dst))]
                     (a/close! dst)
                     v)
                   (await (a/chan->future (a/into [] dst))))]
      (await pump)
      (let [sent (await (second pair))
            one (suss.wit.future/write "u64" 42 0)
            f (a/future->chan (first one))
            answer (await (a/chan->future (go (<! f)) {:unwrap-result true}))]
        (await (second one))
        (if (and (a/closed? dst)
                 (if early
                   (and (= result 10) (= :closed (first sent)))
                   (and (= result [10 20 30 40 50]) (= sent [:sent 5]))))
          answer 0)))))"#;
    for (observed, bytes) in typed_endpoints::variants(
        "csp-endpoints",
        source,
        api,
        &["probe", "send", "later"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes)?;
        let mut store = Store::new(engine(), ());
        store.set_fuel(500_000_000)?;
        let instance = drive(Linker::new(engine()).instantiate_async(&mut store, &component))?;
        let probe = instance.get_typed_func::<(bool,), (u64,)>(&mut store, "probe")?;
        let stats = observed
            .then(|| Counters::get(&mut store, instance, 3))
            .transpose()?;
        for early in [false, true, false, true] {
            store.set_fuel(500_000_000)?;
            let value =
                drive(store.run_concurrent(async |a| probe.call_concurrent(a, (early,)).await))??;
            assert_eq!(value, (42,), "early close = {early}");
            store.gc(None)?;
            if let Some(stats) = &stats {
                stats.retired(&mut store, 6, 1)?;
            }
        }
    }
    Ok(())
}
