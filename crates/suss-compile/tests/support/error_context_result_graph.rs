//! Recursive context retirement, optionally with a real Source-owned resource.
//! Original Suss fixture, MIT OR Apache-2.0. Canonical calls are not global refs.
use super::source_sdk::{drive, engine};
use super::*;
use std::future::Future;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker},
};
#[path = "async_receipt_race.rs"]
mod receipt;

const SCHEMA: &str = r#"package test:context-result-graph;
interface contexts {
 type context = error-context; type alias = context;
 type pair = tuple<alias,option<context>>;
 record packet {direct:alias,nested:list<option<result<pair,string>>>,wide:u64,signed:s64,label:string}
 @RESOURCE@
 @RESULT@
 exchange:async func(ticket:u32,value:context,shape:u32,wide:u64,signed:s64,label:string)->returned;
 close:func(ticket:u32)->bool;status:func(ticket:u32)->u32;release:func(ticket:u32)->bool;
 lifecycle:func()->tuple<u32,u32>;
}
world provider {export api:contexts;}
world caller {import api:contexts;export run:async func(ticket:u32,action:u32,wide:u64,signed:s64,label:string)->result<tuple<u64,s64,string,u32>,string>;}
"#;
const PROVIDER: &str = r#"(ns app (:require [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def gates (atom {})) (def returned (atom #{}))
(def created (atom 0)) (def destroyed (atom 0)) (def states (atom {}))
@RESOURCE_FUNCTIONS@
(defn lifecycle [] (list @created @destroyed))
(defn exchange [ticket value shape wide signed label]
 (future
  (when (contains? @held ticket) (throw "duplicate provider ticket"))
  (when-not (= label (suss.error-context/debug-message value)) (throw "provider context message changed"))
  (swap! held assoc ticket value)
  (let [owner @MAKE_RESOURCE@ waiting (suss.async/completion)]
   (swap! gates assoc ticket waiting) (await waiting) (swap! returned conj ticket)
   (let [packet (suss.wit/map->Packet {:direct value
                 :nested (if (= shape 0)
                           [nil (suss.result/err label) (suss.result/ok (list value value)) (suss.result/ok (list value nil))]
                           [(suss.result/err label) (suss.result/ok (list value nil))])
                 :wide wide :signed signed :label label})]
    @RETURNED@))))
(defn close [ticket]
 (if-let [value (get @held ticket)]
  (do (suss.error-context/close! value) (suss.error-context/close! value)
   (swap! held dissoc ticket) (swap! gates dissoc ticket) true) false))
(defn status [ticket] (if (contains? @returned ticket) 2 (if (contains? @gates ticket) 1 0)))
(defn release [ticket] (if-let [waiting (get @gates ticket)] (suss.async/resolve! waiting nil) false))"#;
const RESOURCE_FUNCTIONS: &str = r#"(defn destroy [state]
 (when-not (identical? state (get @states (:id state))) (throw "destructor Source state identity changed"))
 (swap! destroyed inc) (swap! states dissoc (:id state)))
(defn make [wide]
 (let [id (swap! created inc) state {:id id :wide wide}]
  (swap! states assoc id state) (suss.resource/create "api#counter" state destroy)))
(defn read [owner]
 (let [state (suss.resource/state owner)]
  (when-not (identical? state (get @states (:id state))) (throw "read Source state identity changed"))
  (:wide state)))
