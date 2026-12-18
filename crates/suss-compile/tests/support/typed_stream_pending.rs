//! Original Suss ownership, backpressure, and error-path tests, MIT OR Apache-2.0.
use super::*;
use crate::endpoint_gates::{Gate, Producer, wait_until};
use std::{
    future::poll_fn,
    pin::pin,
    sync::{Arc, Mutex},
    task::Poll,
};
use wasmtime::{
    AsContextMut,
    component::{Resource, ResourceType},
};

struct Item;
type Packet = (Resource<Item>, u64, String);
type Message = Result<u64, String>;

const WIT: &str = "package test:stream-owner@1.0.0;
interface handles {resource item;}
world api {
 import handles;
 use handles.{item};
 type packet=tuple<own<item>,u64,string>;
 type report=result<u64,string>;
 export relay:async func(input:stream<packet>)->stream<packet>;
 export take-first:async func(input:stream<packet>)->packet;
 export discard:async func(a:stream<packet>,b:stream<packet>,gate:stream<report>,sibling:stream<u64>)->tuple<report,u64,bool>;
 export status:func()->u32;
 export cancel:async func(value:u64)->tuple<u64,bool>;
}";

const PROGRAM: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn release [result]
  (let [next-reader (nth result 1)]
    (when (= (nth next-reader 0) :some) (suss.resource/close! (nth next-reader 1)))
    (nth result 0)))
(defn take-first [input]
  (future (nth (release (await (suss.wit.stream/read input 1))) 0)))
(defn relay [input]
  (future
    (let [packets (release (await (suss.wit.stream/read input 2)))
          schema "tuple<own<test:stream-owner/handles@1.0.0#item>,u64,string>"
          a (nth packets 0)
          b (nth packets 1)
          duplicate (try (suss.wit.stream/write schema [a a]) false (catch :default e true))
          invalid (try (suss.wit.stream/write schema [a (list (nth b 0) -1 "bad")]) false (catch :default e true))
          pair (suss.wit.stream/write schema packets)
          stale (try (suss.resource/close! (nth a 0)) false (catch :default e true))]
      (if (and duplicate invalid stale) (nth pair 0) (throw "move violated")))))
(def held (atom nil))
(defn status [] (suss.internal.async/status @held))
(defn discard [a b gate sibling]
  (future
    (let [ready (suss.wit.stream/read a 2)
          crossing (suss.wit.stream/read b 2)
          signal (suss.wit.stream/read gate 1)
          neighbor (suss.wit.stream/read sibling 1)
          _ (reset! held ready)
          result (nth (release (await signal)) 0)
          late (suss.async/cancel! ready)
          accepted (suss.async/cancel! crossing)
          twice (suss.async/cancel! crossing)
          caught (try (await crossing) false (catch :default e true))
          wide (nth (release (await neighbor)) 0)]
      (reset! held nil)
      (list result wide (and (not late) accepted (not twice) caught)))))
(defn cancel [value]
  (future
    (let [pair (suss.wit.stream/write "u64" [value 7 9])
          writer (nth pair 1)
          received (await (suss.wit.stream/read (nth pair 0) 1))
          reader (nth (nth received 1) 1)
          accepted (suss.async/cancel! writer)
          duplicate (suss.async/cancel! writer)
          caught (try (await writer) false (catch :default e true))
          tail (await (suss.wit.stream/read reader 1))]
      (list (nth (nth received 0) 0) (and accepted (not duplicate) caught (= tail [[] [:none]]))))))"#;

#[test]
fn public_wit_stream_partial_drop_unclaimed_and_cancellation_crossing_owners() {
    let n = scopes();
    for (observed, bytes) in typed_endpoints::variants(
        "stream-owner",
        PROGRAM,
        WIT,
        &["relay", "take-first", "discard", "status", "cancel"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes).unwrap();
        for native in [true, false] {
            let gate = Gate::default();
            let mut store = Store::new(engine(), ());
            let result = run(&mut store, &component, false, 1, Some((&gate, native)));
            drop(store);
            let err = result.unwrap_err();
            let trace = gate.0.lock().unwrap();
            assert!(trace.released);
            assert_eq!(trace.injected_failures, u32::from(native));
            if native {
                assert!(
                    format!("{err:#}").contains("injected typed producer failure"),
                    "{err:#}"
                );
            } else {
                assert!(format!("{err:#}").contains("fuel"), "{err:#}");
            }
        }
        let mut store = Store::new(engine(), ());
        let result = run(&mut store, &component, observed, n, None);
        drop(store);
        result.expect("stream owner transfer and cancellation");
        println!(
            "typed-stream observed={observed} scopes={n} host-owners={n} exact-drops={} crossing-ACKs={n} unclaimed={n}",
            n * 3
        );
    }
}

