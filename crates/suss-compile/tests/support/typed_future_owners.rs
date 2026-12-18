//! Original Suss fixture, MIT OR Apache-2.0. Incoming host resource reps
//! distinguish the primary from the fallback independently of the data bytes.
use super::*;
use wasmtime::component::{Resource, ResourceType};

struct Item;
const API: &str = "package test:future-owner@1.0.0;
interface handles { resource item; }
world api {
  import handles;
  use handles.{item};
  type packet = tuple<own<item>,u64,string>;
  export relay:async func(incoming:future<packet>, fallback:own<item>, abandon:bool)->result<future<packet>,string>;
  export ready-state:func()->u32;
  export discard:async func(ready:future<packet>,crossing:future<packet>,gate:future<u64>,sibling:future<u64>,outside:bool)->tuple<u64,u64,bool,bool,bool,bool>;
  export receive:async func(reader:future<packet>,direct:bool,child:bool)->packet;
}";
const PROGRAM: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn receive [reader direct child]
  (if direct (do (when child (future (await (suss.async/completion))))
                 (suss.wit.future/read reader))
             (future (await (suss.wit.future/read reader)))))
(def held (atom nil))
(defn ready-state [] (suss.internal.async/status @held))
(defn discard [ready crossing gate sibling outside]
  (let [started (when outside (suss.wit.future/read ready))]
    (future
      (let [a (if outside started (suss.wit.future/read ready))
            b (suss.wit.future/read crossing)
            gated (suss.wit.future/read gate)
            last (suss.wit.future/read sibling)
            _ (reset! held a)
            ticket (await gated)
            late (suss.async/cancel! a)
            first (suss.async/cancel! b)
            again (suss.async/cancel! b)
            caught (try (await b) false (catch :default e true))
            value (await last)]
        (reset! held nil)
        (list ticket value late first again caught)))))
(defn relay [incoming fallback abandon]
  (future
    (let [schema "tuple<own<test:future-owner/handles@1.0.0#item>,u64,string>"
          value (await (suss.wit.future/read incoming))
          duplicate (try (suss.wit.future/write schema value value) false (catch :default e true))
          invalid (try (suss.wit.future/write schema value (list fallback -1 "invalid")) false (catch :default e true))
          pair (suss.wit.future/write schema value (list fallback 0 "fallback"))
          reader (nth pair 0)
          writer (nth pair 1)
          stale (try (suss.resource/close! (nth value 0)) false (catch :default e true))]
      (if (and duplicate invalid stale)
        (if abandon
          (do (suss.resource/close! reader)
              (if (await writer) (throw "closed peer") (suss.result/err "closed")))
          (suss.result/ok reader))
        (throw "invalid ownership state")))))"#;

#[test]
fn public_typed_future_owns_nested_payloads_and_retires_every_unconsumed_owner() {
    let scopes = typed_endpoints::scopes();
    for (observed, bytes) in typed_endpoints::variants(
        "typed-owner",
        PROGRAM,
        API,
        &["relay", "receive", "discard", "ready-state"],
        &[],
    ) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = run(&mut store, &component, observed, scopes, false);
        drop(store);
        result.expect("typed ownership transfer");
        // The pinned Component Model traps nonnumeric local rendezvous.
        // Run that control in an isolated Store and inspect only after drop.
        let mut store = Store::new(engine(), ());
        let negative = run(&mut store, &component, false, 1, true);
        drop(store);
        let error = negative.unwrap_err();
        assert!(format!("{error:#}").contains("cannot read from and write to intra-component future/stream with non-numeric payload"),"{error:#}");
        println!(
            "typed-owner observed={observed} scopes={scopes} independently-returned-owners={scopes} canonical-destructors={} duplicate-and-invalid-reservations-rejected={} stale-rejections={}",
            scopes * 5,
            scopes * 4,
            scopes * 2
        );
    }
}

