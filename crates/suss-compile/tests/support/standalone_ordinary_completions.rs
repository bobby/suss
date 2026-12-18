//! Concurrent Source-only completion/cleanup, independently decoded by Rust.
use super::{artifact, canonical_stats, drive, engine, wake_stats};
use std::{future::Future, pin::pin, task::Poll};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker},
};
const WIT: &str = r#"package test:standalone-completions@1.0.0;
world api {
 record packet { wide:u64,label:string,items:list<option<u64>> }
 export run:async func(ticket:u32,value:packet,mode:u32)->result<packet,string>;
 export run-alt:async func(ticket:u32,value:packet,mode:u32)->result<packet,string>;
 export ready:func(ticket:u32,phase:u32)->bool;
 export signal:func(ticket:u32,phase:u32,value:u64,reject:bool)->bool;
 export view:func()->tuple<u32,u32,u32,u32,u32>;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gates {}) (def bodies 0) (def finished 0) (def caught 0) (def last-ticket 0)
(def ^:dynamic *ticket* 0)
(defn work [ticket packet mode suffix]
 (future (binding [*ticket* ticket]
  (let [gate (suss.async/completion)]
   (assert (not (contains? gates [ticket 0])))
   (set! gates (assoc gates [ticket 0] gate))
   (try
    (let [outcome
      (try
       (let [delta (await gate)]
        (assert (= *ticket* ticket))
        (if (= mode 1) (suss.result/err (str "typed-" ticket))
         (if (= mode 2) (throw "source-body-error")
          (suss.result/ok (assoc packet :label (str (:label packet) suffix)
                            :items (conj (:items packet) delta))))))
       (catch :default error (set! caught (inc caught)) (suss.result/err (str "caught-" ticket))))]
     (set! bodies (inc bodies)) outcome)
    (finally
     (let [cleanup (suss.async/completion)]
      (set! gates (assoc gates [ticket 1] cleanup))
      (await cleanup)
      (assert (= *ticket* ticket))
      (set! gates (dissoc gates [ticket 0] [ticket 1]))
      (set! finished (inc finished)) (set! last-ticket ticket))))))))
(defn run [ticket packet mode] (work ticket packet mode "|run"))
(defn run-alt [ticket packet mode] (work ticket packet mode "|alt"))
(defn ready [ticket phase] (contains? gates [ticket phase]))
(defn signal [ticket phase value reject]
 (if-let [gate (get gates [ticket phase])]
  (let [before [bodies finished caught]
        done (if reject (suss.async/reject! gate "source-rejection") (suss.async/resolve! gate value))]
   (assert (= before [bodies finished caught]))
   (assert (false? (suss.async/resolve! gate 999))) done) false))
