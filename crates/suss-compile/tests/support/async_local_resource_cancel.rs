//! Source cancellation retains local incoming state through entered/awaited cleanup.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
const API: &str = r#"package test:local-source-cancel@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;cancel-read:async func(ticket:u32,cleanup:bool)->result<u64,string>;}
 retained:func(ticket:u32)->result<u64,string>;
 cancel-task:func(ticket:u32)->tuple<bool,u32,u32>;
 stage:func(ticket:u32)->u32;
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def tasks (atom {})) (def stages (atom {}))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn retained [ticket]
 (try (let [value (read (get @held ticket))] (host/read-probe value) (suss.result/ok value))
  (catch :default error (suss.result/err "expired"))))
(defn stage [ticket] (get @stages ticket 0))
(defn cancel-task [ticket]
 (let [before (stage ticket) accepted (suss.async/cancel! (get @tasks ticket))]
  (list accepted before (stage ticket))))
(defn child [owner ticket cleanup]
 (future
  (let [before (suss.resource/state owner) request (host/wait ticket)]
   (try
    (await request)
    (:value before)
    (finally
     (suss.async/cancel! request)
     (swap! stages assoc ticket 1)
     (when cleanup (await (host/wait (+ ticket 100))))
     (when-not (identical? before (suss.resource/state owner)) (throw "local cancellation state identity changed"))
     (swap! stages assoc ticket 2))))))
(defn run [owner ticket cleanup]
 (future
  (when-let [previous (get @held ticket)]
   (when-not (try (suss.resource/state previous) false (catch :default error true)) (throw "cancelled local view revived")))
  (swap! held assoc ticket owner) (swap! stages assoc ticket 0)
  (let [task (child owner ticket cleanup)]
   (swap! tasks assoc ticket task)
   (try (suss.result/ok (await task)) (catch :default error (suss.result/err "cancelled"))))))"#;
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
            ("[method]counter.cancel-read", "run"),
            ("retained", "retained"),
            ("cancel-task", "cancel-task"),
            ("stage", "stage"),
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
        panic!("local cancellation interface missing")
    };
    let interface = &resolve.interfaces[*id];
    let resource = interface.types["counter"];
    assert_eq!(
        resolve.types[resource].owner,
        wit_parser::TypeOwner::Interface(*id)
    );
    let function = &interface.functions["[method]counter.cancel-read"];
    assert!(matches!(function.kind,wit_parser::FunctionKind::AsyncMethod(r)if r==resource));
    assert_eq!(function.params[0].name, "self");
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
        "public-file-aot local-Source-cancel local-defining-interface=true upstream-implicit-receiver=true complete-exports=6 compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(PROGRAM),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