fn run(
    store: &mut Store<()>,
    component: &Component,
    observed: bool,
    scopes: u32,
    same_instance: bool,
) -> wasmtime::Result<()> {
    let drops = Arc::new(Mutex::new(Vec::new()));
    let trace = drops.clone();
    let mut linker = Linker::new(engine());
    linker
        .instance("test:future-owner/handles@1.0.0")?
        .resource("item", ResourceType::host::<Item>(), move |_, rep| {
            trace.lock().unwrap().push(rep);
            Ok(())
        })?;
    store.set_fuel(200_000_000)?;
    let instance = drive(linker.instantiate_async(&mut *store, component))?;
    let peer = if same_instance {
        instance
    } else {
        drive(linker.instantiate_async(&mut *store, component))?
    };
    type Packet = (Resource<Item>, u64, String);
    let relay = instance
        .get_typed_func::<(FutureReader<Packet>, Resource<Item>, bool), (Result<FutureReader<Packet>, String>,)>(
            &mut *store,
            "relay",
        )?;
    let receive = peer
        .get_typed_func::<(FutureReader<Packet>, bool, bool), (Packet,)>(&mut *store, "receive")?;
    let other = observed
        .then(|| typed_endpoints::Counters::get(store, peer, 3))
        .transpose()?;
    let stats = observed
        .then(|| typed_endpoints::Counters::get(store, instance, 3))
        .transpose()?;
    let status = instance.get_typed_func::<(), (u32,)>(&mut *store, "ready-state")?;
    let leases = observed
        .then(|| instance.get_typed_func::<(), (u64,)>(&mut *store, "owned-result-stats"))
        .transpose()?;
    let discard = instance.get_typed_func::<(
        FutureReader<Packet>,
        FutureReader<Packet>,
        FutureReader<u64>,
        FutureReader<u64>,
        bool,
    ), ((u64, u64, bool, bool, bool, bool),)>(&mut *store, "discard")?;
    for scope in 0..scopes {
        for abandon in [false, true] {
            store.set_fuel(200_000_000)?;
            let id = 0x8000_0000 | (scope << 2) | (u32::from(abandon) << 1);
            let wide = u64::MAX - u64::from(id);
            let text = format!("{scope}🦀\0λ");
            let gate = Gate::default();
            let input = FutureReader::new(
                &mut *store,
                Producer(
                    gate.clone(),
                    Some((Resource::<Item>::new_own(id), wide, text.clone())),
                ),
            )?;
            let (result,) = drive(store.run_concurrent(async |a| {
                let mut call =
                    pin!(relay.call_concurrent(a, (input, Resource::new_own(id + 1), abandon)));
                wait_until(call.as_mut(), || gate.pending()).await?;
                a.with(|mut s| s.as_context_mut().gc(None))?;
                gate.release()?;
                call.await
            }))??;
            let result = match result {
                Ok(reader) => {
                    store.gc(None)?;
                    let (packet,) = drive(store.run_concurrent(async |a| {
                        let direct = scope % 2 == 0;
                        let packet = receive
                            .call_concurrent(a, (reader, direct, scope % 4 == 0))
                            .await?;
                        // A direct reader can return before the sender's
                        // delivery callback. Keep driving the Store until
                        // the sender disposes its unused fallback.
                        if direct {
                            poll_fn(|cx| {
                                if drops.lock().unwrap().is_empty() {
                                    cx.waker().wake_by_ref();
                                    Poll::Pending
                                } else {
                                    Poll::Ready(())
                                }
                            })
                            .await;
                        }
                        Ok::<_, wasmtime::Error>(packet)
                    }))??;
                    Ok(packet)
                }
                Err(reason) => Err(reason),
            };
            let mut actual = std::mem::take(&mut *drops.lock().unwrap());
            actual.sort_unstable();
            match result {
                Ok((owner, value, message)) => {
                    wasmtime::ensure!(
                        !abandon
                            && owner.owned()
                            && owner.rep() == id
                            && value == wide
                            && text == message,
                        "changed owning payload"
                    );
                    wasmtime::ensure!(actual == [id + 1], "wrong fallback destructor: {actual:?}");
                }
                Err(error) => {
                    wasmtime::ensure!(
                        abandon && error == "closed" && actual == [id, id + 1],
                        "wrong peer closure or destructor: {actual:?}"
                    );
                }
            }
            store.gc(None)?;
            if let Some(stats) = &stats {
                stats.retired(store, 4, 2)?;
                other.as_ref().unwrap().retired(store, 4, 1)?;
            }
        }
        // Leave one result Ready but unclaimed. Deliver a second owner
        // on the cancellation poll while the last reader remains pending.
        store.set_fuel(200_000_000)?;
        let id = 2 * scope;
        let wide = u64::MAX - u64::from(scope);
        let [ready, crossing, gate, sibling] = std::array::from_fn(|_| Gate::default());
        crossing.0.lock().unwrap().deliver_on_cancel = true;
        let packet = |id| (Resource::<Item>::new_own(id), wide, format!("λ\0{id}🦀"));
        let inputs = (
            FutureReader::new(&mut *store, Producer(ready.clone(), Some(packet(id))))?,
            FutureReader::new(
                &mut *store,
                Producer(crossing.clone(), Some(packet(id + 1))),
            )?,
            FutureReader::new(&mut *store, Producer(gate.clone(), Some(u64::from(scope))))?,
            FutureReader::new(&mut *store, Producer(sibling.clone(), Some(wide)))?,
            scope % 2 == 0,
        );
        let (result,) = drive(store.run_concurrent(async |a| {
            let mut call = pin!(discard.call_concurrent(a, inputs));
            wait_until(call.as_mut(), || {
                ready.pending() && crossing.pending() && gate.pending() && sibling.pending()
            })
            .await?;
            ready.release()?;
            wait_until(call.as_mut(), || ready.0.lock().unwrap().delivered).await?;
            a.with(|mut s| s.as_context_mut().gc(None))?;
            // The native producer may have returned before the guest has
            // processed its callback. Observe Source readiness independently.
            let mut settled = false;
            for _ in 0..1000 {
                if status.call_concurrent(a, ()).await? == (1,) {
                    settled = true;
                    break;
                }
                let mut yielded = false;
                poll_fn(|cx| {
                    if yielded {
                        return Poll::Ready(());
                    }
                    yielded = true;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                })
                .await;
            }
            wasmtime::ensure!(
                settled && drops.lock().unwrap().is_empty(),
                "expected a live unclaimed owner"
            );
            if let Some(leases) = leases {
                let (rows,) = leases.call_concurrent(a, ()).await?;
                wasmtime::ensure!(
                    rows as u32 == 2,
                    "expected Ready and Pending leases, got {rows:#x}"
                );
            }
            gate.release()?;
            wait_until(call.as_mut(), || crossing.cancelled() && sibling.pending()).await?;
            a.with(|mut s| s.as_context_mut().gc(None))?;
            sibling.release()?;
            call.await
        }))??;
        let mut actual = std::mem::take(&mut *drops.lock().unwrap());
        actual.sort_unstable();
        wasmtime::ensure!(
            result == (u64::from(scope), wide, false, true, false, true)
                && crossing.0.lock().unwrap().delivered
                && actual == [id, id + 1],
            "unclaimed and cancelled results: {result:?} drops={actual:?}"
        );
        store.gc(None)?;
        if let Some(stats) = &stats {
            stats.retired(store, 4, 2)?;
        }
        if (scope + 1) % 1000 == 0 {
            println!(
                "typed-owner observed={observed} completed-scopes={}",
                scope + 1
            );
        }
    }
    Ok(())
}

