//! Synchronous public task cancellation must wake a passively suspended driver.
use super::{Counter, artifact, async_ownership_stats, canonical_stats};
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store,
    component::{Component, Linker, Resource, ResourceTable, ResourceType},
};
#[path = "standalone_owned_parking_stats.rs"]
mod parking_stats;
#[path = "standalone_owned_wake_stats.rs"]
mod wake_stats;
const PROVIDER: &str = "test:owned-passive-cancel/storage@1.0.0";
const WIT: &str = r#"package test:owned-passive-cancel@1.0.0;
interface storage {resource counter;}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:own<counter>,ticket:u32,wide:u64)->u64;
 export run-alt:async func(owner:own<counter>,ticket:u32,wide:u64)->u64;
 export ready:func(ticket:u32,phase:u32)->bool;
 export cancel:func(ticket:u32)->bool;
 export signal:func(ticket:u32,phase:u32)->bool;
 export view:func()->tuple<u32,u32,u32>;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gates {}) (def tasks {}) (def stages {}) (def closed 0)
(defn work [owner ticket wide]
 (future
  (let [done (suss.async/completion)
        task (future
              (let [body (suss.async/completion)]
               (set! gates (assoc gates [ticket 0] body))
               (set! stages (assoc stages ticket 1))
               (try (await body)
                (finally
                 (let [cleanup (suss.async/completion)]
                  (set! gates (assoc gates [ticket 1] cleanup))
                  (set! stages (assoc stages ticket 2))
                  (await cleanup)
                  (suss.resource/close! owner)
                  (set! closed (inc closed))
                  (set! gates (dissoc gates [ticket 0] [ticket 1]))
                  (set! tasks (dissoc tasks ticket))
                  (set! stages (assoc stages ticket 3))
                  (suss.async/resolve! done wide))))))]
   (set! tasks (assoc tasks ticket task))
   (let [result (await done)]
    (assert (= (suss.internal.async/status task) (if (= ticket 1) 3 1))) result))))
(defn run [owner ticket wide] (work owner ticket wide))
(defn run-alt [owner ticket wide] (work owner ticket wide))
(defn ready [ticket phase] (= (get stages ticket 0) (+ phase 1)))
(defn cancel [ticket]
 (if-let [task (get tasks ticket)]
  (let [before [stages closed] result (suss.async/cancel! task)]
   (assert (= before [stages closed]))
   (assert (false? (suss.async/cancel! task))) result) false))
(defn signal [ticket phase]
 (if-let [gate (get gates [ticket phase])]
  (let [before [stages closed] result (suss.async/resolve! gate nil)]
   (assert (= before [stages closed]))
   (assert (false? (suss.async/resolve! gate nil))) result) false))
