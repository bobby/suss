//! A fatal native/VM error retires the Store with its unrelated Pending sibling.
use super::{artifact, canonical_stats, core_modules, drive, engine, wake_stats};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::Poll,
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store, StoreContextMut,
    component::{Component, Linker},
};
#[path = "async_owned_fault_injection.rs"]
mod injection;
const WIT: &str = r#"package test:ordinary-faults;
world api {
 record packet {wide:u64,label:string,items:list<option<u64>>}
 import probe:func(ticket:u32,phase:u32);
 export run:async func(ticket:u32,wide:u64,caught:bool)->packet;
 export run-alt:async func(ticket:u32,wide:u64,caught:bool)->packet;
 export ready:func(ticket:u32,phase:u32)->bool;
 export signal:func(ticket:u32,phase:u32)->bool;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gates {}) (def finished 0)
(defn packet [ticket wide] {:wide wide :label (str "packet-λ🦀" ticket) :items [[:some wide] [:none]]})
(defn work [ticket wide caught]
 (future
  (try
   (let [gate (suss.async/completion)]
    (set! gates (assoc gates [ticket 0] gate))
    (try
     (await gate)
     (if caught (throw "source-body-error") nil)
     (host/probe ticket 0) (packet ticket wide)
     (catch :default error (host/probe ticket 1) (packet ticket wide))
     (finally
      (let [cleanup (suss.async/completion)]
       (set! gates (assoc gates [ticket 1] cleanup))
       (await cleanup)
       (set! finished (inc finished))
       (host/probe ticket 2)
       (set! gates (dissoc gates [ticket 0] [ticket 1]))))))
   (catch :default error (host/probe ticket 3) (packet ticket wide)))))
(defn run [ticket wide caught] (work ticket wide caught))
(defn run-alt [ticket wide caught] (work ticket wide caught))
(defn ready [ticket phase] (contains? gates [ticket phase]))
(defn signal [ticket phase]
 (if-let [gate (get gates [ticket phase])]
  (let [before finished done (suss.async/resolve! gate nil)]
   (assert (= before finished)) (assert (false? (suss.async/resolve! gate nil))) done) false))"#;