// Reuse the event-6 caller's actual subtask.cancel and ACK checks. A
// future handle takes the same i32 slot as the original mode argument.
#[test]
fn public_typed_future_direct_read_retires_crossing_owner_before_external_ack() {
    let wit = "package test:future-owner@1.0.0;
      interface handles { resource item; }
      world api {
        import handles;
        use handles.{item};
        export run: async func(reader:future<own<item>>)->own<item>;
      }";
    let source = "(ns app) (defn run [reader] (suss.wit.future/read reader))";
    let (_, caller) = include_str!("../fixtures/canonical_event6_caller.wat")
        .split_once("(core module $memory")
        .unwrap();
    let header = r#"(component
      (import "test:future-owner/handles@1.0.0" (instance $handles
        (export "item" (type (sub resource)))))
      (alias export $handles "item" (type $item))
      (type $owned (own $item))
      (type $reader (future $owned))
      (import "ready" (func $ready (result u32)))
      (import "ack" (func $ack))
      (component $callee)
      (instance $callee (instantiate $callee
        (with "test:future-owner/handles@1.0.0" (instance $handles))))
      (alias export $callee "run" (func $run))
      (core module $memory"#;
    let template = wat::parse_str(
        format!("{header}{caller}").replace(r#"(param "mode" u32)"#, r#"(param "reader" $reader)"#),
    )
    .unwrap();
    for (_, bytes) in typed_endpoints::variants("direct-read-cancel", source, wit, &["run"], &[]) {
        let composed =
            crate::typed_wit::cancellation_caller("direct-read-cancel", &bytes, &template);
        let component = Component::new(engine(), composed).unwrap();
        let mut store = Store::new(engine(), ());
        let result = cancel_direct(&mut store, &component);
        drop(store);
        result.expect("external cancellation of direct read");
    }
}

fn cancel_direct(store: &mut Store<()>, component: &Component) -> wasmtime::Result<()> {
    let gate = Gate::default();
    gate.0.lock().unwrap().deliver_on_cancel = true;
    let drops = Arc::new(Mutex::new(Vec::new()));
    let trace = drops.clone();
    let mut linker = Linker::new(engine());
    linker
        .instance("test:future-owner/handles@1.0.0")?
        .resource("item", ResourceType::host::<Item>(), move |_, rep| {
            trace.lock().unwrap().push(rep);
            Ok(())
        })?;
    let pending = gate.clone();
    linker.root().func_wrap("ready", move |_, (): ()| {
        Ok((u32::from(pending.pending()),))
    })?;
    let at_ack = gate.clone();
    linker.root().func_wrap("ack", move |_, (): ()| {
        wasmtime::ensure!(
            at_ack.cancelled()
                && at_ack.0.lock().unwrap().delivered
                && *drops.lock().unwrap() == [42],
            "owner must retire before cancellation acknowledgment"
        );
        Ok(())
    })?;
    store.set_fuel(200_000_000)?;
    let instance = drive(linker.instantiate_async(&mut *store, component))?;
    let run = instance
        .get_typed_func::<(FutureReader<Resource<Item>>,), (u32,)>(&mut *store, "cancel-run")?;
    let reader = FutureReader::new(
        &mut *store,
        Producer(gate, Some(Resource::<Item>::new_own(42))),
    )?;
    let result = drive(store.run_concurrent(async |a| run.call_concurrent(a, (reader,)).await))??;
    wasmtime::ensure!(result == (99,), "missing cancellation receipt");
    Ok(())
}