#[test]
fn local_source_cancellation_preserves_views_through_new_and_entered_cleanup() {
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_LOCAL_CANCEL_SCOPES").map_or(10_000usize, |v| v.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("local-Source-cancel-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {
            ($v:expr) => {
                match $v {
                    Ok(v) => v,
                    Err(e) => {
                        drop(store);
                        let native = trace
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        panic!("local cancellation whole Store consumed: {e:#};native={native:?}")
                    }
                }
            };
        }
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let api = instance.get_export_index(&mut store, None, "api").unwrap();
        macro_rules! member {
            ($name:expr,$params:ty,$results:ty) => {{
                let index = instance
                    .get_export_index(&mut store, Some(&api), $name)
                    .unwrap();
                healthy!(instance.get_typed_func::<$params, $results>(&mut store, index))
            }};
        }
        let make = member!("[constructor]counter", (u64,), (ResourceAny,));
        let read = member!("[method]counter.read", (ResourceAny,), (u64,));
        let run = member!(
            "[method]counter.cancel-read",
            (ResourceAny, u32, bool),
            (Result<u64, String>,)
        );
        let retained = member!("retained", (u32,), (Result<u64, String>,));
        let cancel = member!("cancel-task", (u32,), ((bool, u32, u32),));
        let stage = member!("stage", (u32,), (u32,));
        let stats = if observe {
            Some(healthy!(
                instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
            ))
        } else {
            None
        };
        let drivers = if observe {
            driver_exports(&bytes)
        } else {
            vec![]
        };
        for shape in 0..3 {
            let cleanup = shape != 0;
            let entered = shape == 2;
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let values = [
                    u64::MAX - (scope % 5) as u64,
                    (1u64 << 63) + 7 + (scope % 7) as u64,
                ];
                let owners = [
                    healthy!(drive(make.call_async(&mut store, (values[0],)))).0,
                    healthy!(drive(make.call_async(&mut store, (values[1],)))).0,
                ];
                let target = scope % 2;
                let sibling = 1 - target;
                let tickets = [10, 20];
                let ticket = tickets[target];
                let other = tickets[sibling];
                let cleanup_ticket = ticket + 100;
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut a = pin!(
                        run.call_concurrent(accessor, (owners[0], 10, cleanup && target == 0))
                    );
                    let mut b = pin!(
                        run.call_concurrent(accessor, (owners[1], 20, cleanup && target == 1))
                    );
                    let mut both = false;
                    for _ in 0..32 {
                        std::future::poll_fn(|cx| {
                            pending(a.as_mut(), cx)?;
                            pending(b.as_mut(), cx)?;
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        })
                        .await?;
                        let _ = read.call_concurrent(accessor, (owners[0],)).await?;
                        yield_to_store().await;
                        if trace.lock().unwrap().polled.len() == 2 {
                            both = true;
                            break;
                        }
                    }
                    wasmtime::ensure!(both, "local cancel pair never reached real NativePending");
                    accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                    for i in 0..2 {
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (tickets[i],)).await?.0
                                == Ok(values[i]),
                            "local view expired before cancellation"
                        );
                    }
                    if entered {
                        release(&trace, ticket);
                        let mut started = false;
                        for _ in 0..32 {
                            std::future::poll_fn(|cx| {
                                pending(a.as_mut(), cx)?;
                                pending(b.as_mut(), cx)?;
                                Poll::Ready(Ok::<_, wasmtime::Error>(()))
                            })
                            .await?;
                            let current = stage.call_concurrent(accessor, (ticket,)).await?.0;
                            yield_to_store().await;
                            if current == 1
                                && trace.lock().unwrap().polled.contains(&cleanup_ticket)
                            {
                                started = true;
                                break;
                            }
                        }
                        wasmtime::ensure!(
                            started,
                            "local cleanup was not actually entered before cancel"
                        );
                    }
                    let (accepted, before, after) =
                        cancel.call_concurrent(accessor, (ticket,)).await?.0;
                    wasmtime::ensure!(
                        accepted && before == after && before == u32::from(entered),
                        "Source cancellation ran inline or used wrong stage"
                    );
                    let (again, before, after) =
                        cancel.call_concurrent(accessor, (ticket,)).await?.0;
                    wasmtime::ensure!(
                        !again && before == after,
                        "duplicate Source cancellation changed outcome or ran inline"
                    );
                    if cleanup {
                        let mut started = false;
                        for _ in 0..32 {
                            std::future::poll_fn(|cx| {
                                pending(a.as_mut(), cx)?;
                                pending(b.as_mut(), cx)?;
                                Poll::Ready(Ok::<_, wasmtime::Error>(()))
                            })
                            .await?;
                            let current = stage.call_concurrent(accessor, (ticket,)).await?.0;
                            yield_to_store().await;
                            if current == 1
                                && trace.lock().unwrap().polled.contains(&cleanup_ticket)
                            {
                                started = true;
                                break;
                            }
                        }
                        wasmtime::ensure!(started, "local cancellation never awaited cleanup");
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (ticket,)).await?.0
                                == Ok(values[target]),
                            "local view expired inside awaited cleanup"
                        );
                        accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                        wasmtime::ensure!(
                            trace.lock().unwrap().destructors.is_empty(),
                            "callee destroyed caller during cleanup"
                        );
                        release(&trace, cleanup_ticket);
                    }
                    let reply = if target == 0 {
                        a.as_mut().await?.0
                    } else {
                        b.as_mut().await?.0
                    };
                    wasmtime::ensure!(
                        reply == Err("cancelled".into()),
                        "Source cancellation changed first terminal outcome: {reply:?}"
                    );
                    wasmtime::ensure!(
                        stage.call_concurrent(accessor, (ticket,)).await?.0 == 2,
                        "Source cleanup was not terminal before root return"
                    );
                    let reads = trace.lock().unwrap().reads.len();
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (ticket,)).await?.0
                            == Err("expired".into()),
                        "cancelled scope remained live"
                    );
                    wasmtime::ensure!(
                        trace.lock().unwrap().reads.len() == reads,
                        "expired cancelled view entered Native probe"
                    );
                    wasmtime::ensure!(
                        read.call_concurrent(accessor, (owners[target],)).await?.0
                            == values[target],
                        "cancellation destroyed caller owner"
                    );
                    {
                        let native = trace.lock().unwrap();
                        wasmtime::ensure!(
                            native.destructors.is_empty()
                                && native.io_drops.contains(&ticket)
                                && !native.returned.contains(&other),
                            "target operations did not drain or callee destroyed caller"
                        );
                    }
                    owners[target].resource_drop_concurrent(accessor).await?;
                    wasmtime::ensure!(
                        trace.lock().unwrap().destructors == [values[target]],
                        "target canonical Source destructor changed"
                    );
                    accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                    std::future::poll_fn(|cx| {
                        if sibling == 0 {
                            pending(a.as_mut(), cx)?
                        } else {
                            pending(b.as_mut(), cx)?
                        }
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (other,)).await?.0
                            == Ok(values[sibling]),
                        "cancellation expired sibling"
                    );
                    if let Some(stats) = &stats {
                        let value = stats.call_concurrent(accessor, ()).await?.0;
                        wasmtime::ensure!(
                            value >> 32 == 1 && value & 0xffff_ffff <= 2,
                            "local backing sibling/bound changed"
                        );
                    }
                    release(&trace, other);
                    let reply = if sibling == 0 {
                        a.as_mut().await?.0
                    } else {
                        b.as_mut().await?.0
                    };
                    wasmtime::ensure!(
                        reply == Ok(values[sibling]),
                        "pending sibling payload changed"
                    );
                    let reads = trace.lock().unwrap().reads.len();
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (other,)).await?.0
                            == Err("expired".into()),
                        "sibling scope did not expire"
                    );
                    wasmtime::ensure!(
                        trace.lock().unwrap().reads.len() == reads,
                        "expired sibling entered Native probe"
                    );
                    wasmtime::ensure!(
                        read.call_concurrent(accessor, (owners[sibling],)).await?.0
                            == values[sibling],
                        "sibling caller owner changed"
                    );
                    owners[sibling].resource_drop_concurrent(accessor).await?;
                    Ok(())
                }))
                .and_then(|v| v);
                healthy!(result);
                healthy!(store.gc(None));
                {
                    let native = trace.lock().unwrap();
                    assert_eq!(native.destructors, [values[target], values[sibling]]);
                    let expected = if cleanup { 3 } else { 2 };
                    assert_eq!(native.started.len(), expected);
                    assert_eq!(native.io_drops.len(), expected);
                    let mut returned = vec![];
                    if entered {
                        returned.push(ticket);
                    }
                    if cleanup {
                        returned.push(cleanup_ticket);
                    }
                    returned.push(other);
                    assert_eq!(native.returned, returned);
                }
                if observe {
                    for (name, bound) in [
                        ("canonical-stats", 0),
                        ("async-ownership-stats", 64),
                        ("owned-result-stats", 2),
                    ] {
                        let f = healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, name));
                        let value = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(value & 0xffff_ffff, 0);
                        assert!(value >> 32 <= bound);
                    }
                    let value =
                        healthy!(drive(stats.as_ref().unwrap().call_async(&mut store, ()))).0;
                    assert_eq!(value >> 32, 0);
                    assert!(value & 0xffff_ffff <= 2);
                    for name in &drivers {
                        let f = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, name));
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                if scope < 4 || (scope + 1) % 1000 == 0 {
                    println!(
                        "local-Source-cancel observed={observe} shape={shape} scope={scope} target-{} cleanup-{} entered-{} Source-state-identity=true caller-canonical-destructors=2 callee-disposals=0 actual-Pending-sibling=true expired-before-Native-probe=true pool-live=0 slots<=2",
                        target, cleanup, entered
                    );
                }
            }
            println!(
                "local-Source-cancel observed={observe} shape={shape} scopes={scopes} pairs={scopes} caller-Source-destructors={} NativeIO={} awaited-cleanups={} explicit-post-Pending-GC={} return-GC={scopes} drivers={} live=0",
                2 * scopes,
                if cleanup { 3 * scopes } else { 2 * scopes },
                if cleanup { scopes } else { 0 },
                if cleanup { 3 * scopes } else { 2 * scopes },
                drivers.len()
            );
        }
    }
}
