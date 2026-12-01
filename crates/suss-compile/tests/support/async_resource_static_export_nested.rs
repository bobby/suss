//! Original Suss typed native control derived from async_owned_nested.rs.
//! Actual AsyncStatic exports carry nested owners without borrowed receivers.
use super::super::super::*;
#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
struct Parcel {
    owner: Resource<HostCounter>,
    info: (u64, String),
}
type Packet = Option<Vec<Parcel>>;
type Reply = Result<Packet, String>;
const CANONICAL: &str = "test:async-static-export-nested/factory@1.0.0";
const WIT: &str = r#"package test:async-static-export-nested@1.0.0;
interface factory {
 resource marker {
  transfer:static async func(value:option<list<parcel>>,ticket:u32,mode:u32)->result<option<list<parcel>>,string>;
 }
 record parcel { owner:own<marker>,info:tuple<u64,string>, }
}
world api { import maker:factory; export service:factory; export mirror:factory; }
"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn owners [packet] (if (= (nth packet 0) :none) [] (mapv :owner (nth packet 1))))
(defn stale [values]
 (doseq [owner values]
  (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "nested static alias revived"))))
(defn transfer [packet ticket mode]
 (future
  (let [old (owners packet) request (host/transfer packet ticket mode)]
   (stale old)
   (let [reply (await request)]
    (stale old)
    (if (= mode 2)
     (try (throw :source)
      (catch :default error [:err "caught nested λ\u0000🦀"])
      (finally (doseq [owner (owners (nth reply 1))] (suss.resource/close! owner))))
     reply)))))"#;
