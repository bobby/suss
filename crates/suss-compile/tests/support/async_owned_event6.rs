//! Actual canonical event6 cancellation, with a native owned-resource provider.
//! The checked resource caller protocol gains one native ordering observation
//! after real subtask.cancel; generated Suss core modules stay unchanged. A synchronous guest status probe establishes Ready, not the
//! weaker fact that a native operation has returned.
use super::*;
use wasmtime::component::{ComponentExportIndex, Instance};

const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def unclaimed (atom nil))
(def cleanup-mode 0) (def cleanup-entered false)
(defn unclaimed-status []
 (if (and (== cleanup-mode 2) (not cleanup-entered)) 0
  (if (nil? @unclaimed) 0 (suss.internal.async/status @unclaimed))))
(defn invoke [ticket mode offset]
 (let [value (if (== ticket 1) 18446744073709551615N 9223372036854775819N)
       request (host/relay (host/open value) ticket)
       blocker (host/consume (host/open (+ 30 ticket)) (+ 100 ticket) false)]
  (if (== ticket 1) (do (reset! unclaimed request) (set! cleanup-mode mode) (set! cleanup-entered false)) nil)
  (future
   (try
    (if (and (== ticket 1) (== mode 2)) (throw "enter cleanup before event6") nil)
    (await blocker)
    (let [returned (await request)]
     (try
      (if (== (host/read returned) value) nil (throw "owned value crossed invocations"))
      (+ offset ticket)
      (finally (suss.resource/close! returned))))
    (finally
     (if (and (== ticket 1) (> mode 0))
      (let [cleanup (host/relay (host/open value) 301)]
       (set! cleanup-entered true)
       (let [returned (await cleanup)]
        (try
         (if (== (host/read returned) value) nil (throw "owned cleanup payload changed"))
         (finally (suss.resource/close! returned))))) nil))))))
(defn run [ticket mode] (invoke ticket mode 100))
(defn run-alt [ticket mode] (invoke ticket mode 200))"#;

fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = WIT[..WIT.find("world api").unwrap()].to_owned()
        + r#"world api {
 import storage;
 export unclaimed-status:func()->u32;
 export run:async func(ticket:u32,mode:u32)->u32;
 export run-alt:async func(ticket:u32,mode:u32)->u32;
}"#;
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "unclaimed-status"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: ["relay", "consume"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{n}"),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    println!(
        "public-file-aot async-owned-event6 compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}

fn top_core_modules(bytes: &[u8]) -> Vec<&[u8]> {
    let mut depth = 0;
    let mut modules = Vec::new();
    for p in wasmparser::Parser::new(0).parse_all(bytes) {
        match p.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    modules.push(
                        &bytes[usize::try_from(unchecked_range.start).unwrap()
                            ..usize::try_from(unchecked_range.end).unwrap()],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    modules
}

fn caller(suss: &[u8]) -> Vec<u8> {
    caller_with_template(
        include_bytes!("../fixtures/canonical_owned_event6_export_pair.wasm"),
        suss,
    )
}

pub(super) fn caller_with_template(template: &[u8], suss: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    assert_eq!(top_core_modules(template).len(), 2);
    // The derived caller adds one native ordering observation after the real
    // cancel intrinsic; generated Suss/runtime/core modules are unchanged.
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut inserted) = (0, 0);
    for p in wasmparser::Parser::new(0).parse_all(template) {
        let p = p.unwrap();
        if depth == 0 {
            if let Some((id, range)) = p.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    result.section(&RawSection { id, data: suss });
                    inserted += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[usize::try_from(range.start).unwrap()
                            ..usize::try_from(range.end).unwrap()],
                    });
                }
            }
        }
        match p {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(inserted, 1);
    let result = result.finish();
    assert_eq!(top_core_modules(&result), top_core_modules(template));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    let (mut depth, mut nested) = (0, Vec::new());
    for p in wasmparser::Parser::new(0).parse_all(&result) {
        match p.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested.push(
                        &result[usize::try_from(unchecked_range.start).unwrap()
                            ..usize::try_from(unchecked_range.end).unwrap()],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(
        nested,
        [suss],
        "exact generated/observed Suss bytes inside actual caller"
    );
    result
}

pub(super) fn member(
    instance: Instance,
    store: &mut Store<State>,
    name: &str,
) -> ComponentExportIndex {
    let view = instance
        .get_export_index(&mut *store, None, "source-view")
        .unwrap();
    instance.get_export_index(store, Some(&view), name).unwrap()
}

#[test]
fn canonical_event6_retires_ready_unclaimed_owners_before_ack_with_pending_sibling() {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, suss) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-owned-event6-source-observed-{observe}"),
            &suss,
        );
        let bytes = caller(&suss);
        artifact(
            &format!("async-owned-event6-caller-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["ack", "cancel-requested", PROVIDER]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = linker();
        let ack_trace = trace.clone();
        linker
            .root()
            .func_wrap("ack", move |_: StoreContextMut<'_, State>, (): ()| {
                let mut s = ack_trace.lock().unwrap();
                s.ack = true;
                let target = s.starts[&1].0;
                if s.live.contains_key(&target) {
                    return Err(wasmtime::Error::msg(format!(
                        "event6 ACK leaked Ready unclaimed owner id={target}; live ids={:?}",
                        s.live.keys().collect::<Vec<_>>()
                    )));
                }
                assert!(!s.live.contains_key(&s.starts[&101].0));
                let mut expected = vec![];
                if s.mode > 0 {
                    let cleanup = s.starts[&301].0;
                    if !s.reads.contains(&cleanup) {
                        return Err(wasmtime::Error::msg("event6 interrupted already-awaited owned cleanup before its payload was read"));
                    }
                    assert!(!s.live.contains_key(&cleanup));
                    expected.push(cleanup);
                }
                expected.push(target);
                assert_eq!(s.canonical_drops, expected);
                assert_eq!(
                    s.live.len(),
                    2,
                    "only sibling owned result and body operation remain live"
                );
                assert!(!s.returned.contains(&2) && !s.returned.contains(&102));
                assert!(!s.io_drops.contains(&2) && !s.io_drops.contains(&102));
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
                    s.cancel_requested = true;
                    if s.mode == 2 {
                        assert!(
                            s.polled.contains(&301),
                            "cleanup must be natively pending before cancellation"
                        );
                        assert!(!s.returned.contains(&301));
                    }
                    for w in s.wakers.drain(..) {
                        w.wake();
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
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let mut stats = Vec::new();
        if observe {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
            ] {
                let index = member(instance, &mut store, name);
                stats.push(
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, index)
                        .unwrap(),
                );
            }
        }
        let mut drivers = Vec::new();
        if observe {
            for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                let index = member(instance, &mut store, name);
                drivers.push(
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, index)
                        .unwrap(),
                );
            }
        }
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
                let execution = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (mode,)));
                    std::future::poll_fn(|cx| {
                        match call.as_mut().poll(cx) {
                            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                            Poll::Ready(Ok(_)) => panic!("caller finished before sibling release"),
                            Poll::Pending => (),
                        }
                        let mut s = trace.lock().unwrap();
                        if [1, 2, 101, 102]
                            .iter()
                            .all(|ticket| s.polled.contains(ticket))
                        {
                            s.released.insert(1);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        if s.cancel_requested && s.polled.contains(&301) {
                            s.released.insert(301);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        if s.ack {
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    if observe {
                        assert_ne!(stats[0].call_concurrent(accessor, ()).await?.0, 0);
                        assert_eq!(
                            stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                            2
                        );
                        let leases = stats[2].call_concurrent(accessor, ()).await?.0;
                        assert_eq!(leases & 0xffff_ffff, 1);
                        assert!(leases >> 32 <= 3);
                        for (i, driver) in drivers.iter().enumerate() {
                            assert_eq!(
                                driver.call_concurrent(accessor, ()).await?.0,
                                u32::from(i == usize::from(distinct))
                            );
                        }
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        assert!(s.ack);
                        s.released.insert(2);
                        s.released.insert(102);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    let answer = call.await?.0;
                    assert_eq!(answer, if distinct { 202 } else { 102 });
                    Ok::<(), wasmtime::Error>(())
                }));
                if let Err(error) = execution.and_then(|result| result) {
                    drop(store);
                    let s = trace.lock().unwrap();
                    eprintln!(
                        "failed-event6-store-consumed-before-rust-trace ack={} starts={:?} returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}",
                        s.ack,
                        s.starts,
                        s.returned,
                        s.canonical_drops,
                        s.backing_drops,
                        s.io_drops,
                        s.live
                    );
                    panic!("owned event6 failed: {error:#}");
                }
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                assert_eq!(s.backing_drops.len(), if mode == 0 { 4 } else { 5 });
                assert_eq!(s.io_drops.len(), if mode == 0 { 4 } else { 5 });
                let mut expected = vec![];
                if mode > 0 {
                    expected.push(s.starts[&301].0);
                }
                expected.extend([s.starts[&1].0, s.starts[&2].0]);
                assert_eq!(s.canonical_drops, expected);
                drop(s);
                if observe {
                    assert_eq!(drive(stats[0].call_async(&mut store, ())).unwrap().0, 0);
                    for (i, f) in stats[1..].iter().enumerate() {
                        let count = drive(f.call_async(&mut store, ())).unwrap().0;
                        assert_eq!(count & 0xffff_ffff, 0);
                        assert!(count >> 32 <= if i == 1 { 3 } else { 256 });
                    }
                }
                for driver in &drivers {
                    assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
                }
                assert!(store.data().peak_rep <= 3);
                println!(
                    "async-owned-event6 observed={observe} distinct={distinct} mode={mode} guest-ready-probe=true actual-cancel-ack=true target-retired-before-ack=true pending-sibling-isolated=true backing-drops={} io-drops={}",
                    if mode == 0 { 4 } else { 5 },
                    if mode == 0 { 4 } else { 5 }
                );
            }
        }
    }
}
