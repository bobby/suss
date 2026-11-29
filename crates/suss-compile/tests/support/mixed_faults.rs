//! Mixed native and VM failures retain the independent group fixture checks.
//! Successful controls run synchronous calls around awaited cleanup; failed Stores
//! are consumed without diagnostic Wasm calls or repeated cleanup.
use super::*;
#[path = "async_allocation_attempts.rs"]
mod async_allocation_attempts;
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
    signed: i64,
    label: String,
    points: Vec<u64>,
    maybe: Option<(u64, String)>,
}
fn packet_value(packet: &Packet) -> Val {
    Val::Record(vec![
        ("wide".into(), Val::U64(packet.wide)),
        ("signed".into(), Val::S64(packet.signed)),
        ("label".into(), Val::String(packet.label.clone())),
        (
            "points".into(),
            Val::List(packet.points.iter().copied().map(Val::U64).collect()),
        ),
        (
            "maybe".into(),
            Val::Option(
                packet
                    .maybe
                    .as_ref()
                    .map(|(n, s)| Box::new(Val::Tuple(vec![Val::U64(*n), Val::String(s.clone())]))),
            ),
        ),
    ])
}
pub fn run() {
    let wit_text = r#"package test:mixed-group-fault;
    world api {
      record packet { wide:u64,signed:s64,label:string,points:list<u64>,maybe:option<tuple<u64,string>>, }
      import mark:func(stage:u32);
      import work:async func(value:packet,fail:bool)->result<packet,string>;
      import cleanup:async func(value:packet,fail:bool)->result<packet,string>;
      export run:async func(value:packet)->result<packet,string>;
    }"#;
    let source_text = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
    (defn run [packet]
      (future
        (try (do (sync/mark 3) (await (host/work packet true)))
          (catch :default error (sync/mark 2) (await (host/cleanup (assoc packet :label (str (:label packet) "|caught")) false)))
          (finally (sync/mark 0) (await (host/cleanup (assoc packet :label (str (:label packet) "|finally")) false)) (sync/mark 1)))))"#;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![("mark".into(), Symbol::namespaced("sync", "mark"))],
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
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let (first_fault, first_release) =
        async_allocation_attempts::trap_import_returned_data_free(&observed, 0);
    let (second_fault, second_release) =
        async_allocation_attempts::trap_import_returned_data_free(&observed, 1);
    for (kind, bytes, release, retired_providers) in [
        ("original", original, None, 0),
        ("observed", observed, None, 0),
        ("first-fault", first_fault, Some(first_release), 1),
        ("second-fault", second_fault, Some(second_release), 2),
    ] {
        use sha2::{Digest, Sha256};
        let name = format!("mixed-fault-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_MIXED_IMPORT_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        for payload in 0..3 {
            for native_fault in if release.is_some() {
                vec![0u8]
            } else {
                vec![0, 1, 2, 3, 4]
            } {
                let packet = Packet {
                    wide: [9007199254740993, u64::MAX - 1, 0][payload],
                    signed: -9007199254740993,
                    label: format!("fault{payload}λ\0𝄞"),
                    points: vec![u64::MAX, 9007199254740993],
                    maybe: Some((u64::MAX, "nested𝄞".into())),
                };
                let events = Arc::new(Mutex::new(Vec::<String>::new()));
                struct Operation(&'static str, Arc<Mutex<Vec<String>>>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.1.lock().unwrap().push(format!("drop:{}", self.0));
                    }
                }
                let mut linker = Linker::new(engine());
                for name in ["work", "cleanup"] {
                    let (trace, input) = (events.clone(), packet.clone());
                    linker
                        .root()
                        .func_new_concurrent(name, move |_, _, params, results| {
                            let mut request = input.clone();
                            if name == "cleanup" {
                                request.label.push_str("|finally");
                            }
                            assert_eq!(
                                params,
                                &[packet_value(&request), Val::Bool(name == "work")]
                            );
                            trace.lock().unwrap().push(format!("start:{name}"));
                            let operation = Operation(name, trace.clone());
                            let trace = trace.clone();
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
                                if name == "work" && native_fault == 1 {
                                    trace.lock().unwrap().push("fault:work".into());
                                    wasmtime::bail!("group-provider-fault-after-start");
                                }
                                results[0] = if name == "work" {
                                    Val::Result(Err(Some(Box::new(Val::String(
                                        "typed-errorλ\0𝄞".into(),
                                    )))))
                                } else {
                                    Val::Result(Ok(Some(Box::new(packet_value(&request)))))
                                };
                                trace.lock().unwrap().push(format!("return:{name}"));
                                Ok(())
                            })
                        })
                        .unwrap();
                }
                let trace = events.clone();
                linker
                    .root()
                    .func_new("mark", move |mut store, _, params, results| {
                        let [Val::U32(stage)] = params else {
                            panic!("native synchronous cleanup stage")
                        };
                        assert!(results.is_empty());
                        trace.lock().unwrap().push(format!("sync:{stage}"));
                        assert!(
                            *stage <= 1 || *stage == 3,
                            "unexpected source catch recovery"
                        );
                        if (*stage == 0 && native_fault == 2)
                            || (*stage == 1 && native_fault == 3)
                            || (*stage == 3 && native_fault == 4)
                        {
                            trace.lock().unwrap().push("fault:sync".into());
                            wasmtime::bail!("mixed-sync-provider-fault");
                        }
                        store.gc(None)?;
                        Ok(())
                    })
                    .unwrap();
                let mut store = Store::new(engine(), ());
                store.set_fuel(100_000_000).unwrap();
                let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
                let run = instance
                    .get_typed_func::<(Packet,), (Result<Packet, String>,)>(&mut store, "run")
                    .unwrap();
                let result = drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (packet,)).await
                }));
                if native_fault != 0 || release.is_some() {
                    let error = match result {
                        Err(error) | Ok(Err(error)) => error,
                        Ok(Ok(value)) => panic!("fault recovered as {value:?}"),
                    };
                    if let Some(function) = release {
                        assert_eq!(
                            error.downcast_ref::<wasmtime::Trap>(),
                            Some(&wasmtime::Trap::UnreachableCodeReached)
                        );
                        let backtrace = error
                            .downcast_ref::<wasmtime::WasmBacktrace>()
                            .expect("actual VM trap");
                        let frame = &backtrace.frames()[0];
                        assert_eq!(frame.func_index(), function);
                        assert!(
                            frame
                                .module()
                                .exports()
                                .any(|export| export.name() == "allocate-arguments")
                        );
                    } else if native_fault >= 2 {
                        assert!(format!("{error:#}").contains("mixed-sync-provider-fault"));
                    } else {
                        assert!(format!("{error:#}").contains("group-provider-fault-after-start"));
                    }
                    // Never reenter failed Wasm, even for observers. Inspect only native
                    // traces after consuming the Store; no source cleanup or retry.
                    drop(store);
                    let expected = if native_fault == 1 {
                        vec!["start:work", "fault:work", "drop:work"]
                    } else if native_fault == 2 {
                        vec![
                            "start:work",
                            "return:work",
                            "drop:work",
                            "sync:0",
                            "fault:sync",
                        ]
                    } else if native_fault == 3 {
                        vec![
                            "start:work",
                            "return:work",
                            "drop:work",
                            "sync:0",
                            "start:cleanup",
                            "return:cleanup",
                            "drop:cleanup",
                            "sync:1",
                            "fault:sync",
                        ]
                    } else if retired_providers == 1 {
                        vec!["start:work", "return:work", "drop:work"]
                    } else {
                        vec![
                            "start:work",
                            "return:work",
                            "drop:work",
                            "sync:0",
                            "start:cleanup",
                            "return:cleanup",
                            "drop:cleanup",
                        ]
                    };
                    let expected = if native_fault == 4 {
                        vec!["sync:3", "fault:sync"]
                    } else {
                        let mut with_prefix = vec!["sync:3"];
                        with_prefix.extend(expected);
                        with_prefix
                    };
                    assert_eq!(*events.lock().unwrap(), expected);
                } else {
                    assert_eq!(result.unwrap().unwrap().0, Err("typed-errorλ\0𝄞".into()));
                    assert_eq!(
                        *events.lock().unwrap(),
                        [
                            "sync:3",
                            "start:work",
                            "return:work",
                            "drop:work",
                            "sync:0",
                            "start:cleanup",
                            "return:cleanup",
                            "drop:cleanup",
                            "sync:1"
                        ]
                    );
                    store.gc(None).unwrap();
                    if kind == "observed" {
                        let canonical = instance
                            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                            .unwrap();
                        let roots = instance
                            .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                            .unwrap();
                        let driver = instance
                            .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                            .unwrap();
                        assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                        assert_eq!(
                            drive(roots.call_async(&mut store, ())).unwrap().0,
                            128u64 << 32
                        );
                        assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
            }
        }
    }
}
