//! Task-local lexical ownership on the public file-AOT route.
//! Original Suss tests, MIT OR Apache-2.0.
use super::*;

const SYNC: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await]]))
(defn run [value ticket]
  (future
    (let [child (suss.resource/call-with-scope
                  (fn []
                    (let [owner (host/open value)]
                      (if (try (host/read-async owner ticket) false (catch :default e true))
                        (future (try (host/read owner) (catch :default e value)))
                        (throw "synchronous borrow escaped")))))]
      (await child))))"#;

const TASK: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(defn run [value ticket]
  (future
    (let [owner (call-with-task-scope
                  (fn []
                    (let [first-owner (host/open value)
                          second-owner (host/open value)
                          operation (host/read-async second-owner ticket)]
                      (if (and (== (await operation) value)
                               (== (host/read first-owner) value))
                        second-owner
                        (throw "scope lost a live owner")))))]
      (if (try (host/read owner) false (catch :default e true))
        value
        (throw "escaped owner remained live")))))"#;

#[test]
fn synchronous_scope_still_expires_before_a_returned_child_runs() {
    check("synchronous-scope", SYNC, false)
}

#[test]
fn task_scope_keeps_owners_through_pending_io_then_closes_before_escape() {
    check("task-scope", TASK, true)
}

fn check(label: &str, source: &str, pending: bool) {
    let bytes = compile_case(source, false, Some(label));
    artifact(label, &bytes);
    let component = Component::new(engine(), bytes).unwrap();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let mut store = Store::new(
        engine(),
        State {
            table: ResourceTable::new(),
            trace: trace.clone(),
            next: 1,
            peak_rep: 0,
        },
    );
    let value = u64::MAX - 45;
    let ticket = 10;
    let result = (|| -> wasmtime::Result<_> {
        store.set_fuel(100_000_000)?;
        let instance = drive(borrowed_linker().instantiate_async(&mut store, &component))?;
        let run = instance.get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")?;
        drive(store.run_concurrent(async |a| {
            let mut call = pin!(run.call_concurrent(a, (value, ticket)));
            if pending {
                std::future::poll_fn(|cx| {
                    if let Poll::Ready(returned) = call.as_mut().poll(cx) {
                        return Poll::Ready(returned.and_then(|_| {
                            Err(wasmtime::Error::msg("scope finished before I/O release"))
                        }));
                    }
                    let mut t = trace.lock().unwrap();
                    if t.polled.contains(&ticket) {
                        Poll::Ready(Ok(()))
                    } else {
                        t.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                a.with(|mut s| s.as_context_mut().gc(None))?;
                let mut t = trace.lock().unwrap();
                wasmtime::ensure!(
                    t.starts[&ticket].0 == 2 && t.live.len() == 2 && t.canonical_drops.is_empty(),
                    "premature destruction"
                );
                t.released.insert(ticket);
                for wake in t.wakers.drain(..) {
                    wake.wake();
                }
            }
            call.await
        }))?
    })();
    drop(store);
    assert_eq!(result.expect("retired task scope"), (value,));
    let t = trace.lock().unwrap();
    let expected = if pending { vec![2, 1] } else { vec![1] };
    assert_eq!(t.canonical_drops, expected);
    assert_eq!(t.backing_drops, expected);
    assert_eq!(t.reads, if pending { vec![1] } else { vec![] });
    assert_eq!(t.starts.len(), usize::from(pending));
    assert!(t.live.is_empty());
    println!("{label} pending={pending} exact-canonical-drops={expected:?} post-exit-reads=0");
}

pub(super) fn save_inputs(label: &str, source: &str, wit: &str) {
    if let Some(dir) = std::env::var_os("SUSS_ASYNC_OWNED_ARTIFACT_DIR") {
        let out = std::path::Path::new(&dir);
        std::fs::create_dir_all(out).unwrap();
        std::fs::write(out.join(format!("{label}.sus")), source).unwrap();
        std::fs::write(out.join(format!("{label}.wit")), wit).unwrap();
    }
}

const NESTED: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(def ^:dynamic *ticket* 0)
(defn rejected [f] (try (do (f) false) (catch :default e true)))
(defn owners [packet] (mapv :owner packet))
(defn snapshot [values] (mapv (fn [owner] [(host/identity owner) (host/read owner)]) values))
(defn run [packet ticket fail]
  (future
    (binding [*ticket* ticket]
      (call-with-task-scope
        (fn []
          (let [outer (host/open ticket)
                result
                (try
                  (call-with-task-scope
                    (fn []
                      (let [inner (host/open ticket)
                            before (snapshot (owners packet))
                            item (nth packet 0)]
                        (when-not (and (rejected (fn [] (host/nested [item item] ticket false)))
                                       (rejected (fn [] (host/nested packet -1 false))))
                          (throw "invalid input reached native code"))
                        (let [reply (await (host/nested packet ticket fail))]
                          (loop [n 2]
                            (when (> n 0)
                              (when-not (== *ticket* ticket) (throw "dynamic binding lost"))
                              (recur (- n 1))))
                          (suss.resource/close! (host/open ticket))
                          (if (suss.result/err? reply) reply
                            (do
                              (when-not (= before (snapshot (owners (suss.result/value reply))))
                                (throw "owner identity changed"))
                              (if (== 1 (mod ticket 4)) (throw :caught)
                                (suss.result/ok (host/read inner)))))))))
                  (catch :default e (if (= e :caught) (suss.result/err "caught") (throw e))))]
            (when-not (== (host/read outer) ticket) (throw "outer owner lost"))
            (host/open ticket)
            result))))))"#;

#[test]
fn task_scope_nested_owned_results_close_in_reverse_order_through_yields_and_errors() {
    let world = async_owned_nested::WORLD.replace(
        "->result<option<list<parcel>>,string>",
        "->result<u64,string>",
    );
    let original = async_owned_nested::compile_source(NESTED, &world, &["run"]);
    save_inputs("task-nested", NESTED, &world);
    let observed = async_owned_result_stats::with_scopes(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let n = std::env::var("SUSS_TASK_SCOPE_SCOPES").map_or(10_000, |s| s.parse::<u32>().unwrap());
    assert!(n >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("task-nested-{observe}"), &bytes);
        let component = Component::new(engine(), bytes).unwrap();
        for fault in [Some(true), Some(false), None] {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    next: 1,
                    peak_rep: 0,
                },
            );
            let result = run_nested(&mut store, &component, observe, n, fault);
            drop(store);
            if let Some(native) = fault {
                let error = format!("{:#}", result.unwrap_err());
                assert!(
                    error.contains(if native {
                        "nested-owned-native-operation-fault"
                    } else {
                        "fuel"
                    }),
                    "{error}"
                );
                let t = trace.lock().unwrap();
                assert_eq!(t.starts.len(), 2);
                assert!(t.canonical_drops.is_empty());
                assert!(t.live.is_empty());
            } else {
                result.expect("nested task scope");
                println!(
                    "task-scope nested observed={observe} scopes={n} exact-canonical-drops={} physical-drops={} reverse-order=true",
                    6 * n - 2 * (n / 4),
                    6 * n
                );
            }
        }
    }
}

fn run_nested(
    store: &mut Store<State>,
    component: &Component,
    observed: bool,
    scopes: u32,
    fault: Option<bool>,
) -> wasmtime::Result<()> {
    use async_owned_nested::{Packet, native_linker_with_failure, packet, require_pending};
    store.set_fuel(200_000_000)?;
    let instance = drive(
        native_linker_with_failure(fault.filter(|x| *x).map(|_| 1))
            .instantiate_async(&mut *store, component),
    )?;
    let run = instance
        .get_typed_func::<(Packet, u32, bool), (Result<u64, String>,)>(&mut *store, "run")?;
    let trace = store.data().trace.clone();
    let mut counters = vec![];
    if observed {
        for (name, bound) in [
            ("canonical-stats", 0),
            ("async-ownership-stats", 384),
            ("owned-result-stats", 1),
            ("task-scope-stats", 0),
        ] {
            counters.push((
                instance.get_typed_func::<(), (u64,)>(&mut *store, name)?,
                bound,
            ));
        }
    }
    let driver = observed
        .then(|| instance.get_typed_func::<(), (u32,)>(&mut *store, "async-retirement-stats"))
        .transpose()?;
    for scope in 0..scopes {
        store.set_fuel(200_000_000)?;
        *trace.lock().unwrap() = Trace {
            mode: scope,
            ..Default::default()
        };
        let ticket = scope + 1;
        let fail = ticket % 4 == 0;
        let base = store.data().next;
        let packet = packet(store, ticket, scope, 0);
        let (result,) = drive(store.run_concurrent(async |a| {
            let mut call = pin!(run.call_concurrent(a, (packet, ticket, fail)));
            std::future::poll_fn(|cx| {
                require_pending(call.as_mut(), cx)?;
                let mut t = trace.lock().unwrap();
                if t.polled.contains(&ticket) {
                    Poll::Ready(Ok::<_, wasmtime::Error>(()))
                } else {
                    t.wakers.push(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await?;
            a.with(|mut s| s.as_context_mut().gc(None))?;
            if fault == Some(false) {
                a.with(|mut s| s.as_context_mut().set_fuel(0))?;
            }
            {
                let mut t = trace.lock().unwrap();
                wasmtime::ensure!(
                    t.live.len() == 4 && t.starts.len() == 2 && t.canonical_drops.is_empty(),
                    "wrong pending ownership"
                );
                t.released.insert(ticket);
                for w in t.wakers.drain(..) {
                    w.wake();
                }
            }
            call.await
        }))??;
        wasmtime::ensure!(fault.is_none(), "fault failed to fire");
        let expected = match ticket % 4 {
            0 => Err(format!("nested-error-λ𝄞-{ticket}")),
            1 => Err("caught".to_owned()),
            _ => Ok(u64::from(ticket)),
        };
        wasmtime::ensure!(result == expected, "wrong Source outcome {result:?}");
        store.gc(None)?;
        {
            let t = trace.lock().unwrap();
            let mut order = vec![base + 4];
            if !fail {
                order.extend([base + 1, base]);
            }
            order.extend([base + 3, base + 5, base + 2]);
            wasmtime::ensure!(
                t.canonical_drops == order,
                "wrong canonical order {:?}, expected {order:?}",
                t.canonical_drops
            );
            let mut backing = t.backing_drops.clone();
            backing.sort_unstable();
            wasmtime::ensure!(
                backing == (base..base + 6).collect::<Vec<_>>()
                    && t.live.is_empty()
                    && t.io_drops == [ticket],
                "leaked native ownership"
            );
        }
        wasmtime::ensure!(
            store.data().table.is_empty() && store.data().peak_rep < 6,
            "resource table did not retire"
        );
        for (f, bound) in &counters {
            let (n,) = drive(f.call_async(&mut *store, ()))?;
            wasmtime::ensure!(
                n as u32 == 0 && n >> 32 <= *bound,
                "counter {n:#x}, bound {bound}"
            );
        }
        if let Some(f) = &driver {
            wasmtime::ensure!(
                drive(f.call_async(&mut *store, ()))? == (0,),
                "driver still active"
            );
        }
        if ticket % 1000 == 0 {
            println!("task-scope nested observed={observed} completed={ticket}");
        }
    }
    Ok(())
}

const SHARED_WAITER: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future call-with-task-scope]]))
(def shared (atom nil))
(defn run [value ticket]
 (future
  (call-with-task-scope
   (fn []
    (host/open value)
    (let [owner (host/open value)]
     (host/read-async owner ticket)
     (reset! shared [ticket owner (suss.resource/await-borrows owner)])
     (host/open value)
     value)))))
(defn verify-protected []
 (let [[ticket owner waiter] @shared]
  (try (suss.resource/close! owner) false (catch :default e true))))
(defn cancel-first []
 (let [[ticket owner waiter] @shared
       before (suss.internal.async/status waiter)
       won (case ticket
             1 (suss.async/cancel! waiter)
             2 (suss.async/reject! waiter "abandoned")
             3 (suss.async/resolve! waiter nil))]
  (list won before (suss.internal.async/status waiter))))"#;

#[test]
fn task_scope_checks_the_real_loan_after_a_shared_waiter_settles() {
    let original = compile_case(SHARED_WAITER, true, Some("task-shared-waiter"));
    let observed = async_owned_result_stats::with_scopes(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("task-shared-waiter-{observe}"), &bytes);
        let component = Component::new(engine(), bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                next: 1,
                peak_rep: 0,
            },
        );
        let result = (|| -> wasmtime::Result<()> {
            store.set_fuel(200_000_000)?;
            let instance = drive(borrowed_linker().instantiate_async(&mut store, &component))?;
            let run = instance.get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")?;
            let settle =
                instance.get_typed_func::<(), ((bool, u32, u32),)>(&mut store, "cancel-first")?;
            let protected =
                instance.get_typed_func::<(), (bool,)>(&mut store, "verify-protected")?;
            for (ticket, status) in [(1, 3), (2, 2), (3, 1)] {
                let base = store.data().next;
                *trace.lock().unwrap() = Trace::default();
                let value = u64::MAX - u64::from(ticket);
                let (answer,) = drive(store.run_concurrent(async |a| {
                    let mut call = pin!(run.call_concurrent(a, (value, ticket)));
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(call.as_mut(), cx)?;
                        let mut t = trace.lock().unwrap();
                        if t.polled.contains(&ticket) {
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        } else {
                            t.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    // The youngest destructor proves that cleanup has started.
                    wasmtime::ensure!(
                        trace.lock().unwrap().canonical_drops == [base + 2],
                        "cleanup did not reach the borrowed owner"
                    );
                    wasmtime::ensure!(
                        settle.call_concurrent(a, ()).await?.0 == (true, 0, status),
                        "shared waiter did not settle"
                    );
                    wasmtime::ensure!(
                        protected.call_concurrent(a, ()).await?.0,
                        "settling the waiter released a loan"
                    );
                    a.with(|mut cx| cx.as_context_mut().gc(None))?;
                    {
                        let mut t = trace.lock().unwrap();
                        wasmtime::ensure!(
                            t.canonical_drops == [base + 2] && t.live.len() == 2,
                            "scope released an owner early"
                        );
                        t.released.insert(ticket);
                        for wake in t.wakers.drain(..) {
                            wake.wake();
                        }
                    }
                    call.await
                }))??;
                assert_eq!(answer, value);
                assert!(store.data().table.is_empty());
                {
                    let t = trace.lock().unwrap();
                    assert_eq!(t.canonical_drops, [base + 2, base + 1, base]);
                    assert_eq!(t.backing_drops, t.canonical_drops);
                    assert!(t.live.is_empty());
                }
                if observe {
                    for name in [
                        "canonical-stats",
                        "task-scope-stats",
                        "owned-result-stats",
                        "async-ownership-stats",
                    ] {
                        let f = instance.get_typed_func::<(), (u64,)>(&mut store, name)?;
                        let n = drive(f.call_async(&mut store, ()))?.0;
                        assert_eq!(n as u32, 0, "{name}");
                        if name != "async-ownership-stats" {
                            assert_eq!(n, 0, "{name}");
                        }
                    }
                    let driver = instance
                        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")?;
                    assert_eq!(drive(driver.call_async(&mut store, ()))?.0, 0);
                }
                println!("shared-waiter observed={observe} status={status} reverse-drops=3");
            }
            Ok(())
        })();
        drop(store);
        result.expect("shared waiter settlement must not interrupt cleanup");
    }
}