fn provider(canonical: bool) -> &'static str {
    if canonical { CANONICAL } else { "maker" }
}
fn compile(canonical: bool) -> Vec<u8> {
    compile_source(canonical, SOURCE)
}
fn compile_source(canonical: bool, source_text: &str) -> Vec<u8> {
    compile_profile(canonical, source_text, false)
}
fn compile_profile(canonical: bool, source_text: &str, controls: bool) -> Vec<u8> {
    compile_config(canonical, source_text, controls, false)
}
fn compile_config(canonical: bool, source_text: &str, controls: bool, probe: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let mut schema = if canonical {
        WIT.replace("import maker:factory;", "import factory;")
    } else {
        WIT.to_owned()
    };
    if controls {
        schema = schema.replace("export mirror:factory;", "export mirror:factory; export cancel:func(ticket:u32)->tuple<bool,bool,bool>; export status:func(ticket:u32)->tuple<u32,bool>;");
    }
    if probe {
        schema = schema.replace("world api {", "world api { import probe:func(value:u32);");
    }
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let mut options = AotOptions {
        exports: ["service", "mirror"]
            .into_iter()
            .map(|instance| {
                (
                    format!("{instance}#[static]marker.transfer"),
                    Symbol::namespaced("app", "transfer"),
                )
            })
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{}#[static]marker.transfer", provider(canonical)),
            source: Symbol::namespaced("host", "transfer"),
        }],
        ..Default::default()
    };
    if controls {
        for name in ["cancel", "status"] {
            options
                .exports
                .push((name.into(), Symbol::namespaced("app", name)));
        }
    }
    if probe {
        options
            .imports
            .push(("probe".into(), Symbol::namespaced("host", "probe")));
    }
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        let mut actual = Vec::new();
        for (key, item) in items {
            let wit_parser::WorldItem::Interface { id, .. } = item else {
                if let wit_parser::WorldItem::Function(function) = item {
                    assert_eq!(function.kind, wit_parser::FunctionKind::Freestanding);
                    let name = resolve.name_world_key(key);
                    if importing {
                        assert!(probe && name == "probe");
                    } else {
                        assert!(controls && ["cancel", "status"].contains(&name.as_str()));
                    }
                    actual.push(name);
                    continue;
                }
                panic!("unexpected selected item");
            };
            for (name, function) in &resolve.interfaces[*id].functions {
                assert!(matches!(
                    function.kind,
                    wit_parser::FunctionKind::AsyncStatic(_)
                ));
                actual.push(format!("{}#{name}", resolve.name_world_key(key)));
            }
        }
        let mut mapped = if importing {
            options
                .async_imports
                .iter()
                .map(|m| m.wit_name.clone())
                .chain(options.imports.iter().map(|m| m.0.clone()))
                .collect::<Vec<_>>()
        } else {
            options
                .exports
                .iter()
                .map(|m| m.0.clone())
                .collect::<Vec<_>>()
        };
        actual.sort();
        mapped.sort();
        assert_eq!(actual, mapped);
        println!("static-export-nested resolved-importing={importing} paths={actual:?}");
    }
    println!(
        "public-file-aot static-export-nested canonical={canonical} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
fn linker(canonical: bool) -> Linker<State> {
    linker_fault(canonical, None)
}
fn linker_fault(canonical: bool, fault: Option<&'static str>) -> Linker<State> {
    let mut linker = Linker::new(engine());
    let mut instance = linker.instance(provider(canonical)).unwrap();
    instance
        .resource(
            "marker",
            ResourceType::host::<HostCounter>(),
            move |mut ctx: StoreContextMut<'_, State>, rep| {
                if fault == Some("native-cleanup") {
                    let id = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(rep))?
                        .id;
                    ctx.data().trace.lock().unwrap().canonical_drops.push(id);
                    return Err(wasmtime::Error::msg("static-export-native-cleanup-fault"));
                }
                let owner = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<HostCounter>::new_own(rep))?;
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(owner.id);
                drop(owner);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    instance
        .func_wrap_concurrent(
            "[static]marker.transfer",
            move |accessor, (packet, ticket, mode): (Packet, u32, u32)| {
                let captured = accessor.with(|mut access| {
                    let mut ctx = access.as_context_mut();
                    if ticket >= 900 {
                        return Err(wasmtime::Error::msg(
                            "invalid static argument reached native handoff",
                        ));
                    }
                    let trace = ctx.data().trace.clone();
                    let owned = packet
                        .map(|parcels| {
                            parcels
                                .into_iter()
                                .enumerate()
                                .map(|(index, p)| {
                                    let owner = ctx.data_mut().table.delete(p.owner)?;
                                    let address = (&*owner as *const Counter) as usize;
                                    trace.lock().unwrap().starts.insert(
                                        ticket * 10 + index as u32,
                                        (owner.id, owner.value, address),
                                    );
                                    Ok::<_, wasmtime::Error>((owner, p.info))
                                })
                                .collect::<wasmtime::Result<Vec<_>>>()
                        })
                        .transpose()?;
                    ctx.gc(None)?;
                    Ok::<_, wasmtime::Error>((owned, trace))
                });
                Box::pin(async move {
                    let (owned, trace) = captured?;
                    let operation = Operation {
                        ticket,
                        owner: None,
                        trace: trace.clone(),
                    };
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = trace.lock().unwrap();
                        for (owner, _) in owned.iter().flatten() {
                            assert_eq!(
                                s.live[&owner.id],
                                (owner.value, (&**owner as *const Counter) as usize)
                            );
                        }
                        if first {
                            first = false;
                            assert!(s.polled.insert(ticket));
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            cx.waker().wake_by_ref();
                        }
                        if s.released.contains(&ticket) {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    if fault == Some("native-operation") && ticket == 10 {
                        return Err(wasmtime::Error::msg("static-export-native-operation-fault"));
                    }
                    let reply = if mode == 1 {
                        drop(owned);
                        Err("typed nested λ\u{0}🦀".to_owned())
                    } else {
                        let packet = accessor.with(|mut access| {
                            let mut ctx = access.as_context_mut();
                            let packet = owned
                                .map(|parcels| {
                                    parcels
                                        .into_iter()
                                        .map(|(owner, info)| {
                                            let resource = ctx.data_mut().table.push(owner)?;
                                            ctx.data_mut().peak_rep =
                                                ctx.data().peak_rep.max(resource.rep());
                                            Ok::<_, wasmtime::Error>(Parcel {
                                                owner: resource,
                                                info: (info.0, format!("{}|provider", info.1)),
                                            })
                                        })
                                        .collect::<wasmtime::Result<Vec<_>>>()
                                })
                                .transpose()?;
                            ctx.gc(None)?;
                            Ok::<_, wasmtime::Error>(packet)
                        })?;
                        Ok(packet)
                    };
                    trace.lock().unwrap().returned.push(ticket);
                    drop(operation);
                    Ok((reply,))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn async_resource_static_exports_nested_owners_preserve_shapes_and_error_cleanup() {
    check_corpus(false);
}
#[test]
fn async_resource_static_exports_nested_arguments_reject_before_owner_handoff() {
    check_corpus(true);
}
fn check_corpus(arguments: bool) {
    let profile = if arguments {
        "static-export-arguments"
    } else {
        "static-export-nested"
    };
    let cases = 15;
    let shape_label = if arguments {
        "pair-input-closed-single-forward"
    } else {
        "None-empty-single-pair"
    };
    let scopes = if arguments {
        2 * cases
    } else {
        std::env::var("SUSS_ASYNC_STATIC_EXPORT_NESTED_SCOPES")
            .map_or(10_000usize, |v| v.parse().unwrap())
    };
    assert!(scopes >= 16);
    for canonical in [false, true] {
        let original = if arguments {
            let prefix = &SOURCE[..SOURCE.find("(defn transfer ").unwrap()];
            compile_source(canonical, &format!("{prefix}\n{ARGUMENT_SOURCE}"))
        } else {
            compile(canonical)
        };
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("{profile}-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                [provider(canonical)]
            );
            if !observe {
                assert_eq!(
                    component
                        .component_type()
                        .exports(engine())
                        .map(|(n, _)| n)
                        .collect::<Vec<_>>(),
                    ["service", "mirror"]
                );
            }
            let trace = Arc::new(Mutex::new(Trace::default()));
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
            macro_rules! healthy { ($result:expr)=>{match $result {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("nested-static-export-store-consumed starts={:?} returned={:?} backing={:?} io={:?} live={:?}",s.starts,s.returned,s.backing_drops,s.io_drops,s.live);panic!("nested static export failed: {error:#}");}}}; }
            let instance = healthy!(drive(
                linker(canonical).instantiate_async(&mut store, &component)
            ));
            let mut runs = Vec::new();
            for interface in ["service", "mirror"] {
                let (_, parent) = instance.get_export(&mut store, None, interface).unwrap();
                let (_, index) = instance
                    .get_export(&mut store, Some(&parent), "[static]marker.transfer")
                    .unwrap();
                runs.push(
                    instance
                        .get_typed_func::<(Packet, u32, u32), (Reply,)>(&mut store, index)
                        .unwrap(),
                );
            }
            let mut born = 0usize;
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let row = scope % cases;
                let shape = if arguments { 3 } else { scope % 4 };
                let encoded_mode = if arguments {
                    100 + row as u32
                } else {
                    (scope % 3) as u32
                };
                let mode = encoded_mode % 3;
                let closed_second = arguments && row == 8;
                let ticket = 10;
                let mut expected = Vec::new();
                let packet = if shape == 0 {
                    None
                } else {
                    let mut parcels = Vec::new();
                    for i in 0..shape - 1 {
                        let value =
                            [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][(scope + i) % 5];
                        let owner = healthy!(fresh(&mut store.as_context_mut(), value));
                        let backing = store.data().table.get(&owner).unwrap();
                        let info = (
                            value.wrapping_add(17),
                            format!("scope-{scope}-{i} λ\u{0}🦀"),
                        );
                        expected.push((
                            backing.id,
                            value,
                            (&**backing as *const Counter) as usize,
                            info.clone(),
                        ));
                        parcels.push(Parcel { owner, info });
                    }
                    Some(parcels)
                };
                born += expected.len();
                let forwarded = if closed_second {
                    &expected[..1]
                } else {
                    &expected[..]
                };
                let export_index = (scope / if arguments { cases } else { 4 }) % 2;
                let run = runs[export_index];
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call =
                        pin!(run.call_concurrent(accessor, (packet, ticket, encoded_mode)));
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(call.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&ticket) {
                            assert!(!s.released.contains(&ticket));
                            assert_eq!(s.live.len(), forwarded.len());
                            Poll::Ready(Ok::<(), wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| {
                        let mut ctx = access.as_context_mut();
                        assert!(ctx.data().table.is_empty());
                        ctx.gc(None)
                    })?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(ticket);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    call.await
                }))
                .and_then(|r| r);
                let (reply,) = healthy!(result);
                match (mode, reply) {
                    (1, Err(text)) => assert_eq!(text, "typed nested λ\u{0}🦀"),
                    (2, Err(text)) => assert_eq!(text, "caught nested λ\u{0}🦀"),
                    (0, Ok(packet)) => {
                        assert_eq!(packet.is_none(), shape == 0);
                        let returned = packet.unwrap_or_default();
                        assert_eq!(returned.len(), forwarded.len());
                        for (p, (id, value, address, info)) in returned.into_iter().zip(forwarded) {
                            assert!(p.owner.owned());
                            assert_eq!(p.info, (info.0, format!("{}|provider", info.1)));
                            let owner = store.data_mut().table.delete(p.owner).unwrap();
                            assert_eq!(
                                (owner.id, owner.value, (&*owner as *const Counter) as usize),
                                (*id, *value, *address)
                            );
                            drop(owner);
                        }
                    }
                    _ => panic!("incorrect nested static outcome"),
                }
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    let ids = expected.iter().map(|p| p.0).collect::<Vec<_>>();
                    assert_eq!(s.starts.len(), forwarded.len());
                    for (i, p) in forwarded.iter().enumerate() {
                        assert_eq!(s.starts[&(ticket * 10 + i as u32)], (p.0, p.1, p.2));
                    }
                    let mut drops = s.backing_drops.clone();
                    drops.sort();
                    let mut sorted = ids.clone();
                    sorted.sort();
                    assert_eq!(drops, sorted);
                    let mut canonical = if closed_second {
                        vec![expected[1].0]
                    } else {
                        vec![]
                    };
                    if mode == 2 {
                        canonical.extend(forwarded.iter().map(|p| p.0));
                    }
                    assert_eq!(s.canonical_drops, canonical);
                    assert_eq!(s.returned, [ticket]);
                    assert_eq!(s.io_drops, [ticket]);
                    assert!(s.live.is_empty());
                }
                if observe {
                    for name in [
                        "canonical-stats",
                        "async-ownership-stats",
                        "owned-result-stats",
                    ] {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        if name == "canonical-stats" {
                            assert_eq!(n, 0);
                        } else {
                            assert!(n >> 32 <= if name == "owned-result-stats" { 2 } else { 64 });
                        }
                    }
                    for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 1);
                if arguments {
                    println!(
                        "{profile}-row canonical={canonical} observed={observe} case={row} export={} rejected-before-native=true preserved-earlier-owners=true exact-physical-result=true source-order-if-case12=true source-throw-order-if-case14=true",
                        export_index
                    );
                }
                if scope % 1000 == 999 {
                    println!(
                        "{profile}-progress canonical={canonical} observed={observe} completed={}",
                        scope + 1
                    );
                }
            }
            println!(
                "{profile} canonical={canonical} observed={observe} scopes={scopes} physical-backings={born} shapes={shape_label} exact-wide-unicode-nul=true typed-and-caught-errors=true old-aliases-rejected=true native-root-Pending=true checked-Pending-GC={scopes} checked-return-GC={scopes} operation-drops={scopes} queried-drivers=2-if-observed live=0 native-slots<=2"
            );
        }
    }
}

