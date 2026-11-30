//! A real canonical caller cancels one invocation while another stays pending.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, ComponentExportIndex, Instance, Linker, TypedFunc, Val},
};

const WIT: &str = r#"package test:export-cancellation;
world api {
 import work:async func(ticket:u32,mode:u32,label:string)->string;
 import cleanup:async func(ticket:u32,mode:u32,label:string)->string;
 import done:func(ticket:u32);
 export run:async func(ticket:u32,mode:u32)->u32;
 export run-alt:async func(ticket:u32,mode:u32)->u32;
}"#;
pub(super) const SOURCE: &str = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized))
(def ^:dynamic *ticket* 0)
(defn invoke-pair [ticket mode offset]
 (future (binding [*ticket* ticket]
  (if (== marker 1) nil (throw "initialization replay"))
  (let [label (str "request-λ𝄞-" ticket "-" mode)]
   (try
    (let [reply (await (host/work ticket mode label))]
     (if (= reply (str label "|reply")) nil (throw "body payload crossed"))
     (if (== *ticket* ticket) nil (throw "body binding crossed"))
     (+ offset ticket))
    (finally
     (let [reply (await (host/cleanup ticket mode (str label "|finally")))]
      (if (= reply (str label "|finally|reply")) nil (throw "cleanup payload crossed"))
      (if (== *ticket* ticket) nil (throw "cleanup binding crossed"))
      (sync/done ticket))))))))
(defn run [ticket mode] (invoke-pair ticket mode 100))
(defn run-alt [ticket mode] (invoke-pair ticket mode 200))"#;