fn run(
    store: &mut Store<()>,
    component: &Component,
    observed: bool,
    n: u32,
    fault: Option<(&Gate, bool)>,
) -> wasmtime::Result<()> {
    let mut linker = Linker::new(engine());
    let drops = Arc::new(Mutex::new(vec![]));
    let trace = drops.clone();
    linker
        .instance("test:stream-owner/handles@1.0.0")?
        .resource("item", ResourceType::host::<Item>(), move |_, id| {
            trace.lock().unwrap().push(id);
            Ok(())
        })?;
    store.set_fuel(500_000_000)?;
    let sender = drive(linker.instantiate_async(&mut *store, component))?;
    let peer = drive(linker.instantiate_async(&mut *store, component))?;
    let relay = sender
        .get_typed_func::<(StreamReader<Packet>,), (StreamReader<Packet>,)>(&mut *store, "relay")?;
    let first =
        peer.get_typed_func::<(StreamReader<Packet>,), (Packet,)>(&mut *store, "take-first")?;
    let discard = sender.get_typed_func::<(
        StreamReader<Packet>,
        StreamReader<Packet>,
        StreamReader<Message>,
        StreamReader<u64>,
    ), ((Message, u64, bool),)>(&mut *store, "discard")?;
    let status = sender.get_typed_func::<(), (u32,)>(&mut *store, "status")?;
    let cancel = sender.get_typed_func::<(u64,), ((u64, bool),)>(&mut *store, "cancel")?;
    let mut counters = Vec::new();
    if observed {
        for instance in [sender, peer] {
            counters.push(Counters::get(store, instance, 4)?);
        }
    }
    for scope in 0..n {
        store.set_fuel(500_000_000)?;
        let wide = u64::MAX - u64::from(scope);
        let label = format!("λ{scope}\0🦀");
        let id = scope * 4;
        let packet = |index| (Resource::<Item>::new_own(index), wide, label.clone());
        let input = fault.map_or_else(Gate::default, |(gate, _)| gate.clone());
        let batch = (!matches!(fault, Some((_, true)))).then(|| vec![packet(id), packet(id + 1)]);
        let reader = StreamReader::new(&mut *store, Producer(input.clone(), batch))?;
        let (response,) = drive(store.run_concurrent(async |a| {
            let mut call = pin!(relay.call_concurrent(a, (reader,)));
            wait_until(call.as_mut(), || input.pending()).await?;
            a.with(|mut s| s.as_context_mut().gc(None))?;
            if matches!(fault, Some((_, false))) {
                a.with(|mut s| s.as_context_mut().set_fuel(0))?;
            }
            input.release()?;
            call.await
        }))??;
        wasmtime::ensure!(fault.is_none(), "fault did not fire");
        store.gc(None)?;
        let ((owner, actual, text),) =
            drive(store.run_concurrent(async |a| first.call_concurrent(a, (response,)).await))??;
        wasmtime::ensure!(
            owner.owned() && owner.rep() == id && actual == wide && text == label,
            "owner changed during partial read"
        );
        let abandoned = std::mem::take(&mut *drops.lock().unwrap());
        wasmtime::ensure!(abandoned == [id + 1], "wrong suffix disposal {abandoned:?}");
        let [ready, crossing, signal, sibling] = std::array::from_fn(|_| Gate::default());
        crossing.0.lock().unwrap().deliver_on_cancel = true;
        let message = if scope % 2 == 0 {
            Err(label.clone())
        } else {
            Ok(wide)
        };
        let inputs = (
            StreamReader::new(
                &mut *store,
                Producer(ready.clone(), Some(vec![packet(id + 2)])),
            )?,
            StreamReader::new(
                &mut *store,
                Producer(crossing.clone(), Some(vec![packet(id + 3)])),
            )?,
            StreamReader::new(
                &mut *store,
                Producer(signal.clone(), Some(vec![message.clone()])),
            )?,
            StreamReader::new(&mut *store, Producer(sibling.clone(), Some(vec![wide])))?,
        );
        let (actual,) = drive(store.run_concurrent(async |a| {
            let mut call = pin!(discard.call_concurrent(a, inputs));
            wait_until(call.as_mut(), || {
                ready.pending() && crossing.pending() && signal.pending() && sibling.pending()
            })
            .await?;
            ready.release()?;
            wait_until(call.as_mut(), || ready.0.lock().unwrap().delivered).await?;
            let mut settled = false;
            for _ in 0..1000 {
                if status.call_concurrent(a, ()).await? == (1,) {
                    settled = true;
                    break;
                }
                let mut yielded = false;
                poll_fn(|cx| {
                    if yielded {
                        Poll::Ready(())
                    } else {
                        yielded = true;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                })
                .await;
            }
            wasmtime::ensure!(
                settled && drops.lock().unwrap().is_empty(),
                "unclaimed stream payload was not retained"
            );
            a.with(|mut s| s.as_context_mut().gc(None))?;
            signal.release()?;
            wait_until(call.as_mut(), || crossing.cancelled() && sibling.pending()).await?;
            a.with(|mut s| s.as_context_mut().gc(None))?;
            sibling.release()?;
            call.await
        }))??;
        let mut retired = std::mem::take(&mut *drops.lock().unwrap());
        retired.sort_unstable();
        wasmtime::ensure!(
            actual == (message, wide, true)
                && retired == [id + 2, id + 3]
                && crossing.0.lock().unwrap().delivered,
            "wrong unclaimed result or cancellation drops {retired:?}"
        );
        let (outcome,) =
            drive(store.run_concurrent(async |a| cancel.call_concurrent(a, (wide,)).await))??;
        wasmtime::ensure!(
            outcome == (wide, true),
            "partial writer cancellation {outcome:?}"
        );
        store.gc(None)?;
        for stats in &counters {
            stats.retired(store, 6, 4)?;
        }
        progress("ownership", observed, scope);
    }
    Ok(())
}
