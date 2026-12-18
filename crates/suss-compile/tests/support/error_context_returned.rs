//! Actual Returned-before-COPY cancellation with two Source components.
//! Original Suss fixture, MIT OR Apache-2.0. Builtin references are copyable.
use super::source_sdk::{drive, engine};
use super::*;
use std::future::Future;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker},
};
#[path = "async_receipt_race.rs"]
mod receipt;
const WIT: &str = r#"package test:context-returned;
interface contexts {exchange:async func(value:error-context,label:string)->error-context;close:func()->bool;status:func()->u32;release:func()->bool;}
world provider {export api:contexts;}
world caller {import api:contexts;export run:async func(value:string)->result<string,string>;}
"#;
const PROVIDER: &str = r#"(ns app (:require [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def held (atom nil)) (def gate (atom nil))
(defn exchange [value label]
 (future
  (when @held (throw "previous provider reference not closed"))
  (when-not (= label (suss.error-context/debug-message value)) (throw "provider context message changed"))
  (reset! held value)
  (let [waiting (suss.async/completion)] (reset! gate waiting) (await waiting)) value))
(defn close []
 (if-let [value @held]
  (do (suss.error-context/close! value) (suss.error-context/close! value) (reset! held nil) (reset! gate nil) true) false))
(defn status [] (if @gate 1 0))
(defn release [] (if-let [waiting @gate] (suss.async/resolve! waiting nil) false))"#;
const CALLER: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def active (atom nil)) (def raced (atom false)) (def cancellations (atom 0))
(defn cancel-saved []
 (when-not @raced
  (reset! raced true)
  (if (suss.async/cancel! @active) (swap! cancellations inc)
   (throw "context operation was not Pending before Returned callback"))))
(defn run [label]
 (future
  (if (= label "probe") (suss.result/ok (str @cancellations))
   (let [owner (suss.error-context/new label) operation (host/exchange owner label)]
    (reset! active operation) (reset! raced false)
    (try
     (let [returned (await operation)]
      (try (suss.result/ok (suss.error-context/debug-message returned))
       (finally (suss.error-context/close! returned))))
     (catch :default error (suss.result/err "cancelled"))
     (finally
      (suss.error-context/close! owner)
      (when-not (host/close) (throw "provider reference did not close"))))))))"#;
