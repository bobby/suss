//! Real canonical cancellation of Source-defined resources through their interface.
//! Original fixture derived from async_borrowed_export_event6, MIT OR Apache-2.0.
use super::*;
const API: &str = r#"package test:local-canonical-cancel@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;run:async func(ticket:u32,mode:u32)->u32;run-alt:async func(ticket:u32,mode:u32)->u32;}
 retained:func(ticket:u32)->result<u64,string>;
 expired:func(ticket:u32)->bool;
 unclaimed-status:func()->u32;
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);import native-ready:func()->bool;import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def unclaimed (atom nil)) (def cleanup-mode 0) (def cleanup-entered false)
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (let [value (:value (suss.resource/state owner))] (host/read-probe value) value))
(defn retained [ticket] (try (suss.result/ok (read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn expired [ticket] (try (read (get @held ticket)) false (catch :default error true)))
(defn unclaimed-status []
 (if (== cleanup-mode 3)
  (if (and (host/native-ready) (not (nil? @unclaimed)) (== (suss.internal.async/status @unclaimed) 1))
   (do (read (get @held 1)) 1) 0)
  (if (and (host/native-ready) (or (not (== cleanup-mode 2)) cleanup-entered)) 1 0)))
(defn work [owner ticket mode offset]
 (when (== ticket 1) (set! cleanup-mode mode) (set! cleanup-entered false) (reset! unclaimed nil))
 (future
  (swap! held assoc ticket owner)
  (let [before (suss.resource/state owner) request (host/wait ticket)]
   (when (and (== ticket 1) (== mode 3)) (reset! unclaimed request))
   (try
    (when (and (== ticket 1) (== mode 3)) (await (suss.async/completion)))
    (await request)
    (+ offset ticket)
    (finally
     (suss.async/cancel! request)
     (when (and (== ticket 1) (> mode 0))
      (set! cleanup-entered true)
      (await (host/wait 301)))
     (when-not (identical? before (suss.resource/state owner)) (throw "canonical local state identity changed")))))))
(defn run [owner ticket mode] (work owner ticket mode 100))
(defn run-alt [owner ticket mode] (work owner ticket mode 200))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [
            ("dropped", "dropped"),
            ("read-probe", "read-probe"),
            ("native-ready", "native-ready"),
        ]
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
            ("[method]counter.run-alt", "run-alt"),
            ("retained", "retained"),
            ("expired", "expired"),
            ("unclaimed-status", "unclaimed-status"),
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
            .all(|item| matches!(item, wit_parser::WorldItem::Function(_)))
    );
    let wit_parser::WorldItem::Interface { id, .. } =
        resolve.worlds[world].exports.values().next().unwrap()
    else {
        panic!("local canonical interface missing")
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
        "public-file-aot local-canonical-event6 local-defining-interface=true upstream-methods=true complete-exports=7 compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(PROGRAM),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn core_modules(bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut depth, mut modules) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    modules.push(
                        bytes[unchecked_range.start as usize..unchecked_range.end as usize]
                            .to_vec(),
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
fn with_source(template: &[u8], source: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    assert_eq!(core_modules(template).len(), 2);
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut replaced) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    result.section(&RawSection { id, data: source });
                    replaced += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(replaced, 1);
    let result = result.finish();
    assert_eq!(core_modules(&result), core_modules(template));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&result) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested.push(
                        &result[unchecked_range.start as usize..unchecked_range.end as usize],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, [source]);
    println!(
        "local-canonical-composition exact-Source=true exact-caller-core-modules=2 original-noncomponent-sections-preserved=true"
    );
    result
}
#[derive(Default)]
struct Control {
    mode: u32,
    requested: bool,
    ack: bool,
    before_dispose: bool,
}
fn event_linker(control: Arc<Mutex<Control>>) -> Linker<Shared> {
    let mut linker = linker();
    let state = control.clone();
    linker
        .root()
        .func_wrap(
            "native-ready",
            move |cx: StoreContextMut<'_, Shared>, (): ()| {
                let native = cx.data().lock().unwrap();
                let mode = state.lock().unwrap().mode;
                Ok((native.polled.contains(&1)
                    && native.polled.contains(&2)
                    && (mode != 2 || native.polled.contains(&301)),))
            },
        )
        .unwrap();
    let state = control.clone();
    linker
        .root()
        .func_wrap(
            "cancel-requested",
            move |cx: StoreContextMut<'_, Shared>, (): ()| {
                let native = cx.data().lock().unwrap();
                let mut state = state.lock().unwrap();
                wasmtime::ensure!(
                    native.polled.contains(&1) && native.polled.contains(&2),
                    "canonical cancel did not follow actual Pending bodies"
                );
                if state.mode == 2 {
                    wasmtime::ensure!(
                        native.polled.contains(&301) && !native.returned.contains(&301),
                        "cleanup was not actually Pending before event6"
                    );
                }
                if state.mode == 3 {
                    wasmtime::ensure!(
                        native.returned.contains(&1) && native.io_drops.contains(&1),
                        "Ready/unclaimed Source request was not ready"
                    );
                }
                wasmtime::ensure!(
                    !state.requested && !state.ack,
                    "duplicate canonical cancel witness"
                );
                state.requested = true;
                Ok(())
            },
        )
        .unwrap();
    let state = control.clone();
    linker
        .root()
        .func_wrap(
            "before-dispose",
            move |cx: StoreContextMut<'_, Shared>, (target, sibling): (u64, u64)| {
                let native = cx.data().lock().unwrap();
                let mut state = state.lock().unwrap();
                wasmtime::ensure!(
                    state.requested && !state.ack && native.destructors.is_empty(),
                    "callee destroyed caller before canonical caller drop"
                );
                wasmtime::ensure!(
                    target == u64::MAX && sibling == 9223372036854775819,
                    "caller owner data did not survive incoming scope expiry"
                );
                wasmtime::ensure!(
                    native.io_drops.contains(&1) && !native.io_drops.contains(&2),
                    "target operation did not drain before caller drop"
                );
                if state.mode > 0 {
                    wasmtime::ensure!(
                        native.returned.contains(&301) && native.io_drops.contains(&301),
                        "cleanup did not drain before caller drop"
                    );
                }
                state.before_dispose = true;
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap("ack", move |cx: StoreContextMut<'_, Shared>, (): ()| {
            let native = cx.data().lock().unwrap();
            let mut state = control.lock().unwrap();
            wasmtime::ensure!(
                state.requested && state.before_dispose && !state.ack,
                "ACK preceded cancellation or disposal witness"
            );
            wasmtime::ensure!(
                native.destructors == [u64::MAX],
                "target caller Source destructor not exactly once before ACK"
            );
            wasmtime::ensure!(
                native.io_drops.contains(&1)
                    && !native.io_drops.contains(&2)
                    && !native.returned.contains(&2),
                "ACK retired sibling or retained target I/O"
            );
            state.ack = true;
            Ok(())
        })
        .unwrap();
    linker
}
fn driver_names(bytes: &[u8]) -> Vec<String> {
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
fn real_canonical_cancel_expires_local_views_before_caller_drop_and_ack() {
    let template =
        include_bytes!("../fixtures/canonical_local_resource_event6_export_pair.wasm").as_slice();
    artifact("local-canonical-event6-template", template);
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("local-canonical-source-observed-{observe}"),
            &source,
        );
        let bytes = with_source(template, &source);
        artifact(
            &format!("local-canonical-caller-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let control = Arc::new(Mutex::new(Control::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($v:expr)=>{match $v{Ok(v)=>v,Err(e)=>{drop(store);let native=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);let protocol=control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);panic!("canonical local whole Store consumed: {e:#};mode={} requested={} ACK={} before-dispose={} native={native:?}",protocol.mode,protocol.requested,protocol.ack,protocol.before_dispose)}}};}
        let instance = healthy!(drive(
            event_linker(control.clone()).instantiate_async(&mut store, &component)
        ));
        let view = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let api = instance
            .get_export_index(&mut store, Some(&view), "api")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "[constructor]counter")
            .unwrap();
        let make = healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "retained")
            .unwrap();
        let retained =
            healthy!(instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, index));
        let mut stats = vec![];
        let mut drivers = vec![];
        if observe {
            for (name, bound) in [
                ("canonical-stats", 0),
                ("async-ownership-stats", 64),
                ("owned-result-stats", 2),
                ("resource-stats", 2),
            ] {
                let index = instance
                    .get_export_index(&mut store, Some(&view), name)
                    .unwrap();
                stats.push((
                    name,
                    bound,
                    healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, index)),
                ));
            }
            for name in driver_names(&source) {
                let index = instance
                    .get_export_index(&mut store, Some(&view), &name)
                    .unwrap();
                drivers.push(healthy!(
                    instance.get_typed_func::<(), (u32,)>(&mut store, index)
                ));
            }
        }
        let mut completed = 0;
        for distinct in [false, true] {
            for mode in 0..4u32 {
                *trace.lock().unwrap() = Trace::default();
                *control.lock().unwrap() = Control {
                    mode,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let a = healthy!(drive(make.call_async(&mut store, (u64::MAX,)))).0;
                let b = healthy!(drive(make.call_async(&mut store, (9223372036854775819,)))).0;
                assert!(a.owned() && b.owned());
                assert_eq!(a.ty(), b.ty());
                let run = healthy!(
                    instance.get_typed_func::<(ResourceAny, ResourceAny, u32), (u32,)>(
                        &mut store,
                        if distinct {
                            "cancel-different"
                        } else {
                            "cancel-same"
                        }
                    )
                );
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (a, b, mode)));
                    for phase in 0..2 {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(20);
                        std::future::poll_fn(|cx| {
                            if std::time::Instant::now() >= deadline {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "local canonical progress deadline",
                                )));
                            }
                            match call.as_mut().poll(cx) {
                                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                                Poll::Ready(Ok(_)) => {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "local canonical caller returned before sibling release",
                                    )));
                                }
                                Poll::Pending => (),
                            }
                            let mut native = trace.lock().unwrap();
                            let state = control.lock().unwrap();
                            let bodies = native.polled.contains(&1) && native.polled.contains(&2);
                            if bodies && (mode == 2 || mode == 3) {
                                native.released.insert(1);
                            }
                            let ready = if phase == 0 {
                                state.requested && (mode == 0 || native.polled.contains(&301))
                            } else {
                                state.ack
                            };
                            if ready {
                                if phase == 0
                                    && mode > 0
                                    && (state.ack || native.returned.contains(&301))
                                {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "canonical cleanup was not Pending before external release",
                                    )));
                                }
                                Poll::Ready(Ok(()))
                            } else {
                                native.wakers.push(cx.waker().clone());
                                if bodies {
                                    for wake in native.wakers.drain(..) {
                                        wake.wake();
                                    }
                                }
                                Poll::Pending
                            }
                        })
                        .await?;
                        accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (2,)).await?.0
                                == Ok(9223372036854775819),
                            "canonical cancellation expired local sibling"
                        );
                        if phase == 0 && mode > 0 {
                            wasmtime::ensure!(
                                retained.call_concurrent(accessor, (1,)).await?.0 == Ok(u64::MAX),
                                "target local view expired inside canonical awaited cleanup"
                            );
                            release(&trace, 301);
                        }
                    }
                    let reads = trace.lock().unwrap().reads.len();
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (1,)).await?.0 == Err("expired".into()),
                        "canonical target remained live after ACK"
                    );
                    wasmtime::ensure!(
                        trace.lock().unwrap().reads.len() == reads,
                        "expired canonical target entered Native probe"
                    );
                    {
                        let state = control.lock().unwrap();
                        wasmtime::ensure!(
                            state.before_dispose && state.ack,
                            "missing local canonical disposal/ACK witnesses"
                        );
                    }
                    if observe {
                        for (name, _, f) in &stats {
                            let value = f.call_concurrent(accessor, ()).await?.0;
                            if *name == "resource-stats" {
                                wasmtime::ensure!(
                                    value >> 32 == 1 && value & 0xffff_ffff <= 2,
                                    "canonical ACK did not preserve one local backing"
                                );
                            }
                            if *name == "async-ownership-stats" {
                                wasmtime::ensure!(
                                    value & 0xffff_ffff == 1,
                                    "only sibling operation should remain after ACK"
                                );
                            }
                        }
                        for (i, f) in drivers.iter().enumerate() {
                            wasmtime::ensure!(
                                f.call_concurrent(accessor, ()).await?.0
                                    == u32::from(i == usize::from(distinct)),
                                "only sibling export driver should remain after ACK"
                            );
                        }
                    }
                    release(&trace, 2);
                    let result = call.await?.0;
                    wasmtime::ensure!(
                        result == if distinct { 202 } else { 102 },
                        "canonical sibling result changed"
                    );
                    Ok(())
                }))
                .and_then(|v| v);
                healthy!(result);
                healthy!(store.gc(None));
                {
                    let native = trace.lock().unwrap();
                    assert_eq!(native.destructors, [u64::MAX, 9223372036854775819]);
                    assert_eq!(native.io_drops.len(), if mode == 0 { 2 } else { 3 });
                    assert_eq!(native.started.len(), if mode == 0 { 2 } else { 3 });
                    let mut returned = vec![];
                    if mode == 2 || mode == 3 {
                        returned.push(1);
                    }
                    if mode > 0 {
                        returned.push(301);
                    }
                    returned.push(2);
                    assert_eq!(native.returned, returned);
                }
                for (name, bound, f) in &stats {
                    let value = healthy!(drive(f.call_async(&mut store, ()))).0;
                    if *name == "resource-stats" {
                        assert_eq!(value >> 32, 0);
                        assert!(value & 0xffff_ffff <= *bound);
                    } else {
                        assert_eq!(value & 0xffff_ffff, 0);
                        assert!(value >> 32 <= *bound);
                    }
                }
                for f in &drivers {
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
                completed += 1;
                println!(
                    "local-canonical-event6 observed={observe} distinct={distinct} mode={mode} exact-caller-owner-values=true Source-state-identity=true caller-canonical-destructors=2 callee-disposals=0 target-saved-view-expired-before-Native-probe=true target-Caller-drop-before-ACK=true sibling-Pending-at-ACK=true pool-live=0 slots<=2"
                );
            }
        }
        println!(
            "local-canonical-event6 observed={observe} cases={completed} modes=4 Source-Ready-unclaimed=2 actual-canonical-cancel=true awaited-cleanup-before-ACK=true caller-Source-destructors={} NativeIO=22 checked-Pending-GC={} checked-return-GC={completed} drivers={} live=0",
            2 * completed,
            2 * completed,
            drivers.len()
        );
    }
}
