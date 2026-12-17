//! Original Suss fixture, MIT OR Apache-2.0. Incoming host resource reps
//! distinguish the primary from the fallback independently of the data bytes.
use super::*;
use wasmtime::component::{Resource, ResourceType};

struct Item;
const API:&str="package test:future-owner@1.0.0;
interface handles { resource item; }
world api {
  import handles;
  use handles.{item};
  type packet = tuple<own<item>,u64,string>;
  export relay:async func(incoming:future<packet>, fallback:own<item>, abandon:bool)->result<packet,string>;
}";
const PROGRAM: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn relay [incoming fallback abandon]
  (future
    (let [schema "tuple<own<test:future-owner/handles@1.0.0#item>,u64,string>"
          value (await (suss.wit.future/read incoming))
          duplicate (try (suss.wit.future/write schema value value) false (catch :default e true))
          invalid (try (suss.wit.future/write schema value [fallback -1 "invalid"]) false (catch :default e true))
          pair (suss.wit.future/write schema value [fallback 0 "fallback"])
          reader (nth pair 0)
          writer (nth pair 1)
          stale (try (suss.resource/close! (nth value 0)) false (catch :default e true))]
      (if (and duplicate invalid stale)
        (if abandon
          (do (suss.resource/close! reader)
              (if (await writer) (throw "closed peer") [:err "closed"]))
          (let [received (await (suss.wit.future/read reader))]
            (if (await writer) [:ok received] (throw "lost owner"))))
        (throw "invalid ownership state")))))"#;

#[test]
fn public_typed_future_owns_nested_payloads_and_retires_every_unconsumed_owner() {
    let scopes = typed_futures::scopes();
    for (observed, bytes) in typed_futures::variants("typed-owner", PROGRAM, API, &["relay"], &[]) {
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        let result = run(&mut store, &component, observed, scopes);
        drop(store);
        result.expect("typed ownership transfer");
        println!(
            "typed-owner observed={observed} scopes={scopes} independently-returned-owners={scopes} canonical-destructors={} duplicate-and-invalid-reservations-rejected={} stale-rejections={}",
            scopes * 3,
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
    type Packet = (Resource<Item>, u64, String);
    let relay = instance
        .get_typed_func::<(FutureReader<Packet>, Resource<Item>, bool), (Result<Packet, String>,)>(
            &mut *store,
            "relay",
        )?;
    let stats = observed
        .then(|| typed_futures::Counters::get(store, instance, 1))
        .transpose()?;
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
                stats.retired(store, 2, 2)?;
            }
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