// Adapted from the existing async_owned_nested.rs complete-argument matrix.
// Every invalid call is followed by a genuine pending valid transfer using the
// same earlier owners. The closed-owner row explicitly preserves its first owner.
const ARGUMENT_SOURCE: &str = r#"
(def validation-trace "")
(defn transfer [packet ticket encoded]
 (future
  (let [row (- encoded 100) mode (mod encoded 3)
        parcels (nth packet 1) p (nth parcels 0) q (nth parcels 1)
        old (owners packet)
        valid (if (= row 8) (do (suss.resource/close! (:owner q)) [:some [p]]) packet)
        bad (cond
         (= row 0) [:some [p (assoc q :info [0 :bad])]]
         (= row 1) [:some [p (assoc q :owner (:owner p))]]
         (= row 2) [:some [p (dissoc q :owner)]]
         (= row 3) [:some [p (assoc q :owner nil)]]
         (= row 4) [:some [p (assoc q :info [0])]]
         (= row 5) [:some [p (assoc q :info [-1 "bad-u64"])]]
         (= row 6) [:bad [p q]]
         (= row 7) [:some 17]
         (= row 8) packet
         (= row 9) [:some [p (assoc q :owner 17)]]
         (= row 13) [:some [p (assoc q :extra true)]]
         :else packet)]
   (set! validation-trace "")
   (let [bad-result
         (cond
          (= row 10) (rejected (fn [] (host/transfer packet 900 :bad)))
          (= row 11) (rejected (fn [] (host/transfer packet -1 0)))
          (= row 12) (rejected (fn [] (host/transfer
             (do (set! validation-trace (str validation-trace "p")) packet)
             (do (set! validation-trace (str validation-trace "t")) -1)
             (do (set! validation-trace (str validation-trace "m")) 0))))
          (= row 14) (rejected (fn [] (host/transfer
             (do (set! validation-trace (str validation-trace "p")) packet)
             (do (set! validation-trace (str validation-trace "t")) (throw "source-later-error"))
             (do (set! validation-trace (str validation-trace "m")) 0))))
          :else (rejected (fn [] (host/transfer bad 900 0))))]
    (when-not bad-result (throw "invalid nested static arguments were accepted"))
    (when (and (= row 12) (not= validation-trace "ptm")) (throw "nested static argument order changed"))
    (when (and (= row 14) (not= validation-trace "pt")) (throw "nested static throwing argument order changed"))
    (let [request (host/transfer valid ticket mode)]
     (stale old)
     (let [reply (await request)]
      (stale old)
      (if (= mode 2)
       (try (throw :source)
        (catch :default error [:err "caught nested λ\u0000🦀"])
        (finally (doseq [owner (owners (nth reply 1))] (suss.resource/close! owner))))
       reply)))))))"#;

#[path = "async_resource_static_export_cancel.rs"]
mod cancellation;

#[path = "async_resource_static_export_faults.rs"]
mod faults;

#[path = "async_resource_static_export_allocations.rs"]
mod allocations;