(defn identity [owner] (:id (suss.resource/state owner)))"#;
const CALLER: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def requests (atom {})) (def children (atom {})) (def owners (atom {})) (def workers (atom {}))
(def finished (atom #{})) (def raced (atom false)) (def cancellations (atom 0)) (def cancelled (atom #{}))
(defn check [v] (when-not v (throw "result graph check")))
(defn packet [value] @PACKET@)
(defn leaves [p]
 (reduce (fn [values option]
  (if (nil? option) values
   (let [result option]
    (if (suss.result/err? result) values
     (let [pair (suss.result/value result) optional (nth pair 1)]
      (if (some? optional) (conj values (nth pair 0) optional) (conj values (nth pair 0))))))))
  [(:direct p)] (:nested p)))
(defn expired [v] (try (suss.error-context/debug-message v) false (catch :default error true)))
(defn cancel-saved []
 (when-not @raced
  (let [before @finished]
   (reset! raced true)
   (check (suss.async/cancel! (get @requests 1)))
   (swap! cancellations inc)
   (check (= before @finished)))))
(defn consume [ticket value]
 (let [p (packet value) values (leaves p) label (:label p)]
  (when-not (= (if (= ticket 1) 4 2) (count values)) (throw "context leaf count mismatch"))
  (doseq [v values] (when-not (= label (suss.error-context/debug-message v)) (throw "context leaf message mismatch")))
  @READ_RESOURCE@
  (list (:wide p) (:signed p) label (count values))))
(defn retire [value]
 @CLOSE_RESOURCE@
 (doseq [v (leaves (packet value))]
  (suss.error-context/close! v) (suss.error-context/close! v) (check (expired v))))
(defn control [ticket action wide signed label]
 (case action
  2 (suss.result/ok (list wide signed label (suss.internal.async/status (get @requests ticket))))
  3 (let [before @finished accepted (suss.async/cancel! (get @workers ticket))]
      (check accepted) (swap! cancelled conj ticket) (check (= before @finished))
      (check (not (suss.async/cancel! (get @workers ticket))))
      (check (not (suss.async/cancel! (get @requests ticket)))) (suss.result/ok (list wide signed label 1)))
  7 (let [before @finished accepted (suss.async/cancel! (get @children ticket))]
      (check accepted) (swap! cancelled conj ticket) (check (= before @finished))
      (check (not (suss.async/cancel! (get @children ticket))))
      (check (not (suss.async/cancel! (get @requests ticket)))) (suss.result/ok (list wide signed label 1)))
  5 (suss.result/ok (list wide signed label @cancellations))
  6 (try (suss.result/ok (list wide signed (suss.error-context/debug-message (get @owners ticket)) 1))
     (catch :default error (suss.result/err "closed")))))
(defn late [ticket wide signed label] (future @LATE@))
(defn work [ticket action wide signed label]
 (future
  (let [owner (suss.error-context/new label)
        request (host/exchange ticket owner (if (= ticket 1) 0 1) wide signed label)
        waiting (suss.async/completion)
        child (when (= action 1) (future (await waiting) (await request)))]
   (swap! owners assoc ticket owner) (swap! requests assoc ticket request)
   (when child (swap! children assoc ticket child))
   (try
    (let [value (if child (await child) (await request))]
     (suss.error-context/close! owner) (check (host/close ticket))
     (try (suss.result/ok (consume ticket value)) (finally (retire value))))
    (catch :default error (if (or (contains? @cancelled ticket) (and (= ticket 1) @raced)) (suss.result/err "cancelled") (suss.result/err (str "guard:" error))))
    (finally
     (suss.error-context/close! owner) (host/close ticket)
     (swap! finished conj ticket))))))
(defn claim-late [ticket]
 (future
  (let [value (await (get @requests ticket))]
   (try (suss.result/ok (consume ticket value)) (finally (retire value))))))
(defn start [ticket action wide signed label]
 (let [worker (work ticket action wide signed label)]
  (swap! workers assoc ticket worker)
  (future (try (await worker) (catch :default error (if (or (contains? @cancelled ticket) (and (= ticket 1) @raced)) (suss.result/err "cancelled") (suss.result/err (str "guard:" error))))))))
(defn run [ticket action wide signed label]
 (case action
  0 (start ticket action wide signed label)
  1 (start ticket action wide signed label)
  4 (late ticket wide signed label)
  8 (claim-late ticket)
  (future (control ticket action wide signed label))))"#;
const SHARED_LATE: &str = r#"(let [a (await (get @requests ticket)) b (await (get @requests ticket))]
 (check (identical? (:direct (packet a)) (:direct (packet b))))
 (let [result (consume ticket a)] (retire a) (suss.result/ok result)))"#;
const OWNED_LATE: &str = r#"(try
 (let [value (await (get @requests ticket))]
  (check (try (host/read (:owner value)) false (catch :default error true)))
  (doseq [v (leaves (packet value))] (check (expired v)))
  (suss.result/ok (list wide signed label 4)))
 (catch :default error (suss.result/err "retired")))"#;