fn caller(callee: &[u8], source_cancel: bool) -> Vec<u8> {
    use wasm_encoder::*;
    let template: &[u8] = if source_cancel {
        include_bytes!("../fixtures/canonical_source_cancel_export_pair.wasm")
    } else {
        include_bytes!("../fixtures/canonical_event6_export_pair.wasm")
    };
    let mut result = Component::new();
    let mut depth = 0;
    let mut inserted = false;
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    assert!(!inserted);
                    inserted = true;
                    result.section(&RawSection { id, data: callee });
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[usize::try_from(range.start).unwrap()
                            ..usize::try_from(range.end).unwrap()],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert!(inserted);
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
#[derive(Default)]
struct Trace {
    mode: u32,
    source_cancel: bool,
    starts: Vec<(String, u32)>,
    polled: Vec<(String, u32)>,
    returned: Vec<(String, u32)>,
    drops: Vec<(String, u32)>,
    done: Vec<u32>,
    ready: bool,
    ack: bool,
    released: bool,
    wakers: Vec<Waker>,
}
struct Operation(String, u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.2.lock().unwrap().drops.push((self.0.clone(), self.1));
    }
}
#[derive(Clone)]
struct Observations {
    memory: TypedFunc<(), (u64,)>,
    operations: TypedFunc<(), (u64,)>,
    drivers: Vec<TypedFunc<(), (u32,)>>,
}
fn member(instance: Instance, store: &mut Store<()>, name: &str) -> ComponentExportIndex {
    let (_, view) = instance
        .get_export(&mut *store, None, "source-view")
        .unwrap();
    instance
        .get_export(&mut *store, Some(&view), name)
        .unwrap()
        .1
}
#[test]
fn canonical_event6_cancels_only_its_target_and_drains_cleanup_before_other_export_runs() {
    pair_cancellation(false)
}
#[test]
// Without caller cancellation, task.cancel is forbidden by the canonical ABI.
// An uncaught cancelled root has no ordinary u32 payload, like a failed root.
fn source_root_cancellation_without_caller_request_consumes_the_failed_store() {
    pair_cancellation(true)
}
fn pair_cancellation(source_cancel: bool) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    let text = if source_cancel {
        SOURCE.replace("(defn run [ticket mode] (invoke-pair ticket mode 100))\n(defn run-alt [ticket mode] (invoke-pair ticket mode 200))", r#"(defn wrap [ticket mode offset]
 (let [root (invoke-pair ticket mode offset)]
  (if (== ticket 1)
   (future
    (let [label (str "request-λ𝄞-" ticket "-" mode "|control")]
     (if (= (await (host/control ticket mode label)) (str label "|reply")) nil
      (throw "wrong source cancellation control"))
     (if (suss.async/cancel! root) nil (throw "root was not pending"))
     (sync/latch))) nil)
  root))
(defn run [ticket mode] (wrap ticket mode 100))
(defn run-alt [ticket mode] (wrap ticket mode 200))"#)
    } else {
        SOURCE.into()
    };
    std::fs::write(&source, text).unwrap();
    std::fs::write(&wit, if source_cancel { WIT.replace(" import done:", " import control:async func(ticket:u32,mode:u32,label:string)->string;\n import latch:func();\n import done:") } else { WIT.into() }).unwrap();
    let mut options = AotOptions {
        exports: vec![
            ("run".into(), Symbol::namespaced("app", "run")),
            ("run-alt".into(), Symbol::namespaced("app", "run-alt")),
        ],
        imports: vec![("done".into(), Symbol::namespaced("sync", "done"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "cleanup".into(),
                source: Symbol::namespaced("host", "cleanup"),
            },
            AsyncImportMapping {
                wit_name: "work".into(),
                source: Symbol::namespaced("host", "work"),
            },
        ],
        ..Default::default()
    };
    if source_cancel {
        options.async_imports.push(AsyncImportMapping {
            wit_name: "control".into(),
            source: Symbol::namespaced("host", "control"),
        });
        options
            .imports
            .push(("latch".into(), Symbol::namespaced("sync", "latch")));
    }
    let capacity = if source_cancel { 192u64 } else { 128 };
    let prefix = if source_cancel {
        "export-source-root-cancel"
    } else {
        "export-cancel"
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    artifact(&format!("{prefix}-original-validated"), &original);
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    for (kind, callee, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("{prefix}-{kind}-callee"), &callee);
        let bytes = caller(&callee, source_cancel);
        artifact(&format!("{prefix}-{kind}-caller"), &bytes);
        let component = Component::new(engine(), bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut observations = None::<Observations>;
        let mut linker = Linker::new(engine());
        for phase in if source_cancel {
            vec!["work", "cleanup", "control"]
        } else {
            vec!["work", "cleanup"]
        } {
            let native = trace.clone();
            linker
                .root()
                .func_new_concurrent(phase, move |accessor, _, params, results| {
                    let [Val::U32(ticket), Val::U32(mode), Val::String(label)] = params else {
                        panic!("complete native string request")
                    };
                    let ticket = *ticket;
                    let mode = *mode;
                    let label = label.clone();
                    assert!((1..=2).contains(&ticket));
                    assert!(mode <= 1);
                    assert_eq!(
                        label,
                        format!(
                            "request-λ𝄞-{ticket}-{mode}{}",
                            match phase {
                                "cleanup" => "|finally",
                                "control" => "|control",
                                _ => "",
                            }
                        )
                    );
                    {
                        let mut s = native.lock().unwrap();
                        assert_eq!(s.mode, mode);
                        assert!(!s.starts.contains(&(phase.into(), ticket)));
                        s.starts.push((phase.into(), ticket));
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let native = native.clone();
                    let operation = Operation(phase.into(), ticket, native.clone());
                    Box::pin(async move {
                        let _operation = operation;
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            let mut s = native.lock().unwrap();
                            if first {
                                first = false;
                                s.polled.push((phase.into(), ticket));
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                                s.wakers.push(cx.waker().clone());
                                cx.waker().wake_by_ref();
                                return Poll::Pending;
                            }
                            let complete = match (phase, ticket) {
                                ("work", 1) => mode == 1 && s.polled.contains(&("work".into(), 2)),
                                ("work", 2) => s.released,
                                ("cleanup", 1) => s.ready,
                                ("cleanup", 2) => s.released,
                                ("control", 1) => {
                                    s.polled.contains(&("work".into(), 2))
                                        && s.polled.contains(&(
                                            if mode == 0 {
                                                "work".into()
                                            } else {
                                                "cleanup".into()
                                            },
                                            1,
                                        ))
                                }
                                _ => unreachable!(),
                            };
                            if complete {
                                Poll::Ready(())
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await;
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        results[0] = Val::String(format!("{label}|reply"));
                        let mut s = native.lock().unwrap();
                        s.returned.push((phase.into(), ticket));
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Ok(())
                    })
                })
                .unwrap();
        }
        let native = trace.clone();
        linker
            .root()
            .func_new("done", move |mut store, _, params, results| {
                let [Val::U32(ticket)] = params else {
                    panic!("done ticket")
                };
                assert!(results.is_empty());
                let mut s = native.lock().unwrap();
                assert!(s.returned.contains(&("cleanup".into(), *ticket)));
                assert!(!s.done.contains(ticket));
                s.done.push(*ticket);
                drop(s);
                store.gc(None)?;
                Ok(())
            })
            .unwrap();
        if source_cancel {
            let native = trace.clone();
            linker
                .root()
                .func_new("latch", move |_, _, params, results| {
                    assert!(params.is_empty() && results.is_empty());
                    let mut s = native.lock().unwrap();
                    assert!(!s.ready && !s.released);
                    assert!(
                        s.returned.contains(&("control".into(), 1))
                            && s.drops.contains(&("control".into(), 1))
                    );
                    assert!(
                        s.polled.contains(&("work".into(), 2))
                            && !s.returned.contains(&("work".into(), 2))
                    );
                    assert!(!s.returned.contains(&("cleanup".into(), 1)));
                    s.ready = true;
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                })
                .unwrap();
        }
        let native = trace.clone();
        linker
            .root()
            .func_new("ready", move |_, _, params, results| {
                assert!(params.is_empty());
                let mut s = native.lock().unwrap();
                let ready = if s.source_cancel {
                    s.ready
                } else {
                    s.polled.contains(&("work".into(), 2))
                        && if s.mode == 0 {
                            s.polled.contains(&("work".into(), 1))
                        } else {
                            s.polled.contains(&("cleanup".into(), 1))
                        }
                };
                if ready {
                    s.ready = true;
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                results[0] = Val::U32(u32::from(ready));
                Ok(())
            })
            .unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new("ack", move |mut store, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                {
                    let s = native.lock().unwrap();
                    assert!(s.ready);
                    assert!(!s.ack && !s.released);
                    assert_eq!(s.done, [1]);
                    assert!(s.returned.contains(&("cleanup".into(), 1)));
                    assert!(s.drops.contains(&("cleanup".into(), 1)));
                    assert!(s.drops.contains(&("work".into(), 1)));
                    assert!(!s.returned.contains(&("work".into(), 2)));
                    assert!(!s.drops.contains(&("work".into(), 2)));
                    assert!(!s.starts.contains(&("cleanup".into(), 2)));
                    if s.source_cancel {
                        assert!(
                            s.returned.contains(&("control".into(), 1))
                                && s.drops.contains(&("control".into(), 1))
                        );
                    }
                }
                store.gc(None)?;
                let mut s = native.lock().unwrap();
                s.ack = true;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                Ok(())
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        if observe {
            let memory_index = member(instance, &mut store, "canonical-stats");
            let operations_index = member(instance, &mut store, "async-ownership-stats");
            let mut drivers = Vec::new();
            for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                let index = member(instance, &mut store, name);
                drivers.push(instance.get_typed_func(&mut store, index).unwrap());
            }
            observations = Some(Observations {
                memory: instance.get_typed_func(&mut store, memory_index).unwrap(),
                operations: instance
                    .get_typed_func(&mut store, operations_index)
                    .unwrap(),
                drivers,
            });
        }
        for distinct in [false, true] {
            let run = instance
                .get_typed_func::<(u32,), (u32,)>(
                    &mut store,
                    if distinct {
                        "cancel-different"
                    } else {
                        "cancel-same"
                    },
                )
                .unwrap();
            for mode in [0, 1] {
                *trace.lock().unwrap() = Trace {
                    mode,
                    source_cancel,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let outcome = drive(store.run_concurrent(async |accessor| {
                    let mut pending = pin!(run.call_concurrent(accessor, (mode,)));
                    std::future::poll_fn(|cx| {
                        assert!(
                            pending.as_mut().poll(cx).is_pending(),
                            "survivor must remain pending through target acknowledgment"
                        );
                        let mut s = trace.lock().unwrap();
                        if s.ack {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    // The native acknowledgment has checked real cleanup and
                    // disposal. The survivor is still gated. Queue ordinary
                    // observation calls after suspension, outside a host sync
                    // callback, using the pinned runtime's concurrent API.
                    if let Some(obs) = &observations {
                        assert_ne!(obs.memory.call_concurrent(accessor, ()).await.unwrap().0, 0);
                        assert_eq!(
                            obs.operations
                                .call_concurrent(accessor, ())
                                .await
                                .unwrap()
                                .0,
                            (capacity << 32) | 1
                        );
                        for (i, driver) in obs.drivers.iter().enumerate() {
                            assert_eq!(
                                driver.call_concurrent(accessor, ()).await.unwrap().0,
                                if distinct {
                                    u32::from(i == 1)
                                } else {
                                    u32::from(i == 0)
                                },
                                "target retires while the other invocation stays rooted"
                            );
                        }
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        assert!(s.ack && !s.released);
                        assert!(!s.returned.contains(&("work".into(), 2)));
                        assert!(!s.drops.contains(&("work".into(), 2)));
                        s.released = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    pending.await
                }));
                if source_cancel {
                    let error = match outcome {
                        Err(error) | Ok(Err(error)) => error,
                        Ok(Ok(_)) => {
                            panic!("uncaught cancelled root cannot return an ordinary u32")
                        }
                    };
                    let diagnostic = format!("{error:#}");
                    // No observer, source probe, retry or guest reentry after
                    // the fatal boundary. Even the sibling's native owner is
                    // examined only after the entire Store is consumed.
                    drop(store);
                    assert!(diagnostic.contains("unreachable"), "{diagnostic}");
                    let s = trace.lock().unwrap();
                    assert!(s.ready && !s.ack && !s.released);
                    assert_eq!(s.done, [1]);
                    assert!(s.returned.contains(&("cleanup".into(), 1)));
                    assert!(s.returned.contains(&("control".into(), 1)));
                    assert!(!s.returned.contains(&("work".into(), 2)));
                    assert!(!s.starts.contains(&("cleanup".into(), 2)));
                    let mut starts = s.starts.clone();
                    let mut drops = s.drops.clone();
                    starts.sort();
                    drops.sort();
                    assert_eq!(
                        starts,
                        vec![
                            ("cleanup".into(), 1),
                            ("control".into(), 1),
                            ("work".into(), 1),
                            ("work".into(), 2)
                        ]
                    );
                    assert_eq!(drops, starts);
                    println!(
                        "source-root-boundary kind=original distinct=false mode=0 caller-cancel-request=false native-accepted=4 native-drops=4 source-cleanup=1 canonical-ack=0 failed-store-consumed=true guest-reentry-after-failure=false"
                    );
                    return;
                }
                let result = outcome.unwrap().unwrap().0;
                assert_eq!(result, if distinct { 202 } else { 102 });
                store.gc(None).unwrap();
                {
                    let s = trace.lock().unwrap();
                    assert!(s.ack);
                    assert_eq!(s.done, [1, 2]);
                    let mut starts = s.starts.clone();
                    let mut drops = s.drops.clone();
                    starts.sort();
                    drops.sort();
                    let mut expected = vec![
                        ("cleanup".into(), 1),
                        ("cleanup".into(), 2),
                        ("work".into(), 1),
                        ("work".into(), 2),
                    ];
                    if source_cancel {
                        expected.push(("control".into(), 1));
                    }
                    expected.sort();
                    assert_eq!(starts, expected);
                    assert_eq!(drops, starts);
                    assert_eq!(s.returned.contains(&("work".into(), 1)), mode == 1);
                }
                if let Some(obs) = observations.clone() {
                    assert_eq!(drive(obs.memory.call_async(&mut store, ())).unwrap().0, 0);
                    assert_eq!(
                        drive(obs.operations.call_async(&mut store, ())).unwrap().0,
                        capacity << 32
                    );
                    for driver in obs.drivers {
                        assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
                let report = if source_cancel {
                    "source-root-export-pair"
                } else {
                    "canonical-export-pair"
                };
                let drops = if source_cancel { 5 } else { 4 };
                println!(
                    "{report} kind={kind} distinct={distinct} mode={mode} canceled-target=1 survivor=2 exact-result={result} cleanup-before-ack=true native-drops={drops} retired=true"
                );
            }
        }
    }
}
