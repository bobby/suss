//! Real canonical external cancellation with dynamically owned string data.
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
#[path = "support/async_receipt_race.rs"]
mod async_receipt_race;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;

struct WakeThread(std::thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F: Future>(future: F) -> F::Output {
    drive_hook(future, || {})
}
fn drive_hook<F: Future>(future: F, mut on_pending: impl FnMut()) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                on_pending();
                assert!(
                    std::time::Instant::now() < deadline,
                    "external data cancellation stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(2));
            }
        }
    }
}

fn returned_receipt_retirement(grouped: bool, mixed: bool) {
    assert!(!mixed || grouped);
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        r#"package test:receipt-race; world api {
      import exchange: async func(value:string)->string;
      export run: async func(value:string)->result<string,string>;
    }"#,
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (def active (atom nil))
    (def cancellations (atom 0))
    (defn cancel-saved []
      (if (suss.async/cancel! @active)
        (swap! cancellations inc)
        (throw "completion was not pending at the Returned callback")))
    (defn run [value]
      (future
        (if (= value "probe") (suss.result/ok (str @cancellations))
          (let [operation (host/exchange value)]
            (reset! active operation)
            (try (suss.result/ok (await operation))
              (catch :default error (suss.result/err "cancelled")))))))"#,
    )
    .unwrap();
    if grouped {
        let text=std::fs::read_to_string(&wit).unwrap().replace("import exchange: async func(value:string)->string;", "import exchange: async func(value:string)->string; import cleanup: async func(value:string)->string;");
        std::fs::write(&wit, text).unwrap();
        std::fs::write(&source,r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
        (def active (atom nil)) (def raced (atom false)) (def cancellations (atom 0))
        (defn cancel-saved []
          (if @raced nil
            (do (reset! raced true)
              (if (suss.async/cancel! @active) (swap! cancellations inc)
                (throw "completion was not pending at the Returned callback")))))
        (defn run [value]
          (future
            (if (= value "probe") (suss.result/ok (str @cancellations))
              (let [operation (host/exchange value)]
                (reset! active operation) (reset! raced false)
                (try (suss.result/ok (await operation))
                  (catch :default error (suss.result/err "cancelled"))
                  (finally
                    (if (= (await (host/cleanup value)) (str value "|cleanup")) nil
                      (throw "wrong cleanup provider result"))))))))"#).unwrap();
    }
    if mixed {
        let text = std::fs::read_to_string(&wit).unwrap().replace(
            "import exchange:",
            "import mark: func(value:string,stage:u32)->string; import exchange:",
        );
        std::fs::write(&wit, text).unwrap();
        let text = std::fs::read_to_string(&source).unwrap()
            .replace("(finally\n                    (if", "(finally\n                    (if (= (host/mark value 0) (str value \"|mark0\")) nil (throw \"wrong sync-before\"))\n                    (if")
            .replace("(throw \"wrong cleanup provider result\"))", "(throw \"wrong cleanup provider result\"))\n                    (if (= (host/mark value 1) (str value \"|mark1\")) nil (throw \"wrong sync-after\"))");
        assert!(text.contains("host/mark value 0") && text.contains("host/mark value 1"));
        std::fs::write(&source, text).unwrap();
    }
    let mut options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "exchange".into(),
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    if grouped {
        options.async_imports.push(AsyncImportMapping {
            wit_name: "cleanup".into(),
            source: Symbol::namespaced("host", "cleanup"),
        });
    }
    if mixed {
        options
            .imports
            .push(("mark".into(), Symbol::namespaced("host", "mark")));
    }
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact(
        if mixed {
            "mixed-receipt-original-validated"
        } else if grouped {
            "group-receipt-original-validated"
        } else {
            "receipt-original-validated"
        },
        &original,
    );
    for hooked in [false, true] {
        let base = if hooked {
            async_receipt_race::cancel_before_returned_callback(&original)
        } else {
            original.clone()
        };
        let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&base));
        assert!(observed.starts_with(&base));
        let label = if mixed {
            if hooked {
                "mixed-receipt-race"
            } else {
                "mixed-receipt-control"
            }
        } else {
            match (grouped, hooked) {
                (true, true) => "group-receipt-race",
                (true, false) => "group-receipt-control",
                (false, true) => "receipt-race",
                (false, false) => "receipt-control",
            }
        };
        artifact(&format!("{label}-base"), &base);
        artifact(&format!("{label}-observed"), &observed);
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
        let component = Component::new(&engine, &observed).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(&engine)
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            if mixed {
                vec!["mark", "exchange", "cleanup"]
            } else if grouped {
                vec!["exchange", "cleanup"]
            } else {
                vec!["exchange"]
            }
        );
        let expected = Arc::new(Mutex::new(None::<String>));
        let pending = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(Mutex::new(None::<Waker>));
        let starts = Arc::new(AtomicUsize::new(0));
        let returned = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        struct Operation(Arc<AtomicUsize>);
        impl Drop for Operation {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let mut linker = Linker::new(&engine);
        let (
            host_expected,
            host_pending,
            host_gate,
            host_wake,
            host_starts,
            host_returned,
            host_drops,
        ) = (
            expected.clone(),
            pending.clone(),
            gate.clone(),
            wake.clone(),
            starts.clone(),
            returned.clone(),
            drops.clone(),
        );
        linker
            .root()
            .func_new_concurrent("exchange", move |_, _, params, results| {
                let input = host_expected.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[Val::String(input.clone())]);
                host_starts.fetch_add(1, Ordering::SeqCst);
                let operation = Operation(host_drops.clone());
                let (pending, gate, wake, returned) = (
                    host_pending.clone(),
                    host_gate.clone(),
                    host_wake.clone(),
                    host_returned.clone(),
                );
                Box::pin(async move {
                    let _operation = operation;
                    std::future::poll_fn(|cx| {
                        if gate.load(Ordering::SeqCst) {
                            Poll::Ready(())
                        } else {
                            *wake.lock().unwrap() = Some(cx.waker().clone());
                            pending.store(true, Ordering::SeqCst);
                            Poll::Pending
                        }
                    })
                    .await;
                    results[0] = Val::String(format!("{input}|returned λ\0𝄞"));
                    returned.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let cleanup_starts = Arc::new(AtomicUsize::new(0));
        let cleanup_drops = Arc::new(AtomicUsize::new(0));
        let sync_calls = Arc::new(AtomicUsize::new(0));
        let cleanup_order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        if mixed {
            let (expected, calls, starts, drops, order) = (
                expected.clone(),
                sync_calls.clone(),
                cleanup_starts.clone(),
                cleanup_drops.clone(),
                cleanup_order.clone(),
            );
            linker
                .root()
                .func_new("mark", move |mut store, _, params, results| {
                    let input = expected.lock().unwrap().clone().unwrap();
                    let call = calls.fetch_add(1, Ordering::SeqCst);
                    let stage = (call % 2) as u32;
                    assert_eq!(params, &[Val::String(input.clone()), Val::U32(stage)]);
                    let completed = call / 2 + usize::from(stage == 1);
                    assert_eq!(starts.load(Ordering::SeqCst), completed);
                    assert_eq!(drops.load(Ordering::SeqCst), completed);
                    order.lock().unwrap().push(if stage == 0 {
                        "sync-before"
                    } else {
                        "sync-after"
                    });
                    store.gc(None)?;
                    results[0] = Val::String(format!("{input}|mark{stage}"));
                    Ok(())
                })
                .unwrap();
        }
        if grouped {
            let (expected, starts, drops) = (
                expected.clone(),
                cleanup_starts.clone(),
                cleanup_drops.clone(),
            );
            let order = cleanup_order.clone();
            linker
                .root()
                .func_new_concurrent("cleanup", move |accessor, _, params, results| {
                    let input = expected.lock().unwrap().clone().unwrap();
                    assert_eq!(params, &[Val::String(input.clone())]);
                    starts.fetch_add(1, Ordering::SeqCst);
                    order.lock().unwrap().push("async-start");
                    let order = order.clone();
                    let operation = Operation(drops.clone());
                    Box::pin(async move {
                        let _operation = operation;
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            if first {
                                first = false;
                                cx.waker().wake_by_ref();
                                Poll::Pending
                            } else {
                                Poll::Ready(())
                            }
                        })
                        .await;
                        accessor
                            .with(|mut access| {
                                use wasmtime::AsContextMut;
                                access.as_context_mut().gc(None)
                            })
                            .unwrap();
                        order.lock().unwrap().push("async-return");
                        results[0] = Val::String(format!("{input}|cleanup"));
                        Ok(())
                    })
                })
                .unwrap();
        }
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(String,), (Result<String, String>,)>(&mut store, "run")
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
        for round in 0..12 {
            let input = match round % 3 {
                0 => String::new(),
                1 => "λ\0𝄞".repeat(128),
                _ => format!("payload{round}\0🦀"),
            };
            *expected.lock().unwrap() = Some(input.clone());
            pending.store(false, Ordering::SeqCst);
            gate.store(false, Ordering::SeqCst);
            store.set_fuel(100_000_000).unwrap();
            let result = drive_hook(
                store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (input.clone(),)).await
                }),
                || {
                    // Release only after the outer caller itself returns Pending:
                    // initial lower has finished and source saved the pending future.
                    if pending.load(Ordering::SeqCst) && !gate.swap(true, Ordering::SeqCst) {
                        if let Some(waker) = wake.lock().unwrap().take() {
                            waker.wake();
                        }
                    }
                },
            )
            .unwrap()
            .unwrap()
            .0;
            assert!(pending.load(Ordering::SeqCst));
            assert_eq!(
                result,
                if hooked {
                    Err("cancelled".into())
                } else {
                    Ok(format!("{input}|returned λ\0𝄞"))
                },
                "{label} round{round}"
            );
            for count in [&starts, &returned, &drops] {
                assert_eq!(
                    count.load(Ordering::SeqCst),
                    round + 1,
                    "native operation really returned dynamic data and dropped"
                );
            }
            if grouped {
                assert_eq!(cleanup_starts.load(Ordering::SeqCst), round + 1);
                assert_eq!(cleanup_drops.load(Ordering::SeqCst), round + 1);
            }
            if mixed {
                assert_eq!(sync_calls.load(Ordering::SeqCst), 2 * (round + 1));
                assert_eq!(
                    *cleanup_order.lock().unwrap(),
                    ["sync-before", "async-start", "async-return", "sync-after"].repeat(round + 1)
                );
            }
            store.gc(None).unwrap();
            assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
            assert_eq!(
                drive(ownership.call_async(&mut store, ())).unwrap().0,
                (if grouped { 128u64 } else { 64u64 }) << 32
            );
            assert_eq!(drive(retirement.call_async(&mut store, ())).unwrap().0, 0);
            let probe = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, ("probe".into(),)).await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(
                probe,
                Ok(if hooked {
                    (round + 1).to_string()
                } else {
                    "0".into()
                }),
                "actual compiled source cancellation ran once per real Returned event"
            );
            assert_eq!(starts.load(Ordering::SeqCst), round + 1);
        }
    }
}
#[test]
fn returned_dynamic_receipt_retires_data_when_pending_source_cancellation_wins() {
    returned_receipt_retirement(false, false);
}
#[test]
fn returned_dynamic_receipt_source_cancellation_drains_another_provider() {
    returned_receipt_retirement(true, false);
}
#[test]
fn mixed_returned_receipt_source_cancellation_runs_sync_around_async_cleanup() {
    returned_receipt_retirement(true, true);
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

fn event6_retirement(grouped: bool, mixed: bool) {
    assert!(!mixed || grouped);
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
    if grouped {
        let text = std::fs::read_to_string(&wit).unwrap().replace("import increment: async func(value:u32,label:string)->string;", "import increment: async func(value:u32,label:string)->string; import cleanup: async func(value:u32,label:string)->string;");
        std::fs::write(&wit, text).unwrap();
        let text = std::fs::read_to_string(&source)
            .unwrap()
            .replace("host/increment 20", "host/cleanup 20")
            .replace("host/increment 30", "host/cleanup 30");
        std::fs::write(&source, text).unwrap();
    }
    if mixed {
        let text = std::fs::read_to_string(&wit).unwrap().replace(
            "import increment:",
            "import mark: func(value:u32,label:string)->string; import increment:",
        );
        std::fs::write(&wit, text).unwrap();
        let text = std::fs::read_to_string(&source).unwrap()
            .replace("(set! trace (+ trace 1))", "(if (= (host/mark 0 label) (str label \"|mark0\")) nil (throw \"wrong sync-before\")) (set! trace (+ trace 1))")
            .replace("(set! trace (+ trace 10))", "(if (= (host/mark 1 label) (str label \"|mark1\")) nil (throw \"wrong sync-after\")) (set! trace (+ trace 10))");
        assert!(text.contains("host/mark 0 label") && text.contains("host/mark 1 label"));
        std::fs::write(&source, text).unwrap();
    }
    let mut options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "increment".into(),
            source: Symbol::namespaced("host", "increment"),
        }],
        ..Default::default()
    };
    if grouped {
        options.async_imports.push(AsyncImportMapping {
            wit_name: "cleanup".into(),
            source: Symbol::namespaced("host", "cleanup"),
        });
    }
    if mixed {
        options
            .imports
            .push(("mark".into(), Symbol::namespaced("host", "mark")));
    }
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    // Wrap the production callback before appending observers: the wrapper
    // preserves all original core modules and makes event6 delivery explicit.
    let witnessed = async_cancellation::event6_witness_component(&original);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&witnessed));
    assert!(observed.starts_with(&witnessed));
    let outer = if mixed {
        async_cancellation::dynamic_mixed_cancellation_caller(&observed)
    } else if grouped {
        async_cancellation::dynamic_group_cancellation_caller(&observed)
    } else {
        async_cancellation::dynamic_cancellation_caller(&observed)
    };
    artifact(
        &format!(
            "{}external-original-validated",
            if mixed {
                "mixed-"
            } else if grouped {
                "group-"
            } else {
                ""
            }
        ),
        &original,
    );
    artifact(
        &format!(
            "{}external-witnessed-validated",
            if mixed {
                "mixed-"
            } else if grouped {
                "group-"
            } else {
                ""
            }
        ),
        &witnessed,
    );
    artifact(
        &format!(
            "{}external-observed-callee",
            if mixed {
                "mixed-"
            } else if grouped {
                "group-"
            } else {
                ""
            }
        ),
        &observed,
    );
    artifact(
        &format!(
            "{}external-caller",
            if mixed {
                "mixed-"
            } else if grouped {
                "group-"
            } else {
                ""
            }
        ),
        &outer,
    );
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
        sync_stages: Vec<(usize, u32)>,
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
    for provider in if grouped {
        vec!["increment", "cleanup"]
    } else {
        vec!["increment"]
    } {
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
            .func_new_concurrent(provider, move |_, _, params, results| {
                let [Val::U32(value), Val::String(label)] = params else {
                    panic!("native selector and owned Unicode data")
                };
                let value = *value;
                if grouped {
                    assert_eq!(
                        provider,
                        if value == 10 { "increment" } else { "cleanup" },
                        "native provider routing"
                    );
                }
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
    }
    if mixed {
        let (observed, current_mode) = (evidence.clone(), mode.clone());
        linker
            .root()
            .func_new("mark", move |mut store, _, params, results| {
                let [Val::U32(stage), Val::String(label)] = params else {
                    panic!("native sync stage and Unicode label")
                };
                let mode = current_mode.load(Ordering::SeqCst);
                assert_eq!(*label, format!("λ\0𝄞:{mode}"));
                let mut evidence = observed.lock().unwrap();
                let round = evidence.acknowledgments;
                assert_eq!(*stage, (evidence.sync_stages.len() % 2) as u32);
                assert_eq!(
                    evidence.completions.len(),
                    2 * (round + usize::from(*stage == 1)),
                    "sync cleanup straddles awaited async cleanup"
                );
                evidence.sync_stages.push((mode, *stage));
                drop(evidence);
                store.gc(None)?;
                results[0] = Val::String(format!("{label}|mark{stage}"));
                Ok(())
            })
            .unwrap();
    }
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
            if mixed {
                assert_eq!(
                    evidence.sync_stages.len(),
                    2 * (evidence.acknowledgments + 1),
                    "both synchronous cleanup calls precede canonical ack"
                );
            }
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
            (if grouped { 128u64 } else { 64u64 }) << 32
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
    if mixed {
        assert_eq!(
            evidence.sync_stages,
            [(1, 0), (1, 1), (2, 0), (2, 1), (3, 0), (3, 1)]
        );
    }
}

#[test]
fn canonical_event6_retires_dynamic_body_and_awaited_cleanup_before_ack() {
    event6_retirement(false, false);
}
#[test]
fn canonical_event6_drains_cleanup_in_a_different_import_journal_before_ack() {
    event6_retirement(true, false);
}

#[test]
fn mixed_canonical_event6_drains_sync_and_async_cleanup_before_ack() {
    event6_retirement(true, true);
}