#[derive(
    Debug,
    PartialEq,
    wasmtime::component::ComponentType,
    wasmtime::component::Lift,
    wasmtime::component::Lower,
)]
#[component(record)]
struct Packet {
    wide: u64,
    label: String,
    items: Vec<Option<u64>>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Healthy,
    NativeBody,
    NativeCleanup,
    VmWrite,
    VmFree,
}
#[derive(Default)]
struct Trace {
    probes: Vec<(u32, u32)>,
    stores_dropped: u32,
}
struct State {
    mode: Mode,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.trace.lock().unwrap().stores_dropped += 1;
    }
}
#[test]
fn ordinary_native_and_vm_faults_consume_store_without_recovery_or_pending_sibling_replay() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        imports: vec![("probe".into(), Symbol::namespaced("host", "probe"))],
        exports: ["run", "run-alt", "ready", "signal"]
            .into_iter()
            .map(|name| (name.to_owned(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    println!(
        "ordinary-faults compiler-source-sha256={} async-imports=0 sync-imports=1",
        suss_compile::compiler_source_sha256()
    );
    let production = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact("ordinary-fault-production", &production);
    for mode in [
        Mode::Healthy,
        Mode::NativeBody,
        Mode::NativeCleanup,
        Mode::VmWrite,
        Mode::VmFree,
    ] {
        let original = if matches!(mode, Mode::VmWrite | Mode::VmFree) {
            let (bytes, function) = injection::trap_ordinary_codec(
                &production,
                "return-result",
                if mode == Mode::VmWrite { 2 } else { 5 },
                2,
            );
            let before = core_modules(&production);
            let after = core_modules(&bytes);
            assert_eq!(before.len(), after.len());
            assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);
            println!(
                "ordinary-fault-injection mode={mode:?} function={function} original-instructions-retained=true one-real-unreachable=true other-core-modules-identical=true"
            );
            bytes
        } else {
            production.clone()
        };
        let observed = wake_stats::instrument_drivers(&canonical_stats::instrument(&original), 2);
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("ordinary-fault-{mode:?}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
                ["probe"]
            );
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut linker = Linker::<State>::new(engine());
            linker
                .root()
                .func_wrap(
                    "probe",
                    |ctx: StoreContextMut<'_, State>,
                     (ticket, phase): (u32, u32)|
                     -> wasmtime::Result<()> {
                        ctx.data()
                            .trace
                            .lock()
                            .unwrap()
                            .probes
                            .push((ticket, phase));
                        if ticket == 10
                            && ((ctx.data().mode == Mode::NativeBody && phase == 0)
                                || (ctx.data().mode == Mode::NativeCleanup && phase == 2))
                        {
                            return Err(wasmtime::Error::msg("ordinary-native-fault"));
                        }
                        Ok(())
                    },
                )
                .unwrap();
            let mut store = Store::new(
                engine(),
                State {
                    mode,
                    trace: trace.clone(),
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(linker.instantiate_async(&mut store, &component)) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    panic!("Store consumed before initialization error: {error:#}")
                }
            };
            let run = instance
                .get_typed_func::<(u32, u64, bool), (Packet,)>(&mut store, "run")
                .unwrap();
            let other = instance
                .get_typed_func::<(u32, u64, bool), (Packet,)>(&mut store, "run-alt")
                .unwrap();
            let ready = instance
                .get_typed_func::<(u32, u32), (bool,)>(&mut store, "ready")
                .unwrap();
            let signal = instance
                .get_typed_func::<(u32, u32), (bool,)>(&mut store, "signal")
                .unwrap();
            let counters = if observe {
                ["wake-stats", "driver-stats", "driver-stats-1"]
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
            let (mut av, mut bv) = (None, None);
            let mut phase = 0;
            let mut pending_collections = 0;
            let outcome = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(
                    accessor,
                    (
                        10,
                        u64::MAX,
                        matches!(mode, Mode::Healthy | Mode::VmWrite | Mode::VmFree)
                    )
                ));
                let mut b =
                    pin!(other.call_concurrent(accessor, (20, 9_007_199_254_740_993, false)));
                std::future::poll_fn(|cx| {
                    if bv.is_none() {
                        match b.as_mut().poll(cx) {
                            Poll::Ready(Ok((value,))) => bv = Some(value),
                            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                            Poll::Pending => (),
                        }
                    }
                    if av.is_none() {
                        match a.as_mut().poll(cx) {
                            Poll::Ready(Ok((value,))) => av = Some(value),
                            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                            Poll::Pending => (),
                        }
                    }
                    let step = accessor.with(|mut access| -> wasmtime::Result<bool> {
                        let mut store = access.as_context_mut();
                        match phase {
                            0 => {
                                if !ready.call(&mut store, (10, 0))?.0
                                    || !ready.call(&mut store, (20, 0))?.0
                                {
                                    return Ok(false);
                                }
                                assert!(av.is_none() && bv.is_none());
                                store.gc(None)?;
                                pending_collections += 1;
                                assert!(signal.call(&mut store, (10, 0))?.0);
                                phase = 1;
                            }
                            1 => {
                                assert!(bv.is_none(), "unreleased sibling must stay Pending");
                                if !ready.call(&mut store, (10, 1))?.0 {
                                    return Ok(false);
                                }
                                store.gc(None)?;
                                pending_collections += 1;
                                assert!(signal.call(&mut store, (10, 1))?.0);
                                phase = 2;
                            }
                            2 => {
                                assert!(
                                    bv.is_none(),
                                    "sibling must remain Pending through A completion/failure"
                                );
                                if av.is_none() {
                                    return Ok(false);
                                }
                                if mode != Mode::Healthy {
                                    return Err(wasmtime::Error::msg(
                                        "fault did not abort first invocation",
                                    ));
                                }
                                assert_eq!(
                                    av.as_ref().unwrap(),
                                    &Packet {
                                        wide: u64::MAX,
                                        label: "packet-λ🦀10".into(),
                                        items: vec![Some(u64::MAX), None]
                                    }
                                );
                                assert!(signal.call(&mut store, (20, 0))?.0);
                                phase = 3;
                            }
                            3 => {
                                if !ready.call(&mut store, (20, 1))?.0 {
                                    return Ok(false);
                                }
                                assert!(signal.call(&mut store, (20, 1))?.0);
                                phase = 4;
                            }
                            4 => return Ok(bv.is_some()),
                            _ => unreachable!(),
                        }
                        Ok(false)
                    });
                    match step {
                        Ok(true) => Poll::Ready(Ok(())),
                        Err(error) => Poll::Ready(Err(error)),
                        Ok(false) => {
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        }
                    }
                })
                .await
            }))
            .and_then(|value| value);
            // Only a healthy control may collect or inspect any guest state after return.
            let outcome = if mode == Mode::Healthy {
                outcome.and_then(|()| {
                    assert_eq!(
                        bv.as_ref().unwrap(),
                        &Packet {
                            wide: 9_007_199_254_740_993,
                            label: "packet-λ🦀20".into(),
                            items: vec![Some(9_007_199_254_740_993), None]
                        }
                    );
                    drive(store.gc_async(None))?;
                    for counter in &counters {
                        assert_eq!(counter.call(&mut store, ())?.0, 0);
                    }
                    if let Some(memory) = memory {
                        assert_eq!(memory.call(&mut store, ())?.0, 0);
                    }
                    Ok(())
                })
            } else {
                outcome
            };
            drop(store);
            let trace = trace.lock().unwrap();
            assert_eq!(trace.stores_dropped, 1);
            if mode == Mode::Healthy {
                outcome.unwrap();
                assert_eq!(trace.probes, [(10, 1), (10, 2), (20, 0), (20, 2)]);
                assert_eq!(pending_collections, 2);
            } else {
                let error = outcome.unwrap_err();
                let diagnostic = format!("{error:#}");
                assert!(!diagnostic.contains("fault did not abort"));
                if matches!(mode, Mode::NativeBody | Mode::NativeCleanup) {
                    assert!(diagnostic.contains("ordinary-native-fault"), "{diagnostic}");
                } else {
                    assert!(diagnostic.contains("unreachable"), "{diagnostic}");
                }
                assert!(bv.is_none());
                assert_eq!(
                    trace.probes,
                    match mode {
                        Mode::NativeBody => vec![(10, 0)],
                        Mode::NativeCleanup => vec![(10, 0), (10, 2)],
                        _ => vec![(10, 1), (10, 2)],
                    }
                );
            }
            println!(
                "ordinary-fault mode={mode:?} observed={observe} consumed-stores=1 pending-sibling-unreleased={} native-probes={:?} no-guest-reentry-after-error=true",
                mode != Mode::Healthy,
                trace.probes
            );
        }
    }
}
