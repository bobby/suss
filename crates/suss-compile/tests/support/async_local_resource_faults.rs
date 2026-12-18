//! Source-defined resource calls under real Native/VM failure.
//! Original Suss fixture, MIT OR Apache-2.0. Prepared only; not runtime evidence.
use super::*;
#[path = "async_owned_fault_injection.rs"]
mod injection;
const API: &str = r#"package test:local-faults@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;
  run:async func(ticket:u32,caught:bool,cleanup:bool)->tuple<u64,string>;
  run-alt:async func(ticket:u32,caught:bool,cleanup:bool)->tuple<u64,string>;}
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);
 import wait:async func(ticket:u32)->tuple<u64,string>;export api:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn run [owner ticket caught cleanup]
 (future
  (let [before (suss.resource/state owner)]
   (try
    (host/read-probe ticket)
    (when caught (throw :healthy-source-control))
    (let [reply (await (host/wait ticket))]
     (when-not (and (== (nth reply 0) (:value before)) (= (nth reply 1) "local λ\u0000🦀"))
      (throw "local fault payload changed"))
     reply)
    (catch :default error (host/read-probe 999) (list (:value before) "local λ\u0000🦀"))
    (finally
     (when-not (identical? before (suss.resource/state owner)) (throw "local fault state identity changed"))
     (host/read-probe 777)
     (when cleanup (suss.resource/close! (make 456))))))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [("dropped", "dropped"), ("read-probe", "read-probe")]
            .into_iter()
            .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("[method]counter.run", "run"),
            ("[method]counter.run-alt", "run"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("api#{p}"), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    assert!(
        resolve.worlds[world]
            .imports
            .values()
            .all(|i| matches!(i, wit_parser::WorldItem::Function(_)))
    );
    let wit_parser::WorldItem::Interface { id, .. } =
        resolve.worlds[world].exports.values().next().unwrap()
    else {
        panic!("missing local interface")
    };
    let interface = &resolve.interfaces[*id];
    let resource = interface.types["counter"];
    assert_eq!(
        resolve.types[resource].owner,
        wit_parser::TypeOwner::Interface(*id)
    );
    for name in ["[method]counter.run", "[method]counter.run-alt"] {
        assert!(
            matches!(interface.functions[name].kind,wit_parser::FunctionKind::AsyncMethod(r)if r==resource)
        );
        assert_eq!(interface.functions[name].params[0].name, "self");
    }
    let mut actual = interface
        .functions
        .keys()
        .map(|n| format!("api#{n}"))
        .collect::<Vec<_>>();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    actual.sort();
    mapped.sort();
    assert_eq!(actual, mapped);
    println!(
        "public-file-aot local-faults complete-exports=4 no-imported-provider=true compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(PROGRAM),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn fault_linker(mode: &'static str) -> Linker<Shared> {
    let mut linker = Linker::<Shared>::new(engine());
    linker
        .root()
        .func_wrap(
            "read-probe",
            |cx: StoreContextMut<'_, Shared>, (value,): (u64,)| {
                cx.data().lock().unwrap().reads.push(value);
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "dropped",
            move |mut cx: StoreContextMut<'_, Shared>, (value,): (u64,)| {
                cx.data().lock().unwrap().destructors.push(value);
                wasmtime::ensure!(
                    mode != "native-cleanup" || value != 456,
                    "local-native-cleanup-fault"
                );
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap_concurrent("wait", move |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut a| {
                let mut cx = a.as_context_mut();
                (cx.data().clone(), cx.gc(None))
            });
            assert!(trace.lock().unwrap().started.insert(ticket));
            let io = Io {
                ticket,
                trace: trace.clone(),
            };
            Box::pin(async move {
                gc?;
                std::future::poll_fn(|cx| {
                    let mut s = trace.lock().unwrap();
                    s.polled.insert(ticket);
                    if s.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                wasmtime::ensure!(
                    mode != "native-operation" || ticket != 10,
                    "local-native-operation-fault"
                );
                trace.lock().unwrap().returned.push(ticket);
                drop(io);
                Ok(((
                    if ticket == 10 {
                        u64::MAX
                    } else {
                        (1u64 << 63) + 7
                    },
                    "local λ\0🦀".to_owned(),
                ),))
            })
        })
        .unwrap();
    linker
}
fn fault_driver_exports(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(exports) if depth == 0 => {
                for e in exports {
                    let e = e.unwrap();
                    if e.name.name.starts_with("async-retirement-stats") {
                        names.push(e.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert_eq!(names.len(), 2);
    names
}
#[test]
fn local_native_and_vm_faults_consume_entire_store_before_native_only_trace() {
    let production = compile();
    artifact("local-fault-production", &production);
    // A language catch is observed in a healthy Store; faults below must bypass it.
    for observe in [false, true] {
        let bytes = if observe {
            local_resource_stats::instrument(&async_owned_result_stats::instrument(
                &async_ownership_stats::instrument(&canonical_stats::instrument(&production)),
            ))
        } else {
            production.clone()
        };
        artifact(&format!("local-fault-healthy-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        for caught in [false, true] {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(engine(), trace.clone());
            store.set_fuel(100_000_000).unwrap();
            macro_rules! healthy {
                ($r:expr) => {
                    match $r {
                        Ok(v) => v,
                        Err(e) => {
                            drop(store);
                            panic!("local healthy Store consumed: {e:#}")
                        }
                    }
                };
            }
            let instance = healthy!(drive(
                fault_linker("healthy").instantiate_async(&mut store, &component)
            ));
            let api = instance.get_export_index(&mut store, None, "api").unwrap();
            let make_i = instance
                .get_export_index(&mut store, Some(&api), "[constructor]counter")
                .unwrap();
            let run_i = instance
                .get_export_index(&mut store, Some(&api), "[method]counter.run")
                .unwrap();
            let read_i = instance
                .get_export_index(&mut store, Some(&api), "[method]counter.read")
                .unwrap();
            let make =
                healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, make_i));
            let run = healthy!(
                instance.get_typed_func::<(ResourceAny, u32, bool, bool), ((u64, String),)>(
                    &mut store, run_i
                )
            );
            let read =
                healthy!(instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, read_i));
            let owner = healthy!(drive(make.call_async(&mut store, (u64::MAX,)))).0;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (owner, 10, caught, false)));
                if !caught {
                    std::future::poll_fn(|cx| {
                        pending(call.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&10) {
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    release(&trace, 10);
                }
                call.await
            }))
            .and_then(|v| v);
            assert_eq!(healthy!(result).0, (u64::MAX, "local λ\0🦀".into()));
            assert_eq!(
                healthy!(drive(read.call_async(&mut store, (owner,)))).0,
                u64::MAX
            );
            healthy!(drive(owner.resource_drop_async(&mut store)));
            healthy!(store.gc(None));
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.destructors, [u64::MAX]);
                assert_eq!(
                    s.reads,
                    if caught {
                        vec![10, 999, 777]
                    } else {
                        vec![10, 777]
                    }
                );
                assert_eq!(s.io_drops, if caught { vec![] } else { vec![10] });
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                ] {
                    let f = healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, name));
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                let f =
                    healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats"));
                let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                assert_eq!(n >> 32, 0);
                assert!(n & 0xffff_ffff <= 1);
                for name in fault_driver_exports(&bytes) {
                    let f = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, &name));
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            println!(
                "local-fault-healthy observed={observe} caught={caught} Source-catch-observable=true actual-caller-Source-destructors=1 backing-live=0"
            );
        }
    }
    for mode in [
        "native-operation",
        "native-cleanup",
        "export-write",
        "import-read",
        "returned-free",
    ] {
        let (original, target) = match mode {
            "export-write" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "return-result", 2, 2);
                (b, Some(f))
            }
            "import-read" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "read-result", 1, 2);
                (b, Some(f))
            }
            "returned-free" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "return-result", 5, 2);
                (b, Some(f))
            }
            _ => (production.clone(), None),
        };
        if let Some(function) = target {
            println!(
                "local-fault-injection mode={mode} codec=0 function={function} one-inserted-unreachable=true all-original-instructions-retained=true"
            );
        }
        let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
            &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(&format!("local-fault-{mode}-observed-{observe}"), &bytes);
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(engine(), trace.clone());
            store.set_fuel(100_000_000).unwrap();
            macro_rules! setup {
                ($r:expr) => {
                    match $r {
                        Ok(v) => v,
                        Err(e) => {
                            drop(store);
                            panic!("local fault setup Store consumed: {e:#}")
                        }
                    }
                };
            }
            let instance = setup!(drive(
                fault_linker(mode).instantiate_async(&mut store, &component)
            ));
            let api = instance.get_export_index(&mut store, None, "api").unwrap();
            let make_i = instance
                .get_export_index(&mut store, Some(&api), "[constructor]counter")
                .unwrap();
            let make =
                setup!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, make_i));
            let mut functions = vec![];
            for name in ["[method]counter.run", "[method]counter.run-alt"] {
                let i = instance
                    .get_export_index(&mut store, Some(&api), name)
                    .unwrap();
                functions.push(setup!(
                    instance.get_typed_func::<(ResourceAny, u32, bool, bool), ((u64, String),)>(
                        &mut store, i
                    )
                ));
            }
            let owners = [
                setup!(drive(make.call_async(&mut store, (u64::MAX,)))).0,
                setup!(drive(make.call_async(&mut store, ((1u64 << 63) + 7,)))).0,
            ];
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a =
                    pin!(functions[0].call_concurrent(
                        accessor,
                        (owners[0], 10, false, mode == "native-cleanup")
                    ));
                let mut b =
                    pin!(functions[1].call_concurrent(accessor, (owners[1], 20, false, false)));
                std::future::poll_fn(|cx| {
                    pending(b.as_mut(), cx)?;
                    pending(a.as_mut(), cx)?;
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        if !s.destructors.is_empty() {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "local caller backing disposed before failure",
                            )));
                        }
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                release(&trace, 10);
                a.await?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|v| v);
            // No guest diagnostics, recovery, GC, resource drop or replay follows failure.
            drop(store);
            let error = result.expect_err("local fault did not consume Store");
            let message = format!("{error:#}");
            let s = trace.lock().unwrap();
            let mut io = s.io_drops.clone();
            io.sort();
            assert_eq!(io, [10, 20]);
            assert_eq!(s.started, [10, 20].into_iter().collect());
            assert_eq!(s.released, [10].into_iter().collect());
            assert!(!s.reads.contains(&999));
            let entries = s
                .reads
                .iter()
                .copied()
                .filter(|v| *v != 777)
                .collect::<BTreeSet<_>>();
            assert_eq!(entries, [10, 20].into_iter().collect());
            assert_eq!(s.reads.iter().filter(|v| **v == 10).count(), 1);
            assert_eq!(s.reads.iter().filter(|v| **v == 20).count(), 1);
            if mode == "native-operation" {
                assert!(message.contains("local-native-operation-fault"));
                assert!(s.returned.is_empty());
                assert!(!s.reads.contains(&777));
            } else {
                assert_eq!(s.returned, [10]);
                if mode == "native-cleanup" {
                    assert!(message.contains("local-native-cleanup-fault"));
                } else {
                    assert!(message.contains("unreachable"));
                }
            }
            assert_eq!(
                s.destructors,
                if mode == "native-cleanup" {
                    vec![456]
                } else {
                    vec![]
                }
            );
            println!(
                "local-failed-Store-consumed mode={mode} observed={observe} actual-native-entries={:?} Source-destructor-attempts={:?} returned={:?} IO-drops={:?} sibling-never-released=true no-Source-recovery=true physical-heap-not-measured=true error={message}",
                s.reads, s.destructors, s.returned, s.io_drops
            );
        }
    }
}