(defn view [] (list bodies finished caught last-ticket (count gates)))"#;
#[derive(
    Debug,
    Clone,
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
type Outcome = Result<Packet, String>;
fn expected(mut packet: Packet, ticket: u32, mode: u32, suffix: &str, delta: u64) -> Outcome {
    match mode {
        1 => Err(format!("typed-{ticket}")),
        2 | 3 => Err(format!("caught-{ticket}")),
        _ => {
            packet.label.push_str(suffix);
            packet.items.push(Some(delta));
            Ok(packet)
        }
    }
}
#[test]
fn concurrent_manual_completions_keep_data_cleanup_and_invocation_state_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "ready", "signal", "view"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty() && options.imports.is_empty());
    println!(
        "ordinary-manual-pair compiler-source-sha256={} selected-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = wake_stats::instrument_drivers(&canonical_stats::instrument(&original), 2);
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_STANDALONE_COMPLETION_SCOPES")
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(10_000);
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("ordinary-manual-pair-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(component.component_type().imports(engine()).count(), 0);
        for distinct in [false, true] {
            let mut store = Store::new(engine(), ());
            store.set_fuel(100_000_000).unwrap();
            let instance =
                match drive(Linker::new(engine()).instantiate_async(&mut store, &component)) {
                    Ok(value) => value,
                    Err(error) => {
                        drop(store);
                        panic!("failed Store consumed before initialization trace: {error:#}")
                    }
                };
            let run = instance
                .get_typed_func::<(u32, Packet, u32), (Outcome,)>(&mut store, "run")
                .unwrap();
            let other = instance
                .get_typed_func::<(u32, Packet, u32), (Outcome,)>(
                    &mut store,
                    if distinct { "run-alt" } else { "run" },
                )
                .unwrap();
            let ready = instance
                .get_typed_func::<(u32, u32), (bool,)>(&mut store, "ready")
                .unwrap();
            let signal = instance
                .get_typed_func::<(u32, u32, u64, bool), (bool,)>(&mut store, "signal")
                .unwrap();
            let view = instance
                .get_typed_func::<(), ((u32, u32, u32, u32, u32),)>(&mut store, "view")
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
            let mut failure = None;
            let mut caught_total = 0u32;
            let mut completed = 0usize;
            let mut last_finished = 0u32;
            for scope in 0..scopes {
                store.set_fuel(100_000_000).unwrap();
                let tickets = [2 * scope as u32 + 1, 2 * scope as u32 + 2];
                let modes = [(scope % 11 % 4) as u32, (scope % 13 % 4) as u32];
                let wide = [u64::MAX, 9_007_199_254_740_993, scope as u64][scope % 3];
                let input = [
                    Packet {
                        wide,
                        label: format!("a:{}:λ\0🦀𝄞", scope % 7),
                        items: vec![None, Some(wide)],
                    },
                    Packet {
                        wide: wide ^ 0x55,
                        label: format!("b:{}:𝄞\0λ", scope % 5),
                        items: vec![Some(0), None],
                    },
                ];
                let delta = [17 + scope as u64 % 5, 29 + scope as u64 % 7];
                let wanted = [
                    expected(input[0].clone(), tickets[0], modes[0], "|run", delta[0]),
                    expected(
                        input[1].clone(),
                        tickets[1],
                        modes[1],
                        if distinct { "|alt" } else { "|run" },
                        delta[1],
                    ),
                ];
                let order = if scope % 2 == 0 { [0, 1] } else { [1, 0] };
                let base = 2 * scope as u32;
                let mut results: [Option<Outcome>; 2] = [None, None];
                let mut stage = 0u32;
                let mut gc_count = 0usize;
                let outcome = drive(store.run_concurrent(async |accessor| {
                    let mut a = pin!(
                        run.call_concurrent(accessor, (tickets[0], input[0].clone(), modes[0]))
                    );
                    let mut b = pin!(
                        other.call_concurrent(accessor, (tickets[1], input[1].clone(), modes[1]))
                    );
                    std::future::poll_fn(|cx| {
                        for i in 0..2 {
                            if results[i].is_none() {
                                let poll = if i == 0 {
                                    a.as_mut().poll(cx)
                                } else {
                                    b.as_mut().poll(cx)
                                };
                                match poll {
                                    Poll::Ready(Ok((value,))) => results[i] = Some(value),
                                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                                    Poll::Pending => (),
                                }
                            }
                        }
                        let step = accessor.with(|mut access| -> wasmtime::Result<bool> {
                            let mut store = access.as_context_mut();
                            match stage {
                                0 => {
                                    if !ready.call(&mut store, (tickets[0], 0))?.0
                                        || !ready.call(&mut store, (tickets[1], 0))?.0
                                    {
                                        return Ok(false);
                                    }
                                    assert!(results.iter().all(Option::is_none));
                                    assert_eq!(
                                        view.call(&mut store, ())?.0,
                                        (base, base, caught_total, last_finished, 2)
                                    );
                                    store.gc(None)?;
                                    gc_count += 1;
                                    let i = order[0];
                                    assert!(
                                        signal
                                            .call(
                                                &mut store,
                                                (tickets[i], 0, delta[i], modes[i] == 3)
                                            )?
                                            .0
                                    );
                                    stage = 1;
                                }
                                1 => {
                                    let i = order[0];
                                    if !ready.call(&mut store, (tickets[i], 1))?.0 {
                                        return Ok(false);
                                    }
                                    assert!(results.iter().all(Option::is_none));
                                    let j = order[1];
                                    assert!(
                                        signal
                                            .call(
                                                &mut store,
                                                (tickets[j], 0, delta[j], modes[j] == 3)
                                            )?
                                            .0
                                    );
                                    stage = 2;
                                }
                                2 => {
                                    let i = order[1];
                                    if !ready.call(&mut store, (tickets[i], 1))?.0 {
                                        return Ok(false);
                                    }
                                    assert!(results.iter().all(Option::is_none));
                                    store.gc(None)?;
                                    gc_count += 1;
                                    let state = view.call(&mut store, ())?.0;
                                    assert_eq!((state.0, state.1, state.4), (base + 2, base, 4));
                                    assert!(signal.call(&mut store, (tickets[i], 1, 0, false))?.0);
                                    stage = 3;
                                }
                                3 => {
                                    let i = order[1];
                                    if results[i].is_none() {
                                        return Ok(false);
                                    }
                                    let j = order[0];
                                    assert!(
                                        results[j].is_none(),
                                        "unreleased sibling must remain Pending"
                                    );
                                    assert_eq!(results[i].as_ref().unwrap(), &wanted[i]);
                                    let state = view.call(&mut store, ())?.0;
                                    assert_eq!(
                                        (state.1, state.3, state.4),
                                        (base + 1, tickets[i], 2)
                                    );
                                    assert!(signal.call(&mut store, (tickets[j], 1, 0, false))?.0);
                                    stage = 4;
                                }
                                4 => {
                                    if results.iter().any(Option::is_none) {
                                        return Ok(false);
                                    }
                                    return Ok(true);
                                }
                                _ => unreachable!(),
                            }
                            Ok(false)
                        });
                        match step {
                            Err(error) => Poll::Ready(Err(error)),
                            Ok(true) => Poll::Ready(Ok(())),
                            Ok(false) => {
                                cx.waker().wake_by_ref();
                                Poll::Pending
                            }
                        }
                    })
                    .await
                }))
                .and_then(|value| value);
                if let Err(error) = outcome {
                    failure = Some(error);
                    break;
                }
                assert_eq!(results, [Some(wanted[0].clone()), Some(wanted[1].clone())]);
                assert_eq!(gc_count, 2);
                caught_total += modes.iter().filter(|mode| **mode >= 2).count() as u32;
                match view.call(&mut store, ()) {
                    Ok((state,)) => assert_eq!(
                        state,
                        (base + 2, base + 2, caught_total, tickets[order[0]], 0)
                    ),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
                if let Err(error) = drive(store.gc_async(None)) {
                    failure = Some(error);
                    break;
                }
                for counter in &counters {
                    match counter.call(&mut store, ()) {
                        Ok((live,)) => assert_eq!(
                            live, 0,
                            "healthy scope{scope} must retire every actual driver/wake row"
                        ),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                if failure.is_some() {
                    break;
                }
                if let Some(memory) = memory {
                    match memory.call(&mut store, ()) {
                        Ok((live,)) => assert_eq!(live, 0, "canonical allocations retired"),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                if failure.is_some() {
                    break;
                }
                last_finished = tickets[order[0]];
                completed += 1;
            }
            drop(store);
            if let Some(error) = failure {
                panic!(
                    "whole failed Store consumed before Rust-only pair trace: observed={observe} distinct={distinct} completed={completed} error={error:#}"
                );
            }
            assert_eq!(completed, scopes);
            println!(
                "ordinary-manual-pair observed={observe} distinct={distinct} scopes={completed} calls={} exact-native=true opposite-body-cleanup-orders=true pending-gc={} typed-and-source-errors=true no-inline=true source-gates=0 healthy-wake-driver-canonical=0-if-observed",
                2 * completed,
                2 * completed
            );
        }
    }
}