fn artifact(output: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
    println!(
        "error-context-result-graph artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
}
async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            std::task::Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        }
    })
    .await;
}
#[test]
fn recursive_results_retire_raw_and_ready_contexts_with_pending_sibling() {
    for mixed in [true, false] {
        exercise(mixed);
    }
}
fn exercise(mixed: bool) {
    let schema = SCHEMA
        .replace(
            "@RESOURCE@",
            if mixed {
                "resource counter {constructor(wide:u64);read:func()->u64;identity:func()->u32;}"
            } else {
                ""
            },
        )
        .replace(
            "@RESULT@",
            if mixed {
                "record returned {packet:packet,owner:own<counter>}"
            } else {
                "type returned=packet;"
            },
        );
    let provider_source = PROVIDER
        .replace(
            "@RESOURCE_FUNCTIONS@",
            if mixed { RESOURCE_FUNCTIONS } else { "" },
        )
        .replace("@MAKE_RESOURCE@", if mixed { "(make wide)" } else { "nil" })
        .replace(
            "@RETURNED@",
            if mixed {
                "(suss.wit/->Returned packet owner)"
            } else {
                "packet"
            },
        );
    let caller_source = CALLER.replace("@PACKET@", if mixed { "(:packet value)" } else { "value" })
        .replace("@READ_RESOURCE@", if mixed { "(check (= (:wide p) (host/read (:owner value)))) (check (= ticket (host/identity (:owner value))))" } else { "" })
        .replace("@CLOSE_RESOURCE@", if mixed { "(suss.resource/close! (:owner value)) (check (try (suss.resource/close! (:owner value)) false (catch :default error true)))" } else { "" })
        .replace("@LATE@", if mixed { OWNED_LATE } else { SHARED_LATE });
    let temporary = tempfile::tempdir().unwrap();
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let wit_path = temporary.path().join("api.wit");
    std::fs::write(&wit_path, &schema).unwrap();
    let mut binaries = Vec::new();
    for (role, program) in [("provider", &provider_source), ("caller", &caller_source)] {
        let stem = format!("error-context-graph-mixed-{mixed}-{role}");
        let path = temporary.path().join(format!("{role}.sus"));
        std::fs::write(&path, program).unwrap();
        std::fs::write(output.join(format!("{stem}.sus")), program).unwrap();
        std::fs::write(output.join(format!("{stem}.wit")), &schema).unwrap();
        println!(
            "public-file-aot error-context-result-graph mixed={mixed} role={role} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
            suss_compile::compiler_source_sha256(),
            Sha256::digest(program),
            Sha256::digest(&schema)
        );
        let mut sync = vec![
            ("close", "close"),
            ("status", "status"),
            ("release", "release"),
            ("lifecycle", "lifecycle"),
        ];
        if mixed {
            sync.extend([
                ("[constructor]counter", "make"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
            ]);
        }
        let pairs = |ns: &str| {
            sync.iter()
                .map(|(path, name)| (format!("api#{path}"), Symbol::namespaced(ns, *name)))
                .collect::<Vec<_>>()
        };
        let options = if role == "provider" {
            let mut exports = pairs("app");
            exports.push(("api#exchange".into(), Symbol::namespaced("app", "exchange")));
            AotOptions {
                exports,
                ..Default::default()
            }
        } else {
            AotOptions {
                imports: pairs("host"),
                async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                    wit_name: "api#exchange".into(),
                    source: Symbol::namespaced("host", "exchange"),
                }],
                exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
                ..Default::default()
            }
        };
        let bytes = compile_file_with_options(&path, &wit_path, Some(role), &[], &options).unwrap();
        artifact(&output, &format!("{stem}-production"), &bytes);
        binaries.push(bytes);
    }
    for observed in [true, false] {
        let mut cached: Option<(Vec<u8>, Component)> = None;
        for mode in ["ready-cancel", "ready-retain", "claim", "raw-cancel"] {
            let hooked = if mode == "raw-cancel" {
                receipt::cancel_before_returned_callback(&binaries[1])
            } else {
                binaries[1].clone()
            };
            artifact(
                &output,
                &format!("error-context-graph-mixed-{mixed}-{mode}-caller-base"),
                &hooked,
            );
            let prefix = format!("error-context-graph-mixed-{mixed}-{mode}-observed-{observed}");
            let observer = |bytes: &[u8]| {
                super::source_runtime::observe(&super::source_runtime::canonical_stats::instrument(
                    bytes,
                ))
            };
            let provider = if observed {
                observer(&binaries[0])
            } else {
                binaries[0].clone()
            };
            let caller = if observed {
                observer(&hooked)
            } else {
                hooked.clone()
            };
            if observed {
                assert!(provider.starts_with(&binaries[0]) && caller.starts_with(&hooked));
            }
            artifact(&output, &format!("{prefix}-provider"), &provider);
            artifact(&output, &format!("{prefix}-caller"), &caller);
            let bytes = super::composites::compose(&provider, &caller, 2);
            artifact(&output, &format!("{prefix}-composed"), &bytes);
            let component = if let Some((before, compiled)) = &cached {
                if before == &bytes {
                    compiled.clone()
                } else {
                    Component::new(engine(), &bytes).unwrap()
                }
            } else {
                Component::new(engine(), &bytes).unwrap()
            };
            cached = Some((bytes, component.clone()));
            let mut store = Store::new(engine(), ());
            store.set_fuel(400_000_000).unwrap();
            macro_rules! healthy {
                ($v:expr) => {
                    match $v {
                        Ok(v) => v,
                        Err(e) => {
                            drop(store);
                            panic!(
                                "graph entire failed Store consumed before Native-only error: {e:#}"
                            )
                        }
                    }
                };
            }
            let instance = healthy!(drive(
                Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
            ));
            let cv = instance
                .get_export_index(&mut store, None, "caller-view")
                .unwrap();
            let pv = instance
                .get_export_index(&mut store, None, "source-view")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&cv), "run")
                .unwrap();
            type Args = (u32, u32, u64, i64, String);
            type Response = Result<(u64, i64, String, u32), String>;
            let run = healthy!(instance.get_typed_func::<Args, (Response,)>(&mut store, index));
            let api = instance
                .get_export_index(&mut store, Some(&pv), "api")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&api), "status")
                .unwrap();
            let status = healthy!(instance.get_typed_func::<(u32,), (u32,)>(&mut store, index));
            let index = instance
                .get_export_index(&mut store, Some(&api), "release")
                .unwrap();
            let release = healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, index));
            let index = instance
                .get_export_index(&mut store, Some(&api), "lifecycle")
                .unwrap();
            let lifecycle =
                healthy!(instance.get_typed_func::<(), ((u32, u32),)>(&mut store, index));
            let mut counters = Vec::new();
            if observed {
                for view in [&pv, &cv] {
                    for name in [
                        "error-context-stats",
                        "error-context-drops",
                        "canonical-stats",
                    ] {
                        let index = instance
                            .get_export_index(&mut store, Some(view), name)
                            .unwrap();
                        counters.push(healthy!(
                            instance.get_typed_func::<(), (u64,)>(&mut store, index)
                        ));
                    }
                }
            }
            let wide = [u64::MAX - 31, (1u64 << 63) + 1701];
            let signed = [i64::MIN + 17, i64::MAX - 29];
            let labels = ["target:λ🦀\0雪".to_owned(), "sibling:雪\0λ🦀".to_owned()];
            let args = |ticket: u32, action: u32| {
                (
                    ticket,
                    action,
                    wide[ticket as usize - 1],
                    signed[ticket as usize - 1],
                    labels[ticket as usize - 1].clone(),
                )
            };
            let (target, sibling, late, probe, alive, closed) = healthy!(
                drive(store.run_concurrent(async |accessor| {
                    let mut target = std::pin::pin!(run.call_concurrent(
                        accessor,
                        args(1, if mode.starts_with("ready-") { 1 } else { 0 })
                    ));
                    let mut sibling = std::pin::pin!(run.call_concurrent(accessor, args(2, 0)));
                    let mut both = false;
                    for _ in 0..128 {
                        yield_once().await;
                        for mut call in [target.as_mut(), sibling.as_mut()] {
                            std::future::poll_fn(|cx| match call.as_mut().poll(cx) {
                                std::task::Poll::Pending => {
                                    std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                                }
                                std::task::Poll::Ready(_) => {
                                    std::task::Poll::Ready(Err(wasmtime::Error::msg(
                                        "graph call completed before provider release",
                                    )))
                                }
                            })
                            .await?;
                        }
                        if status.call_concurrent(accessor, (1,)).await?.0 == 1
                            && status.call_concurrent(accessor, (2,)).await?.0 == 1
                        {
                            both = true;
                            break;
                        }
                    }
                    wasmtime::ensure!(both, "graph calls never both Pending");
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    wasmtime::ensure!(
                        release.call_concurrent(accessor, (1,)).await?.0,
                        "target release rejected"
                    );
                    if mode.starts_with("ready-") {
                        let mut ready = false;
let mut last_status = None;
                        for _ in 0..128 {
                            yield_once().await;
                            std::future::poll_fn(|cx| match target.as_mut().poll(cx) {
                                std::task::Poll::Pending => {
                                    std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                                }
                                std::task::Poll::Ready(_) => {
                                    std::task::Poll::Ready(Err(wasmtime::Error::msg(
                                        "Ready child finished before cancellation",
                                    )))
                                }
                            })
                            .await?;
                            std::future::poll_fn(|cx| match sibling.as_mut().poll(cx) {
    std::task::Poll::Pending => std::task::Poll::Ready(Ok::<_, wasmtime::Error>(())),
    std::task::Poll::Ready(_) => std::task::Poll::Ready(Err(wasmtime::Error::msg("sibling finished while driving target Ready"))),
}).await?;
let status_value = run.call_concurrent(accessor, args(1, 2)).await?.0;
let provider_stage = status.call_concurrent(accessor, (1,)).await?.0;
let mut snapshots = Vec::new();
for f in &counters { snapshots.push(f.call_concurrent(accessor, ()).await?.0); }

if last_status.as_ref() != Some(&status_value) {
    println!("error-context-result-graph Ready-poll mixed={mixed} observed={observed} actual-status={status_value:?} provider-stage={provider_stage} healthy-counters={snapshots:?}");
}
last_status = Some(status_value.clone());
if status_value == Ok((wide[0], signed[0], labels[0].clone(), 1)) {
                                ready = true;
                                break;
                            }
                        }
                        wasmtime::ensure!(
                            ready,
                            "nested result not Ready before child cancellation; last healthy status={last_status:?}"
                        );
                        accessor.with(|mut a| a.as_context_mut().gc(None))?;
                        wasmtime::ensure!(
                            run.call_concurrent(accessor, args(1, if mode == "ready-retain" { 7 } else { 3 })).await?.0
                                == Ok((wide[0], signed[0], labels[0].clone(), 1)),
                            "child cancellation control failed"
                        );
                    }
                    let target = target.await?.0;
                    let late = if mode.starts_with("ready-") {
                        Some(run.call_concurrent(accessor, args(1, if mode == "ready-retain" && mixed { 8 } else { 4 })).await?.0)
                    } else {
                        None
                    };
                    let probe = run.call_concurrent(accessor, args(1, 5)).await?.0;
                    let alive = run.call_concurrent(accessor, args(2, 6)).await?.0;
                    let closed = run.call_concurrent(accessor, args(1, 6)).await?.0;
                    wasmtime::ensure!(
                        status.call_concurrent(accessor, (2,)).await?.0 == 1,
                        "sibling provider retired early"
                    );
                    std::future::poll_fn(|cx| match sibling.as_mut().poll(cx) {
                        std::task::Poll::Pending => {
                            std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        }
                        std::task::Poll::Ready(_) => {
                            std::task::Poll::Ready(Err(wasmtime::Error::msg(
                                "unreleased sibling finished during target retirement",
                            )))
                        }
                    })
                    .await?;
                    let life = lifecycle.call_concurrent(accessor, ()).await?.0;
                    wasmtime::ensure!(
                        life == if mixed { (2, 1) } else { (0, 0) },
                        "target resource did not retire independently: {life:?}"
                    );
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    wasmtime::ensure!(
                        release.call_concurrent(accessor, (2,)).await?.0,
                        "sibling release rejected"
                    );
                    Ok::<_, wasmtime::Error>((target, sibling.await?.0, late, probe, alive, closed))
                }))
                .and_then(|r| r)
            );
            healthy!(store.gc(None));
            let life = healthy!(drive(lifecycle.call_async(&mut store, ()))).0;
            let mut final_counts = Vec::new();
            for f in &counters {
                final_counts.push(healthy!(drive(f.call_async(&mut store, ()))).0);
            }
            drop(store);
            println!(
                "error-context-result-graph mixed={mixed} mode={mode} observed={observed} Native-target={target:?} Native-sibling={sibling:?} Native-late={late:?} cancellation-probe={probe:?} sibling-inspect={alive:?} target-inspect={closed:?} lifecycle={life:?} final-context-counters={final_counts:?} target-leaves=4 sibling-leaves=2 Pending-sibling-survives=true whole-healthy-Store-consumed-before-Native-assertions=true"
            );
            assert_eq!(
                target,
                if mode == "claim" {
                    Ok((wide[0], signed[0], labels[0].clone(), 4))
                } else {
                    Err("cancelled".into())
                }
            );
            assert_eq!(sibling, Ok((wide[1], signed[1], labels[1].clone(), 2)));
            if mode.starts_with("ready-") {
                if mixed && mode == "ready-cancel" {
                    assert!(
                        matches!(late,Some(Err(ref e)) if e=="retired")
                            || matches!(late, Some(Ok((_, _, _, 4))))
                    );
                } else {
                    assert_eq!(late, Some(Ok((wide[0], signed[0], labels[0].clone(), 4))));
                }
            }
            assert_eq!(
                probe,
                Ok((
                    wide[0],
                    signed[0],
                    labels[0].clone(),
                    u32::from(mode == "raw-cancel")
                ))
            );
            assert_eq!(alive, Ok((wide[1], signed[1], labels[1].clone(), 1)));
            assert_eq!(closed, Err("closed".into()));
            assert_eq!(life, if mixed { (2, 2) } else { (0, 0) });
            if observed {
                let created = if mode == "raw-cancel" { 4 } else { 8 };
                assert_eq!(final_counts, vec![2u64 << 32, 2, 0, created << 32, 8, 0]);
            }
        }
    }
}