fn artifact(output: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
    println!(
        "error-context-returned artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
}
#[test]
fn returned_contexts_retire_raw_results_cancelled_before_copy() {
    let dir = tempfile::tempdir().unwrap();
    let provider = dir.path().join("provider.sus");
    let caller = dir.path().join("caller.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&provider, PROVIDER).unwrap();
    std::fs::write(&caller, CALLER).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    for (role, program) in [("provider", PROVIDER), ("caller", CALLER)] {
        std::fs::write(
            output.join(format!("error-context-returned-{role}.sus")),
            program,
        )
        .unwrap();
        std::fs::write(
            output.join(format!("error-context-returned-{role}.wit")),
            WIT,
        )
        .unwrap();
        println!(
            "public-file-aot error-context-returned role={role} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
            suss_compile::compiler_source_sha256(),
            Sha256::digest(program),
            Sha256::digest(WIT)
        );
    }
    let provider = compile_file_with_options(
        &provider,
        &wit,
        Some("provider"),
        &[],
        &AotOptions {
            exports: ["exchange", "close", "status", "release"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let caller = compile_file_with_options(
        &caller,
        &wit,
        Some("caller"),
        &[],
        &AotOptions {
            imports: ["close", "status", "release"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("host", n)))
                .collect(),
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "api#exchange".into(),
                source: Symbol::namespaced("host", "exchange"),
            }],
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .unwrap();
    artifact(
        &output,
        "error-context-returned-provider-production",
        &provider,
    );
    artifact(&output, "error-context-returned-caller-production", &caller);
    let provider_observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&provider),
    );
    assert!(provider_observed.starts_with(&provider));
    artifact(
        &output,
        "error-context-returned-provider-observed",
        &provider_observed,
    );
    for raced in [false, true] {
        let base = if raced {
            receipt::cancel_before_returned_callback(&caller)
        } else {
            caller.clone()
        };
        artifact(
            &output,
            &format!("error-context-returned-caller-raced-{raced}-base"),
            &base,
        );
        let observed = super::source_runtime::observe(
            &super::source_runtime::canonical_stats::instrument(&base),
        );
        assert!(observed.starts_with(&base));
        artifact(
            &output,
            &format!("error-context-returned-caller-raced-{raced}-observed"),
            &observed,
        );
        let bytes = super::composites::compose(&provider_observed, &observed, 2);
        artifact(
            &output,
            &format!("error-context-returned-composed-raced-{raced}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(200_000_000).unwrap();
        macro_rules! healthy{($v:expr)=>{match $v{Ok(v)=>v,Err(e)=>{drop(store);panic!("context Returned entire failed Store consumed before Native-only error: {e:#}")}}};}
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
        let run = healthy!(
            instance.get_typed_func::<(String,), (Result<String, String>,)>(&mut store, index)
        );
        let mut counters = Vec::new();
        for view in [&pv, &cv] {
            let mut group = Vec::new();
            for name in [
                "error-context-stats",
                "error-context-drops",
                "canonical-stats",
            ] {
                let index = instance
                    .get_export_index(&mut store, Some(view), name)
                    .unwrap();
                group.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, index)
                ));
            }
            counters.push(group);
        }
        let api = instance
            .get_export_index(&mut store, Some(&pv), "api")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "status")
            .unwrap();
        let status = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "release")
            .unwrap();
        let release = healthy!(instance.get_typed_func::<(), (bool,)>(&mut store, index));
        let label = "returned:λ🦀\0雪".to_owned();
        let result = healthy!(
            drive(store.run_concurrent(async |accessor| {
                let mut call = std::pin::pin!(run.call_concurrent(accessor, (label.clone(),)));
                let mut waiting = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| match call.as_mut().poll(cx) {
                        std::task::Poll::Pending => {
                            std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        }
                        std::task::Poll::Ready(Err(e)) => std::task::Poll::Ready(Err(e)),
                        std::task::Poll::Ready(Ok(_)) => std::task::Poll::Ready(Err(
                            wasmtime::Error::msg("provider returned before Source gate release"),
                        )),
                    })
                    .await?;
                    if status.call_concurrent(accessor, ()).await?.0 == 1 {
                        waiting = true;
                        break;
                    }
                }
                wasmtime::ensure!(waiting, "Source context provider never became Pending");
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                wasmtime::ensure!(
                    release.call_concurrent(accessor, ()).await?.0,
                    "Source provider gate release rejected"
                );
                call.await
            }))
            .and_then(|r| r)
        )
        .0;
        let probe = healthy!(drive(run.call_async(&mut store, ("probe".into(),)))).0;

        healthy!(store.gc(None));
        let mut state = Vec::new();
        for group in &counters {
            let mut row = Vec::new();
            for f in group {
                row.push(healthy!(drive(f.call_async(&mut store, ()))).0);
            }
            state.push(row);
        }
        drop(store);
        println!(
            "error-context-returned raced={raced} Native-decoded-outcome={result:?} Source-cancellation-probe={probe:?} provider-stats={} provider-drops={} provider-buffers={} caller-stats={} caller-drops={} caller-buffers={} entire-healthy-Store-consumed-before-Native-assertions=true",
            state[0][0], state[0][1], state[0][2], state[1][0], state[1][1], state[1][2]
        );
        assert_eq!(
            result,
            if raced {
                Err("cancelled".into())
            } else {
                Ok(label)
            }
        );
        assert_eq!(probe, Ok(if raced { "1" } else { "0" }.into()));
        assert_eq!(state[0], vec![1u64 << 32, 1, 0]);
        assert_eq!(state[1][0], (if raced { 1u64 } else { 2 }) << 32);
        assert_eq!(state[1][2], 0);
        assert_eq!(
            state[1][1], 2,
            "both original and incoming result canonical references must retire, including a result cancelled before COPY"
        );
    }
}

