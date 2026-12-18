//! Actual canonical cancellation of incoming borrowed scopes, with caller ownership.
use super::super::super::async_owned_event6::{caller_with_template, member};
use super::*;
const API_EVENT6: &str = r#"package test:incoming-borrow@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;read-async:async func(ticket:u32)->u64;}
 native-ready:func()->bool;
}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:borrow<counter>,ticket:u32,mode:u32)->u32;
 export run-alt:async func(owner:borrow<counter>,ticket:u32,mode:u32)->u32;
 export retained:func(ticket:u32)->result<u64,string>;
 export unclaimed-status:func()->u32;
}"#;
const SOURCE_EVENT6: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def unclaimed (atom nil)) (def cleanup-mode 0) (def cleanup-entered false)
(defn retained [ticket]
 (try (suss.result/ok (host/read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn unclaimed-status []
 (if (== cleanup-mode 3)
  (if (and (host/native-ready) (not (nil? @unclaimed)) (== (suss.internal.async/status @unclaimed) 1))
   (do (host/read (get @held 1)) 1) 0)
  (if (and (host/native-ready) (or (not (== cleanup-mode 2)) cleanup-entered)) 1 0)))
(defn work [owner ticket mode offset]
 (when (== ticket 1) (set! cleanup-mode mode) (set! cleanup-entered false) (reset! unclaimed nil))
 (future
  (swap! held assoc ticket owner)
  (let [value (host/read owner) id (host/identity owner) request (host/read-async owner ticket)]
   (when (and (== ticket 1) (== mode 3)) (reset! unclaimed request))
   (try
    (when (and (== ticket 1) (== mode 3)) (await (suss.async/completion)))
    (let [answer (await request)]
     (when-not (== answer value) (throw "incoming canonical body changed value")) (+ offset ticket))
    (finally
     (suss.async/cancel! request)
     (when (and (== ticket 1) (> mode 0))
      (set! cleanup-entered true)
      (let [answer (await (host/read-async owner 301))]
       (when-not (== answer value) (throw "incoming canonical cleanup changed value"))))
     (when-not (and (== (host/read owner) value) (== (host/identity owner) id))
      (throw "incoming canonical view expired during cleanup")))))))
(defn run [owner ticket mode] (work owner ticket mode 100))
(defn run-alt [owner ticket mode] (work owner ticket mode 200))"#;
fn compile_event6() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE_EVENT6).unwrap();
    std::fs::write(&wit, API_EVENT6).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "retained", "unclaimed-status"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("native-ready", "native-ready"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{STORAGE}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{STORAGE}#[method]counter.read-async"),
            source: Symbol::namespaced("host", "read-async"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API_EVENT6).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        match item {
            wit_parser::WorldItem::Interface { id, .. } => {
                for (name, f) in &resolve.interfaces[*id].functions {
                    imports.push(format!("{}#{name}", resolve.name_world_key(key)));
                    if f.kind.is_async() {
                        assert!(matches!(f.kind, wit_parser::FunctionKind::AsyncMethod(_)));
                    }
                }
            }
            wit_parser::WorldItem::Type { .. } => (),
            _ => panic!("unexpected selected import"),
        }
    }
    imports.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(imports, mapped);
    let mut exports = vec![];
    let mut borrowed_async = 0;
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected export")
        };
        exports.push(resolve.name_world_key(key));
        if f.kind.is_async() {
            assert!(matches!(
                f.kind,
                wit_parser::FunctionKind::AsyncFreestanding
            ));
            assert!(
                matches!(f.params[0].ty,wit_parser::Type::Id(id) if matches!(resolve.types[id].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
            );
            borrowed_async += 1;
        }
    }
    exports.sort();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(exports, mapped);
    assert_eq!(borrowed_async, 2);
    println!(
        "incoming-canonical-event6 complete-imports={imports:?} complete-exports={exports:?} borrowed-async=2 upstream-kind=true"
    );
    println!(
        "public-file-aot incoming-borrow-canonical-event6 compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn cores(bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut depth, mut result) = (0, Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    result.push(
                        bytes[unchecked_range.start as usize..unchecked_range.end as usize]
                            .to_vec(),
                    )
                }
                depth += 1
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    result
}
#[test]
fn canonical_incoming_borrows_expire_after_cleanup_before_ack_and_caller_disposal() {
    let template =
        include_bytes!("../fixtures/canonical_incoming_borrow_event6_export_pair.wasm").as_slice();
    assert_eq!(cores(&template).len(), 2);
    artifact("incoming-borrow-event6-template", &template);
    let original = compile_event6();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-borrow-event6-source-observed-{observe}"),
            &bytes,
        );
        let composed = caller_with_template(&template, &bytes);
        artifact(
            &format!("incoming-borrow-event6-caller-observed-{observe}"),
            &composed,
        );
        let component = Component::new(engine(), &composed).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(
            imports,
            ["ack", "before-dispose", "cancel-requested", STORAGE]
        );
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = linker();
        linker
            .instance(STORAGE)
            .unwrap()
            .func_wrap("native-ready", |ctx: StoreContextMut<'_, State>, (): ()| {
                let s = ctx.data().trace.lock().unwrap();
                Ok((s.polled.contains(&1)
                    && s.polled.contains(&2)
                    && (s.mode != 2 || s.polled.contains(&301)),))
            })
            .unwrap();
        let before_dispose = Arc::new(Mutex::new(false));
        let witness = before_dispose.clone();
        let guard_trace = trace.clone();
        linker
            .root()
            .func_wrap(
                "before-dispose",
                move |_: StoreContextMut<'_, State>, (): ()| {
                    let s = guard_trace.lock().unwrap();
                    wasmtime::ensure!(
                        s.cancel_requested
                            && s.live.len() == 2
                            && s.canonical_drops.is_empty()
                            && s.backing_drops.is_empty(),
                        "callee destroyed caller ownership before caller's explicit drop"
                    );
                    wasmtime::ensure!(
                        s.io_drops.contains(&1) && !s.io_drops.contains(&2),
                        "target loan did not drain before caller ownership disposal"
                    );
                    if s.mode > 0 {
                        wasmtime::ensure!(
                            s.io_drops.contains(&301) && s.returned.contains(&301),
                            "awaited target cleanup not drained before caller ownership disposal"
                        );
                    }
                    let mut count = witness.lock().unwrap();
                    wasmtime::ensure!(!*count, "duplicate before-dispose witness");
                    *count = true;
                    Ok(())
                },
            )
            .unwrap();
        let ack_trace = trace.clone();
        linker
            .root()
            .func_wrap("ack", move |_: StoreContextMut<'_, State>, (): ()| {
                let mut s = ack_trace.lock().unwrap();
                let target = s.starts[&1].0;
                let sibling = s.starts[&2].0;
                wasmtime::ensure!(
                    s.cancel_requested,
                    "ACK must follow actual canonical cancellation request"
                );
                wasmtime::ensure!(
                    !s.live.contains_key(&target),
                    "ACK retained target owner after borrowed cleanup"
                );
                wasmtime::ensure!(
                    s.live.len() == 1 && s.live.contains_key(&sibling),
                    "ACK must preserve only the unrelated sibling owner"
                );
                wasmtime::ensure!(
                    s.io_drops.contains(&1) && !s.io_drops.contains(&2) && !s.returned.contains(&2),
                    "ACK must retire target I/O and keep sibling Pending"
                );
                wasmtime::ensure!(
                    s.backing_drops == [target] && s.canonical_drops == [target],
                    "target disposal must occur once before ACK"
                );
                if s.mode > 0 {
                    wasmtime::ensure!(
                        s.returned.contains(&301)
                            && s.io_drops.contains(&301)
                            && s.reads.contains(&target),
                        "awaited cleanup must finish before ACK"
                    );
                    wasmtime::ensure!(
                        s.starts[&301] == s.starts[&1],
                        "cleanup must borrow the same physical target owner"
                    )
                }
                s.ack = true;
                Ok(())
            })
            .unwrap();
        let request_trace = trace.clone();
        linker
            .root()
            .func_wrap(
                "cancel-requested",
                move |_: StoreContextMut<'_, State>, (): ()| {
                    let mut s = request_trace.lock().unwrap();
                    wasmtime::ensure!(
                        s.polled.contains(&1) && s.polled.contains(&2),
                        "both actual body I/Os must be Pending before cancellation"
                    );
                    if s.mode == 2 {
                        wasmtime::ensure!(
                            s.polled.contains(&301) && !s.returned.contains(&301),
                            "mode2 cleanup must already be Pending at cancellation"
                        )
                    }
                    if s.mode==3 {wasmtime::ensure!(s.returned.contains(&1)&&s.io_drops.contains(&1)&&s.live.len()==2,"Ready/unclaimed target was not actually ready with live caller ownership");}
                    s.cancel_requested = true;
                    for w in s.wakers.drain(..) {
                        w.wake()
                    }
                    Ok(())
                },
            )
            .unwrap();
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                next: 1,
                peak_rep: 0,
            },
        );
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy{($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);eprintln!("failed-borrow-event6-store-consumed mode={} requested={} ack={} starts={:?} returned={:?} reads={:?} backing={:?} io={:?} live={:?}",s.mode,s.cancel_requested,s.ack,s.starts,s.returned,s.reads,s.backing_drops,s.io_drops,s.live);panic!("borrow event6 failed after entire Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(linker.instantiate_async(&mut store, &component)));
        let retained_index = member(instance, &mut store, "retained");
        let retained = instance
            .get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, retained_index)
            .unwrap();
        let mut stats = Vec::new();
        let mut drivers = Vec::new();
        if observe {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
            ] {
                let i = member(instance, &mut store, name);
                stats.push(
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, i)
                        .unwrap(),
                )
            }
            for name in super::super::driver_exports(&bytes) {
                let i = member(instance, &mut store, &name);
                drivers.push(
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap(),
                )
            }
        }
        let mut completed = 0;
        let mut ready_cases = 0;
        for distinct in [false, true] {
            for mode in 0..4 {
                *trace.lock().unwrap() = Trace {
                    mode,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                *before_dispose.lock().unwrap() = false;
                let a = healthy!(fresh(&mut store.as_context_mut(), u64::MAX));
                let b = healthy!(fresh(&mut store.as_context_mut(), 9223372036854775819));
                let expected = [&a, &b].map(|h| {
                    let o = store.data().table.get(h).unwrap();
                    (o.id, o.value, (&**o as *const Counter) as usize)
                });

                let run = instance
                    .get_typed_func::<(Resource<HostCounter>, Resource<HostCounter>, u32), (u32,)>(
                        &mut store,
                        if distinct {
                            "cancel-different"
                        } else {
                            "cancel-same"
                        },
                    )
                    .unwrap();
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (a, b, mode)));
                    for phase in 0..2 {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(20);
                        std::future::poll_fn(|cx| {
                            if std::time::Instant::now() >= deadline {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "borrow event6 progress deadline",
                                )));
                            }
                            match call.as_mut().poll(cx) {
                                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                                Poll::Ready(Ok(_)) => {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "caller returned before sibling release",
                                    )));
                                }
                                Poll::Pending => (),
                            }
                            let mut s = trace.lock().unwrap();
                            let bodies = s.polled.contains(&1) && s.polled.contains(&2);
                            if bodies && (mode == 2 || mode == 3) {
                                s.released.insert(1);
                            }
                            let ready = if phase == 0 {
                                s.cancel_requested && (mode == 0 || s.polled.contains(&301))
                            } else {
                                s.ack
                            };
                            if ready {
                                if phase == 0 && mode > 0 {
                                    if s.ack || s.returned.contains(&301) {
                                        return Poll::Ready(Err(wasmtime::Error::msg(
                                            "cleanup must remain Pending before native release",
                                        )));
                                    }
                                };
                                Poll::Ready(Ok(()))
                            } else {
                                s.wakers.push(cx.waker().clone());
                                if bodies {
                                    for w in s.wakers.drain(..) {
                                        w.wake()
                                    }
                                }
                                Poll::Pending
                            }
                        })
                        .await?;
                        accessor.with(|mut a| a.as_context_mut().gc(None))?;
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (2,)).await?.0
                                == Ok(9223372036854775819),
                            "canonical cancellation expired unrelated incoming sibling"
                        );
                        if phase == 0 && mode > 0 {
                            wasmtime::ensure!(
                                retained.call_concurrent(accessor, (1,)).await?.0 == Ok(u64::MAX),
                                "incoming target expired while canonical cleanup was Pending"
                            );
                        }
                        if phase == 0 && mode > 0 {
                            let mut s = trace.lock().unwrap();
                            s.released.insert(301);
                            for w in s.wakers.drain(..) {
                                w.wake()
                            }
                        }
                    }
                    let reads = trace.lock().unwrap().reads.len();
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (1,)).await?.0 == Err("expired".into()),
                        "incoming target view survived canonical ACK/caller disposal"
                    );
                    wasmtime::ensure!(
                        trace.lock().unwrap().reads.len() == reads,
                        "expired canonical target entered native provider"
                    );
                    wasmtime::ensure!(
                        *before_dispose.lock().unwrap(),
                        "caller did not witness live backing before explicit drop"
                    );
                    if observe {
                        wasmtime::ensure!(
                            stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1,
                            "only sibling imported borrow journal should remain after ACK"
                        );
                        wasmtime::ensure!(
                            stats[2].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 0,
                            "no owned async result leases in this borrowed scalar profile"
                        );
                        for (i, f) in drivers.iter().enumerate() {
                            wasmtime::ensure!(
                                f.call_concurrent(accessor, ()).await?.0
                                    == u32::from(i == usize::from(distinct)),
                                "only sibling export driver stays Pending"
                            )
                        }
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(2);
                        for w in s.wakers.drain(..) {
                            w.wake()
                        }
                    }
                    let answer = call.await?.0;
                    wasmtime::ensure!(
                        answer == if distinct { 202 } else { 102 },
                        "exact sibling result must survive cancellation"
                    );
                    Ok::<_, wasmtime::Error>(())
                }))
                .and_then(|r| r);
                healthy!(result);
                healthy!(store.gc(None));
                {
                    let s = trace.lock().unwrap();
                    let a = s.starts[&1];
                    assert_eq!([s.starts[&1], s.starts[&2]], expected);
                    let b = s.starts[&2];
                    assert_eq!(a.1, u64::MAX);
                    assert_eq!(b.1, 9223372036854775819);
                    assert_ne!(a.0, b.0);
                    assert_ne!(a.2, b.2);
                    assert_eq!(s.backing_drops, [a.0, b.0]);
                    assert_eq!(s.canonical_drops, s.backing_drops);
                    assert!(s.live.is_empty());
                    assert_eq!(s.io_drops.len(), if mode == 0 { 2 } else { 3 })
                }
                assert!(store.data().table.is_empty());
                assert!(store.data().peak_rep <= 1);
                if observe {
                    for (i, f) in stats.iter().enumerate() {
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        if i == 1 {
                            assert_eq!(n >> 32, 64)
                        }
                        if i == 2 {
                            assert!(n >> 32 <= 1)
                        }
                    }
                    for f in &drivers {
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0)
                    }
                }
                completed += 1;
                if mode == 3 {
                    ready_cases += 1;
                }
            }
        }
        println!(
            "incoming-borrow-event6 observed={observe} cases={completed} modes=4 Ready-unclaimed-cases={ready_cases} actual-Source-Ready-status=true same-and-distinct=true real-canonical-event6=true awaited-cleanup-before-ACK=true sibling-Pending-at-ACK=true exact-physical-wide-values=true caller-owns-backing=true before-caller-dispose-live=true target-expired-before-native=true checked-Pending-GC={} checked-return-GC={completed} backing-drops={} IO-drops=22 native-slots<=2",
            2 * completed,
            2 * completed
        );
    }
}
