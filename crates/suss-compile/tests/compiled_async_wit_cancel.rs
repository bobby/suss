//! Real canonical external cancellation with dynamically owned string data.
#![cfg(not(target_family = "wasm"))]
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker, Val},
};
#[path = "support/async_cancellation.rs"]
mod async_cancellation;
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;

struct WakeThread(std::thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "external data cancellation stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(2));
            }
        }
    }
}
fn artifact(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(directory) = std::env::var_os("SUSS_ASYNC_CANCEL_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(format!("{name}.wasm")), bytes).unwrap();
    }
}

#[test]
fn canonical_event6_retires_dynamic_body_and_awaited_cleanup_before_ack() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:async-data-cancel; world api {
      import increment: async func(value:u32,label:string)->string;
      export run: async func(mode:u32)->u32;
    }"#,
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (def trace 0)
    (defn run [mode]
      (future
        (if (== mode 0) trace
          (let [label (str "λ\u0000𝄞:" mode)]
            (try
              (if (== mode 1) (await (host/increment 10 (str label "|body"))) nil)
              (catch :default error (set! trace (+ trace 1000)))
              (finally
                (set! trace (+ trace 1))
                (let [reply (await (future (await (host/increment 20 label))))]
                  (await (host/increment 30 (str reply "|last"))))
                (set! trace (+ trace 10))
                (if (== mode 3) (throw 77) nil)))))))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "increment".into(),
            source: Symbol::namespaced("host", "increment"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    // Wrap the production callback before appending observers: the wrapper
    // preserves all original core modules and makes event6 delivery explicit.
    let witnessed = async_cancellation::event6_witness_component(&original);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&witnessed));
    assert!(observed.starts_with(&witnessed));
    let outer = async_cancellation::dynamic_cancellation_caller(&observed);
    artifact("external-original-validated", &original);
    artifact("external-witnessed-validated", &witnessed);
    artifact("external-observed-callee", &observed);
    artifact("external-caller", &outer);
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model_async(true)
        .wasm_component_model_async_stackful(false)
        .wasm_component_model_more_async_builtins(true)
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, &outer).unwrap();
    #[derive(Default)]
    struct Evidence {
        starts: Vec<u32>,
        pending: Vec<u32>,
        completions: Vec<u32>,
        drops: Vec<u32>,
        acknowledgments: usize,
    }
    struct Operation(u32, Arc<Mutex<Evidence>>);
    impl Drop for Operation {
        fn drop(&mut self) {
            self.1.lock().unwrap().drops.push(self.0);
        }
    }
    let evidence = Arc::new(Mutex::new(Evidence::default()));
    let mode = Arc::new(AtomicUsize::new(1));
    let target = Arc::new(AtomicUsize::new(10));
    let ready = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(AtomicBool::new(false));
    let event6_seen = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(Mutex::new(None::<Waker>));
    let mut linker = Linker::<()>::new(&engine);
    let (observed, current_mode, selector, polled, released, wake_cleanup) = (
        evidence.clone(),
        mode.clone(),
        target.clone(),
        ready.clone(),
        gate.clone(),
        wake.clone(),
    );
    linker
        .root()
        .func_new_concurrent("increment", move |_, _, params, results| {
            let [Val::U32(value), Val::String(label)] = params else {
                panic!("native selector and owned Unicode data")
            };
            let value = *value;
            let base = format!("λ\0𝄞:{}", current_mode.load(Ordering::SeqCst));
            let expected = match value {
                10 => format!("{base}|body"),
                20 => base,
                30 => format!("{base}|host|last"),
                _ => panic!("unexpected operation"),
            };
            assert_eq!(
                *label, expected,
                "data survives nested source suspension and GC"
            );
            let reply = format!("{label}|host");
            observed.lock().unwrap().starts.push(value);
            let operation = Operation(value, observed.clone());
            let (observed, selector, polled, released, wake_cleanup) = (
                observed.clone(),
                selector.clone(),
                polled.clone(),
                released.clone(),
                wake_cleanup.clone(),
            );
            Box::pin(async move {
                let _operation = operation;
                let mut first = true;
                std::future::poll_fn(|cx| {
                    if first {
                        first = false;
                        observed.lock().unwrap().pending.push(value);
                        if value as usize == selector.load(Ordering::SeqCst) {
                            polled.store(true, Ordering::SeqCst);
                        }
                        cx.waker().wake_by_ref();
                        return Poll::<()>::Pending;
                    }
                    if value == 10 {
                        return Poll::Pending;
                    }
                    if value == 20
                        && selector.load(Ordering::SeqCst) == 20
                        && !released.load(Ordering::SeqCst)
                    {
                        *wake_cleanup.lock().unwrap() = Some(cx.waker().clone());
                        return Poll::Pending;
                    }
                    Poll::Ready(())
                })
                .await;
                results[0] = Val::String(reply);
                observed.lock().unwrap().completions.push(value);
                Ok(())
            })
        })
        .unwrap();
    let collections = Arc::new(AtomicUsize::new(0));
    let (polled, gc_count) = (ready.clone(), collections.clone());
    linker
        .root()
        .func_wrap("ready", move |mut store, (): ()| {
            let pending = polled.load(Ordering::SeqCst);
            if pending {
                store.gc(None)?;
                gc_count.fetch_add(1, Ordering::SeqCst);
            }
            Ok((u32::from(pending),))
        })
        .unwrap();
    let (seen, observed, selector, released, wake_cleanup) = (
        event6_seen.clone(),
        evidence.clone(),
        target.clone(),
        gate.clone(),
        wake.clone(),
    );
    linker
        .root()
        .func_wrap("event6-witness", move |mut store, (): ()| {
            store.gc(None)?;
            assert!(
                !seen.swap(true, Ordering::SeqCst),
                "exactly one event6 per call"
            );
            assert!(!released.load(Ordering::SeqCst));
            if selector.load(Ordering::SeqCst) == 20 {
                let evidence = observed.lock().unwrap();
                assert_eq!(evidence.starts.last(), Some(&20));
                assert_eq!(evidence.pending.last(), Some(&20));
                assert_eq!(
                    evidence.completions.len(),
                    2 * evidence.acknowledgments,
                    "awaited child is pending through event6"
                );
                assert!(evidence.starts.len() > evidence.drops.len());
            }
            released.store(true, Ordering::SeqCst);
            if let Some(waker) = wake_cleanup.lock().unwrap().take() {
                waker.wake();
            }
            Ok(())
        })
        .unwrap();
    let (observed, seen) = (evidence.clone(), event6_seen.clone());
    linker
        .root()
        .func_wrap("ack", move |_, (): ()| {
            assert!(seen.load(Ordering::SeqCst));
            let mut evidence = observed.lock().unwrap();
            let mut starts = evidence.starts.clone();
            let mut drops = evidence.drops.clone();
            starts.sort_unstable();
            drops.sort_unstable();
            assert_eq!(
                drops, starts,
                "host ownership disposed before canonical ack"
            );
            assert_eq!(
                evidence.completions.len(),
                2 * (evidence.acknowledgments + 1),
                "both dynamic cleanup replies precede ack"
            );
            evidence.acknowledgments += 1;
            Ok(())
        })
        .unwrap();
    let mut store = Store::new(&engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
    let cancel = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "cancel-run")
        .unwrap();
    let observe = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "observe")
        .unwrap();
    let canonical = instance
        .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
        .unwrap();
    let ownership = instance
        .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
        .unwrap();
    let retirement = instance
        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
        .unwrap();
    for (round, value) in [1u32, 2, 3].into_iter().enumerate() {
        mode.store(value as usize, Ordering::SeqCst);
        target.store(if value == 1 { 10 } else { 20 }, Ordering::SeqCst);
        ready.store(false, Ordering::SeqCst);
        gate.store(false, Ordering::SeqCst);
        event6_seen.store(false, Ordering::SeqCst);
        store.set_fuel(100_000_000).unwrap();
        assert_eq!(
            drive(
                store.run_concurrent(async |accessor| cancel
                    .call_concurrent(accessor, (value,))
                    .await)
            )
            .unwrap()
            .unwrap(),
            (99,)
        );
        assert!(ready.load(Ordering::SeqCst));
        assert_eq!(evidence.lock().unwrap().acknowledgments, round + 1);
        store.gc(None).unwrap();
        assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
        assert_eq!(
            drive(ownership.call_async(&mut store, ())).unwrap().0,
            64u64 << 32
        );
        assert_eq!(drive(retirement.call_async(&mut store, ())).unwrap().0, 0);
        assert_eq!(
            drive(
                store
                    .run_concurrent(async |accessor| observe.call_concurrent(accessor, (0,)).await)
            )
            .unwrap()
            .unwrap(),
            (11 * (round as u32 + 1),)
        );
    }
    let evidence = evidence.lock().unwrap();
    assert_eq!(
        collections.load(Ordering::SeqCst),
        3,
        "GC while each body/cleanup operation was pending"
    );
    assert_eq!(evidence.starts, [10, 20, 30, 20, 30, 20, 30]);
    assert_eq!(
        evidence.pending, evidence.starts,
        "all operations really suspended"
    );
    assert_eq!(evidence.completions, [20, 30, 20, 30, 20, 30]);
}