// A plain context result is a shared Ready value, not an owning-resource lease.
const READY_CALLER: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def request (atom nil)) (def child (atom nil))
(defn run [label]
 (future
  (cond
   (= label "status") (suss.result/ok (str (if @request (suss.internal.async/status @request) 0)))
   (= label "cancel")
   (let [accepted (suss.async/cancel! @child)]
    (when-not accepted (throw "Pending child cancellation rejected"))
    (when (suss.async/cancel! @child) (throw "duplicate child cancellation accepted"))
    (when (suss.async/cancel! @request) (throw "Ready future cancellation changed outcome"))
    (suss.result/ok "cancelled-child"))
   (= label "late")
   (let [first (await @request) second (await @request)]
    (when-not (identical? first second) (throw "Ready context was copied on await"))
    (let [message (suss.error-context/debug-message first)]
     (when-not (= message (suss.error-context/debug-message second)) (throw "shared context message changed"))
     (suss.error-context/close! first) (suss.error-context/close! second)
     (let [closed (try (suss.error-context/debug-message second) false (catch :default error true))]
      (when-not closed (throw "closed shared alias stayed live")))
     (suss.result/ok message)))
   :else
   (let [owner (suss.error-context/new label)
         operation (host/exchange owner label)
         waiting (suss.async/completion)
         pending-child (future (await waiting) (await operation))]
    (reset! request operation) (reset! child pending-child)
    (try (await pending-child) (suss.result/ok "unexpected-child-completion")
     (catch :default error (suss.result/err "cancelled"))
     (finally (suss.error-context/close! owner)
      (when-not (host/close) (throw "provider reference did not close"))))))))"#;

