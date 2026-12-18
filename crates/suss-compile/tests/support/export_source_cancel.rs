//! Source cancellation of a task inside one export must leave its sibling live.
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
    component::{Component, Linker, Val},
};

const WIT: &str = r#"package test:export-source-cancellation;
world api {
 import work:async func(ticket:u32,mode:u32,label:string)->string;
 import cleanup:async func(ticket:u32,mode:u32,label:string)->string;
 import control:async func(ticket:u32,mode:u32,label:string)->string;
 import done:func(ticket:u32);
 import latch:func();
 export run:async func(ticket:u32,mode:u32)->result<u32,string>;
 export run-alt:async func(ticket:u32,mode:u32)->result<u32,string>;
}"#;

#[derive(Default)]
struct Trace {
    mode: u32,
    starts: Vec<(&'static str, u32)>,
    polled: Vec<(&'static str, u32)>,
    returned: Vec<(&'static str, u32)>,
    drops: Vec<(&'static str, u32)>,
    done: Vec<u32>,
    cancelled: bool,
    released: bool,
    wakers: Vec<Waker>,
}
struct Operation(&'static str, u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.2.lock().unwrap().drops.push((self.0, self.1));
    }
}

#[test]
fn source_cancellation_drains_its_cleanup_while_another_export_remains_pending() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&wit, WIT).unwrap();
    let text = super::export_cancellation::SOURCE.replace(
        "(defn run [ticket mode] (invoke-pair ticket mode 100))\n(defn run-alt [ticket mode] (invoke-pair ticket mode 200))",
        r#"(defn wrap [ticket mode offset]
 (future
  (let [child (invoke-pair ticket mode offset)]
   (if (== ticket 1)
    (let [label (str "request-λ𝄞-" ticket "-" mode "|control")]
     (if (= (await (host/control ticket mode label)) (str label "|reply")) nil
      (throw "control payload crossed"))
     (if (suss.async/cancel! child) nil (throw "child was not pending"))
     (sync/latch)) nil)
   (try (suss.result/ok (await child))
    (catch :default error
     (if (== ticket 1) (suss.result/err (str "cancelled|" ticket "|" mode)) (throw error)))))))
(defn run [ticket mode] (wrap ticket mode 100))
(defn run-alt [ticket mode] (wrap ticket mode 200))"#,
    );
    assert!(text.contains("child was not pending"));
    std::fs::write(&source, text).unwrap();
    let options = AotOptions {
        exports: vec![
            ("run".into(), Symbol::namespaced("app", "run")),
            ("run-alt".into(), Symbol::namespaced("app", "run-alt")),
        ],
        imports: vec![
            ("done".into(), Symbol::namespaced("sync", "done")),
            ("latch".into(), Symbol::namespaced("sync", "latch")),
        ],
        async_imports: ["work", "cleanup", "control"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: name.into(),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    let scopes =
        std::env::var("SUSS_EXPORT_CANCEL_SCOPES").map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 4);
    for (kind, bytes, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("export-source-cancel-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::new(engine());
        for phase in ["work", "cleanup", "control"] {
            let native = trace.clone();
            linker
                .root()
                .func_new_concurrent(phase, move |accessor, _, params, results| {
                    let [Val::U32(ticket), Val::U32(mode), Val::String(label)] = params else {
                        panic!("complete request")
                    };
                    let (ticket, mode, label) = (*ticket, *mode, label.clone());
                    assert!((1..=2).contains(&ticket));
                    assert_eq!(
                        label,
                        format!(
                            "request-λ𝄞-{ticket}-{mode}{}",
                            match phase {
                                "work" => "",
                                "cleanup" => "|finally",
                                "control" => "|control",
                                _ => unreachable!(),
                            }
                        )
                    );
                    {
                        let mut s = native.lock().unwrap();
                        assert_eq!(s.mode, mode);
                        assert!(!s.starts.contains(&(phase, ticket)));
                        s.starts.push((phase, ticket));
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let native = native.clone();
                    let operation = Operation(phase, ticket, native.clone());
                    Box::pin(async move {
                        let _operation = operation;
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            let mut s = native.lock().unwrap();
                            if first {
                                first = false;
                                s.polled.push((phase, ticket));
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                                s.wakers.push(cx.waker().clone());
                                cx.waker().wake_by_ref();
                                return Poll::Pending;
                            }
                            let complete = match (phase, ticket) {
                                ("work", 1) => mode % 2 == 1 && s.polled.contains(&("work", 2)),
                                ("work", 2) | ("cleanup", 2) => s.released,
                                ("cleanup", 1) => s.cancelled,
                                ("control", 1) => {
                                    s.polled.contains(&("work", 2))
                                        && s.polled.contains(&(
                                            if mode % 2 == 0 { "work" } else { "cleanup" },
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
                        s.returned.push((phase, ticket));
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
            .func_new("latch", move |mut store, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                let mut s = native.lock().unwrap();
                assert!(!s.cancelled && !s.released);
                assert!(s.returned.contains(&("control", 1)) && s.drops.contains(&("control", 1)));
                assert!(
                    s.polled.contains(&("work", 2))
                        && !s.returned.contains(&("work", 2))
                        && !s.drops.contains(&("work", 2))
                );
                assert!(!s.returned.contains(&("cleanup", 1)));
                s.cancelled = true;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                drop(s);
                store.gc(None)?;
                Ok(())
            })
            .unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new("done", move |mut store, _, params, results| {
                let [Val::U32(ticket)] = params else {
                    panic!("ticket")
                };
                assert!(results.is_empty());
                let mut s = native.lock().unwrap();
                assert!(s.returned.contains(&("cleanup", *ticket)));
                assert!(!s.done.contains(ticket));
                s.done.push(*ticket);
                drop(s);
                store.gc(None)?;
                Ok(())
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(u32, u32), (Result<u32, String>,)>(&mut store, "run")
            .unwrap();
        let alt = instance
            .get_typed_func::<(u32, u32), (Result<u32, String>,)>(&mut store, "run-alt")
            .unwrap();
        let memory = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let operations = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                .unwrap()
        });
        let drivers = if observe {
            ["async-retirement-stats", "async-retirement-stats-1"]
                .into_iter()
                .map(|n| {
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, n)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for mode in 0..scopes {
            let distinct = mode % 3 == 0;
            *trace.lock().unwrap() = Trace {
                mode,
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let other = if distinct { alt } else { run };
            let survivor = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (1, mode)));
                let mut b = pin!(other.call_concurrent(accessor, (2, mode)));
                let result = std::future::poll_fn(|cx| {
                    assert!(
                        b.as_mut().poll(cx).is_pending(),
                        "sibling must stay pending"
                    );
                    a.as_mut().poll(cx)
                })
                .await
                .unwrap()
                .0;
                assert_eq!(result, Err(format!("cancelled|1|{mode}")));
                {
                    let s = trace.lock().unwrap();
                    assert!(s.cancelled && !s.released);
                    assert_eq!(s.done, [1]);
                    assert!(
                        s.drops.contains(&("work", 1))
                            && s.drops.contains(&("cleanup", 1))
                            && s.drops.contains(&("control", 1))
                    );
                    assert!(
                        !s.returned.contains(&("work", 2))
                            && !s.drops.contains(&("work", 2))
                            && !s.starts.contains(&("cleanup", 2))
                    );
                }
                if observe {
                    assert_ne!(
                        memory
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        0
                    );
                    assert_eq!(
                        operations
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (192u64 << 32) | 1
                    );
                    for (i, d) in drivers.iter().enumerate() {
                        assert_eq!(
                            d.call_concurrent(accessor, ()).await.unwrap().0,
                            if distinct {
                                u32::from(i == 1)
                            } else {
                                u32::from(i == 0)
                            }
                        );
                    }
                }
                let mut s = trace.lock().unwrap();
                s.released = true;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                drop(s);
                b.await.unwrap().0
            }))
            .unwrap();
            assert_eq!(survivor, Ok(if distinct { 202 } else { 102 }));
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.done, [1, 2]);
                let mut starts = s.starts.clone();
                let mut drops = s.drops.clone();
                starts.sort();
                drops.sort();
                assert_eq!(
                    starts,
                    vec![
                        ("cleanup", 1),
                        ("cleanup", 2),
                        ("control", 1),
                        ("work", 1),
                        ("work", 2)
                    ]
                );
                assert_eq!(starts, drops);
                assert_eq!(s.returned.contains(&("work", 1)), mode % 2 == 1);
            }
            if observe {
                assert_eq!(
                    drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                    0
                );
                assert_eq!(
                    drive(operations.unwrap().call_async(&mut store, ()))
                        .unwrap()
                        .0,
                    192u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            if scopes <= 16 || (mode + 1) % 1000 == 0 {
                println!(
                    "export-source-cancel kind={kind} scopes={} distinct={distinct} cleanup-cancel={} sibling-exact=true native-drops={} allocations-and-roots-retired=true",
                    mode + 1,
                    mode % 2 == 1,
                    5 * (mode + 1)
                );
            }
        }
    }
}