(defn view [] (list closed (count gates) (count tasks)))"#;
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&c).unwrap()
    })
}
fn drive<T>(future: impl Future<Output = wasmtime::Result<T>>) -> wasmtime::Result<T> {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if Instant::now() >= deadline {
                    return Err(wasmtime::Error::msg(
                        "owned passive synchronous cancel deadline",
                    ));
                }
                std::thread::yield_now();
            }
        }
    }
}
#[derive(Default)]
struct Trace {
    closes: Vec<(u64, usize)>,
}
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
}
#[test]
fn synchronous_task_cancel_wakes_passive_cleanup_and_preserves_pending_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "ready", "cancel", "signal", "view"]
            .into_iter()
            .map(|name| (name.to_owned(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "owned-passive-cancel compiler-source-sha256={} async-imports=0 source-cancel=true",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let parking_base = parking_stats::instrument(&original);
    artifact("owned-passive-cancel-parking-observer-base", &parking_base);
    let observed = wake_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&parking_base),
    ));
    assert!(observed.starts_with(&parking_base));
    let scopes =
        std::env::var("SUSS_PASSIVE_CANCEL_SCOPES").map_or(64usize, |s| s.parse().unwrap());
    assert!(scopes > 0);
    let mut failures = Vec::new();
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("owned-passive-cancel-source-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [PROVIDER]
        );
        for distinct in [false, true] {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let drops = Arc::new(AtomicUsize::new(0));
            let mut linker = Linker::<State>::new(engine());
            linker
                .instance(PROVIDER)
                .unwrap()
                .resource(
                    "counter",
                    ResourceType::host::<Box<Counter>>(),
                    |mut store, rep| {
                        let owner = store
                            .data_mut()
                            .table
                            .delete(Resource::<Box<Counter>>::new_own(rep))?;
                        store
                            .data()
                            .trace
                            .lock()
                            .unwrap()
                            .closes
                            .push((owner.value, (&*owner as *const Counter) as usize));
                        drop(owner);
                        Ok(())
                    },
                )
                .unwrap();
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(linker.instantiate_async(&mut store, &component)) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    failures.push(format!("observed={observe} distinct={distinct} Store consumed before initialize trace: {error:#}"));
                    continue;
                }
            };
            let run = instance
                .get_typed_func::<(Resource<Box<Counter>>, u32, u64), (u64,)>(&mut store, "run")
                .unwrap();
            let other = instance
                .get_typed_func::<(Resource<Box<Counter>>, u32, u64), (u64,)>(
                    &mut store,
                    if distinct { "run-alt" } else { "run" },
                )
                .unwrap();
            let ready = instance
                .get_typed_func::<(u32, u32), (bool,)>(&mut store, "ready")
                .unwrap();
            let cancel = instance
                .get_typed_func::<(u32,), (bool,)>(&mut store, "cancel")
                .unwrap();
            let signal = instance
                .get_typed_func::<(u32, u32), (bool,)>(&mut store, "signal")
                .unwrap();
            let view = instance
                .get_typed_func::<(), ((u32, u32, u32),)>(&mut store, "view")
                .unwrap();
            let counters = if observe {
                [
                    "wake-stats",
                    "async-retirement-stats",
                    "async-retirement-stats-1",
                ]
                .into_iter()
                .map(|name| {
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap()
                })
                .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let memory = observe.then(|| {
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap()
            });
            let journal = observe.then(|| {
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap()
            });
            let parking = observe.then(|| {
                ["wake-written-stats", "dispatch-needed"].map(|name| {
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap()
                })
            });
            let mut failure = None;
            let mut started = 0;
            let mut completed = 0;
            let mut peak_rep = 0;
            let mut last_phase = 0;
            let mut last_cancelled = false;
            for scope in 0..scopes {
                store.set_fuel(100_000_000).unwrap();
                trace.lock().unwrap().closes.clear();
                let values = [
                    u64::MAX.wrapping_sub(scope as u64),
                    9_007_199_254_740_993 + scope as u64,
                ];
                let mut owners = Vec::new();
                let mut addresses = Vec::new();
                for value in values {
                    let counter = Box::new(Counter {
                        value,
                        drops: drops.clone(),
                    });
                    addresses.push((&*counter as *const Counter) as usize);
                    let owner = store.data_mut().table.push(counter).unwrap();
                    peak_rep = peak_rep.max(owner.rep());
                    owners.push(owner);
                    started += 1;
                }
                let second = owners.pop().unwrap();
                let first = owners.pop().unwrap();
                let (mut av, mut bv) = (None, None);
                let mut phase = 0;
                let mut checks = 0;
                let mut last_quiet_fuel = None;
                let mut quiet_turns = 0;
                let mut cancelled = false;
                let outcome=drive(store.run_concurrent(async |accessor|{
     let mut a=pin!(run.call_concurrent(accessor,(first,1,values[0])));let mut b=pin!(other.call_concurrent(accessor,(second,2,values[1])));
     std::future::poll_fn(|cx|{
      if bv.is_none(){match b.as_mut().poll(cx){Poll::Ready(Ok((value,)))=>bv=Some(value),Poll::Ready(Err(error))=>return Poll::Ready(Err(error)),Poll::Pending=>()}}
      if av.is_none(){match a.as_mut().poll(cx){Poll::Ready(Ok((value,)))=>av=Some(value),Poll::Ready(Err(error))=>return Poll::Ready(Err(error)),Poll::Pending=>()}}
      let step=accessor.with(|mut access|->wasmtime::Result<bool>{let mut store=access.as_context_mut();match phase{
       0=>{if !ready.call(&mut store,(1,0))?.0||!ready.call(&mut store,(2,0))?.0{return Ok(false);}assert!(av.is_none()&&bv.is_none());phase=5;}
       5=>{assert!(av.is_none()&&bv.is_none());let before=store.get_fuel()?;
        let parked=if let Some(probes)=parking{probes[0].call(&mut store,())?.0==0 && probes[1].call(&mut store,())?.0==0}else{true};
        if last_quiet_fuel==Some(before)&&parked{quiet_turns+=1;}else{quiet_turns=0;}last_quiet_fuel=Some(store.get_fuel()?);
        if quiet_turns<4{return Ok(false);}store.gc(None)?;checks+=1;
        if let Some(probes)=parking{assert_eq!(probes[0].call(&mut store,())?.0,0);assert_eq!(probes[1].call(&mut store,())?.0,0);println!("owned-passive-cancel parked-before-cancel=true written=0 dispatch-needed=0 both-roots-Pending=true observed={observe} distinct={distinct} scope={scope}");}
        assert!(cancel.call(&mut store,(1,))?.0);cancelled=true;phase=1;}
       1=>{assert!(av.is_none()&&bv.is_none());if !ready.call(&mut store,(1,1))?.0{return Ok(false);}assert!(ready.call(&mut store,(2,0))?.0);store.gc(None)?;checks+=1;assert!(signal.call(&mut store,(1,1))?.0);phase=2;}
       2=>{assert!(bv.is_none(),"unreleased sibling stays Pending after target cancellation cleanup");if av.is_none(){return Ok(false);}assert_eq!(av,Some(values[0]));assert_eq!(trace.lock().unwrap().closes,[(values[0],addresses[0])]);assert!(ready.call(&mut store,(2,0))?.0);assert!(signal.call(&mut store,(2,0))?.0);phase=3;}
       3=>{if !ready.call(&mut store,(2,1))?.0{return Ok(false);}assert!(signal.call(&mut store,(2,1))?.0);phase=4;}
       4=>return Ok(bv.is_some()),_=>unreachable!()};Ok(false)});
      match step{Ok(true)=>Poll::Ready(Ok(())),Err(error)=>Poll::Ready(Err(error)),Ok(false)=>{cx.waker().wake_by_ref();Poll::Pending}}
     }).await
    })).and_then(|value|value);
                last_phase = phase;
                last_cancelled = cancelled;
                if let Err(error) = outcome {
                    failure = Some(error);
                    break;
                }
                assert_eq!((av, bv), (Some(values[0]), Some(values[1])));
                assert_eq!(checks, 2);
                assert_eq!(
                    trace.lock().unwrap().closes,
                    [(values[0], addresses[0]), (values[1], addresses[1])]
                );
                assert_eq!(drops.load(Ordering::SeqCst), started);
                assert!(store.data().table.is_empty());
                let healthy = (|| -> wasmtime::Result<()> {
                    assert_eq!(
                        view.call(&mut store, ())?.0,
                        ((2 * (scope + 1)) as u32, 0, 0)
                    );
                    drive(store.gc_async(None))?;
                    for counter in &counters {
                        assert_eq!(counter.call(&mut store, ())?.0, 0);
                    }
                    if let Some(memory) = memory {
                        assert_eq!(memory.call(&mut store, ())?.0, 0);
                    }
                    if let Some(journal) = journal {
                        assert_eq!(journal.call(&mut store, ())?.0, 0);
                    }
                    Ok(())
                })();
                if let Err(error) = healthy {
                    failure = Some(error);
                    break;
                }
                completed += 1;
            }
            drop(store);
            assert_eq!(drops.load(Ordering::SeqCst), started);
            if let Some(error) = failure {
                let close_count = trace.lock().unwrap().closes.len();
                failures.push(format!("observed={observe} distinct={distinct} completed={completed} phase={last_phase} successful-cancel-export-return={} wholeStoreConsumed=true native-closes={close_count} backing-drops={started} error={error:#}", last_cancelled));
            } else {
                assert_eq!(completed, scopes);
                assert!(peak_rep <= 1);
                println!(
                    "owned-passive-cancel observed={observe} distinct={distinct} scopes={completed} cancelled-child-cleanup=true no-inline=true duplicate-cancel-false=true sibling-Pending-at-target-return=true exact-wide-backing-values-addresses=true native-closes={} native-slots=2 checked-Pending-GC={} checked-return-GC={completed} source-gates-tasks=0 healthy-wake-driver-canonical-journal=0-if-observed",
                    2 * completed,
                    2 * completed
                );
            }
        }
    }
    assert!(
        failures.is_empty(),
        "actual passive synchronous task cancellation failures: {failures:?}"
    );
}