async fn yield_driver_once() {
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
    .await
}
#[test]
fn ready_context_remains_shared_after_waiting_child_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let provider_path = dir.path().join("provider.sus");
    let caller_path = dir.path().join("caller.sus");
    let wit_path = dir.path().join("api.wit");
    std::fs::write(&provider_path, PROVIDER).unwrap();
    std::fs::write(&caller_path, READY_CALLER).unwrap();
    std::fs::write(&wit_path, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    for (role, program) in [("provider", PROVIDER), ("caller", READY_CALLER)] {
        std::fs::write(
            output.join(format!("error-context-ready-{role}.sus")),
            program,
        )
        .unwrap();
        std::fs::write(output.join(format!("error-context-ready-{role}.wit")), WIT).unwrap();
        println!(
            "public-file-aot error-context-ready role={role} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
            suss_compile::compiler_source_sha256(),
            Sha256::digest(program),
            Sha256::digest(WIT)
        );
    }
    let provider = compile_file_with_options(
        &provider_path,
        &wit_path,
        Some("provider"),
        &[],
        &AotOptions {
            exports: ["exchange", "close", "status", "release"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let caller = compile_file_with_options(
        &caller_path,
        &wit_path,
        Some("caller"),
        &[],
        &AotOptions {
            imports: ["close", "status", "release"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("host", n)))
                .collect(),
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "api#exchange".into(),
                source: Symbol::namespaced("host", "exchange"),
            }],
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            ..Default::default()
        },
    )
    .unwrap();
    artifact(
        &output,
        "error-context-ready-provider-production",
        &provider,
    );
    artifact(&output, "error-context-ready-caller-production", &caller);
    let provider_observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&provider),
    );
    let caller_observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&caller),
    );
    assert!(provider_observed.starts_with(&provider) && caller_observed.starts_with(&caller));
    artifact(
        &output,
        "error-context-ready-provider-observed",
        &provider_observed,
    );
    artifact(
        &output,
        "error-context-ready-caller-observed",
        &caller_observed,
    );
    let bytes = super::composites::compose(&provider_observed, &caller_observed, 2);
    artifact(&output, "error-context-ready-composed", &bytes);
    let component = Component::new(engine(), &bytes).unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(200_000_000).unwrap();
    macro_rules! healthy {
        ($v:expr) => {
            match $v {
                Ok(v) => v,
                Err(e) => {
                    drop(store);
                    panic!(
                        "context Ready entire failed Store consumed before Native-only error: {e:#}"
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
    let run = healthy!(
        instance.get_typed_func::<(String,), (Result<String, String>,)>(&mut store, index)
    );
    let api = instance
        .get_export_index(&mut store, Some(&pv), "api")
        .unwrap();
    let index = instance
        .get_export_index(&mut store, Some(&api), "status")
        .unwrap();
    let status = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, index));
    let index = instance
        .get_export_index(&mut store, Some(&api), "release")
        .unwrap();
    let release = healthy!(instance.get_typed_func::<(), (bool,)>(&mut store, index));
    let mut counters = Vec::new();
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
    let label = "shared-Ready:λ🦀\0雪".to_owned();
    let result = healthy!(
        drive(store.run_concurrent(async |accessor| {
            let mut call = std::pin::pin!(run.call_concurrent(accessor, (label.clone(),)));
            let mut pending = false;
            for _ in 0..64 {
                yield_driver_once().await;
                std::future::poll_fn(|cx| match call.as_mut().poll(cx) {
                    std::task::Poll::Pending => {
                        std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    }
                    std::task::Poll::Ready(_) => std::task::Poll::Ready(Err(wasmtime::Error::msg(
                        "waiting child completed before cancellation",
                    ))),
                })
                .await?;
                if status.call_concurrent(accessor, ()).await?.0 == 1 {
                    pending = true;
                    break;
                }
            }
            wasmtime::ensure!(pending, "Source provider never Pending");
            accessor.with(|mut a| a.as_context_mut().gc(None))?;
            wasmtime::ensure!(
                release.call_concurrent(accessor, ()).await?.0,
                "Source provider release rejected"
            );
            let mut ready = false;
            for _ in 0..64 {
                yield_driver_once().await;
                std::future::poll_fn(|cx| match call.as_mut().poll(cx) {
                    std::task::Poll::Pending => {
                        std::task::Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    }
                    std::task::Poll::Ready(_) => std::task::Poll::Ready(Err(wasmtime::Error::msg(
                        "waiting child completed after provider release",
                    ))),
                })
                .await?;
                if run.call_concurrent(accessor, ("status".into(),)).await?.0 == Ok("1".into()) {
                    ready = true;
                    break;
                }
            }
            wasmtime::ensure!(
                ready,
                "context import never became Ready before child cancellation"
            );
            accessor.with(|mut a| a.as_context_mut().gc(None))?;
            wasmtime::ensure!(
                run.call_concurrent(accessor, ("cancel".into(),)).await?.0
                    == Ok("cancelled-child".into()),
                "Source child cancellation control failed"
            );
            call.await
        }))
        .and_then(|r| r)
    )
    .0;
    let mut before = Vec::new();
    for f in &counters {
        before.push(healthy!(drive(f.call_async(&mut store, ()))).0);
    }
    healthy!(store.gc(None));
    let late = healthy!(drive(run.call_async(&mut store, ("late".into(),)))).0;
    healthy!(store.gc(None));
    let mut after = Vec::new();
    for f in &counters {
        after.push(healthy!(drive(f.call_async(&mut store, ()))).0);
    }
    drop(store);
    println!(
        "error-context-ready original-call={result:?} Native-decoded-multi-await={late:?} before={before:?} after={after:?} real-Pending-before-release=true Ready-before-child-cancel=true Ready-cancel-false=true duplicate-child-cancel-false=true shared-identical=true duplicate-close-noop=true both-aliases-closed=true whole-healthy-Store-consumed-before-Native-assertions=true"
    );
    assert_eq!(result, Err("cancelled".into()));
    assert_eq!(late, Ok(label));
    assert_eq!(before, vec![1u64 << 32, 1, 0, (2u64 << 32) | 1, 1, 0]);
    assert_eq!(after, vec![1u64 << 32, 1, 0, 2u64 << 32, 2, 0]);
}
