//! Actual external canonical cancellation/ACK of owner-backed pending borrows.
use super::super::async_owned_event6::{caller_with_template, member};
use super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def cleanup-mode 0) (def cleanup-entered false)
(defn unclaimed-status []
 (if (and (host/native-ready) (or (not (== cleanup-mode 2)) cleanup-entered)) 1 0))
(defn work [ticket mode offset]
 (when (== ticket 1) (set! cleanup-mode mode) (set! cleanup-entered false))
 (future
  (let [value (if (== ticket 1) 18446744073709551615N 9223372036854775819N)
        owner (host/open value) request (host/read-async owner ticket)]
   (try
    (let [answer (await request)]
     (when-not (== answer (host/read owner)) (throw "borrowed body changed physical value"))
     (+ offset ticket))
    (finally
     (suss.async/cancel! request)
     (await (suss.resource/await-borrows owner))
     (when (and (== ticket 1) (> mode 0))
      (set! cleanup-entered true)
      (let [answer (await (host/read-async owner 301))]
       (when-not (== answer (host/read owner)) (throw "borrowed awaited cleanup changed value"))))
     (suss.resource/close! owner))))))
(defn run [ticket mode] (work ticket mode 100))
(defn run-alt [ticket mode] (work ticket mode 200))"#;
const SCOPED: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(def cleanup-mode 0) (def cleanup-entered false)
(defn unclaimed-status []
 (if (and (host/native-ready) (or (not (== cleanup-mode 2)) cleanup-entered)) 1 0))
(defn work [ticket mode offset]
 (when (== ticket 1) (set! cleanup-mode mode) (set! cleanup-entered false))
 (future
   (call-with-task-scope
     (fn []
       (let [value (if (== ticket 1) 18446744073709551615N 9223372036854775819N)
             owner (host/open value)
             request (host/read-async owner ticket)]
         (try
           (let [answer (await request)]
             (when-not (== answer (host/read owner)) (throw "borrowed body changed physical value"))
             (+ offset ticket))
           (finally
             (suss.async/cancel! request)
             (when (and (== ticket 1) (> mode 0))
               (set! cleanup-entered true)
               (let [answer (await (host/read-async owner 301))]
                 (when-not (== answer (host/read owner)) (throw "borrowed cleanup changed value")))))))))))
(defn run [ticket mode] (work ticket mode 100))
(defn run-alt [ticket mode] (work ticket mode 200))"#;

fn compile(program: &str, profile: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let prefix = WIT[..WIT.find("world api").unwrap()]
        .replace(
            "identity:func()->u32;}",
            "identity:func()->u32;read-async:async func(ticket:u32)->u64;}",
        )
        .replace(" relay:async", " native-ready:func()->bool; relay:async");
    let schema = prefix
        + "world api {import storage; export run:async func(ticket:u32,mode:u32)->u32; export run-alt:async func(ticket:u32,mode:u32)->u32; export unclaimed-status:func()->u32;}";
    task_scopes::save_inputs(profile, program, &schema);
    std::fs::write(&source, program).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "unclaimed-status"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("native-ready", "native-ready"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: [
            ("relay", "relay"),
            ("consume", "consume"),
            ("[method]counter.read-async", "read-async"),
        ]
        .into_iter()
        .map(|(p, n)| AsyncImportMapping {
            wit_name: format!("{PROVIDER}#{p}"),
            source: Symbol::namespaced("host", n),
        })
        .collect(),
        ..Default::default()
    };
    let mut resolved = wit_parser::Resolve::default();
    let package = resolved.push_str("api.wit", &schema).unwrap();
    let world = resolved.select_world(&[package], Some("api")).unwrap();
    let mut paths = Vec::new();
    let mut methods = 0;
    for (key, item) in &resolved.worlds[world].imports {
        let wit_parser::WorldItem::Interface { id, .. } = item else {
            panic!("unexpected root import")
        };
        for (name, f) in &resolved.interfaces[*id].functions {
            paths.push(format!("{}#{name}", resolved.name_world_key(key)));
            if matches!(f.kind, wit_parser::FunctionKind::AsyncMethod(_)) {
                methods += 1
            }
        }
    }
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    paths.sort();
    mapped.sort();
    assert_eq!(paths, mapped);
    assert_eq!(methods, 1);
    println!(
        "public-file-aot borrowed-event6 complete-paths={paths:?} compiler-source-sha256={}",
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
fn canonical_borrowed_cancellation_drains_awaited_cleanup_before_ack_and_keeps_sibling_pending() {
    exercise(SOURCE, "async-borrowed-event6")
}

#[test]
fn task_scope_canonical_cancel_drains_loans_before_ack_with_pending_sibling() {
    exercise(SCOPED, "task-scope-event6")
}

fn exercise(program: &str, profile: &str) {
    let template =
        include_bytes!("../fixtures/canonical_borrowed_event6_export_pair.wasm").as_slice();
    let previous = include_bytes!("../fixtures/canonical_owned_event6_export_pair.wasm").as_slice();
    artifact("async-borrowed-event6-template-baseline", &previous);
    assert_eq!(cores(&template), cores(&previous));
    assert_eq!(cores(&template).len(), 2);
    artifact("async-borrowed-event6-template", &template);
    let original = compile(program, profile);
    let observed = async_owned_result_stats::with_scopes(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("{profile}-source-observed-{observe}"), &bytes);
        let composed = caller_with_template(&template, &bytes);
        artifact(&format!("{profile}-caller-observed-{observe}"), &composed);
        let component = Component::new(engine(), &composed).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(imports, ["ack", "cancel-requested", PROVIDER]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = borrowed_linker();
        linker
            .instance(PROVIDER)
            .unwrap()
            .func_wrap("native-ready", |ctx: StoreContextMut<'_, State>, (): ()| {
                let s = ctx.data().trace.lock().unwrap();
                Ok((s.polled.contains(&1)
                    && s.polled.contains(&2)
                    && (s.mode != 2 || s.polled.contains(&301)),))
            })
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
        let mut stats = Vec::new();
        let mut drivers = Vec::new();
        if observe {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
                "task-scope-stats",
            ] {
                let i = member(instance, &mut store, name);
                stats.push(
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, i)
                        .unwrap(),
                )
            }
            for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                let i = member(instance, &mut store, name);
                drivers.push(
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap(),
                )
            }
        }
        let mut completed = 0;
        for distinct in [false, true] {
            for mode in 0..3 {
                *trace.lock().unwrap() = Trace {
                    mode,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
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
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (mode,)));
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
                            if bodies && mode == 2 {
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
                        if phase == 0 && mode > 0 {
                            let mut s = trace.lock().unwrap();
                            s.released.insert(301);
                            for w in s.wakers.drain(..) {
                                w.wake()
                            }
                        }
                    }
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
                        if i == 3 {
                            assert_eq!(n, 0);
                        }
                        if i == 1 {
                            assert!(n >> 32 <= 384)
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
            }
        }
        println!(
            "async-borrowed-event6 observed={observe} cases={completed} modes=3 same-and-distinct=true real-canonical-event6=true awaited-cleanup-before-ACK=true sibling-Pending-at-ACK=true exact-physical-wide-values=true checked-Pending-GC={} checked-return-GC={completed} backing-drops={} IO-drops=16 native-slots<=2",
            2 * completed,
            2 * completed
        );
    }
}
