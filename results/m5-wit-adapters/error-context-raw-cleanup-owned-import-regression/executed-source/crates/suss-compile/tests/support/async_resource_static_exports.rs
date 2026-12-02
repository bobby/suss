//! Original Suss fixture derived from the adjacent imported-static regression.
//! Execute unchanged upstream AsyncStatic kinds through selected export instances.
use super::super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(def init-authority (rejected (fn [] (host/make 1 900))))
(def init-sealed (rejected (fn [] (set! host/make identity))))
(defn check-init []
 (when-not (and init-authority init-sealed) (throw "static export initialization authority/seal failed")))
(defn stale [owner]
 (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "static export revived moved owner")))
(defn make [value ticket] (future (check-init) (await (host/make value ticket))))
(defn relay [value ticket]
 (future
  (let [request (host/relay value ticket)]
   (stale value)
   (let [returned (await request)] (stale value) returned))))
(defn consume [value ticket]
 (future
  (let [request (host/consume value ticket)]
   (stale value)
   (let [returned (await request)] (stale value) returned))))"#;

fn compile(canonical: bool) -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    let mut schema = super::WIT.replace(
        " export run:async func(value:u64,close:bool)->u64;",
        " export service:factory; export mirror:factory;",
    );
    assert!(schema.contains("export service:factory; export mirror:factory;"));
    if canonical { schema = schema.replace(" import maker:factory;", " import factory;"); }
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: ["service", "mirror"].into_iter().flat_map(|instance| {
            ["make", "relay", "consume"].into_iter().map(move |name| (
                format!("{instance}#[static]marker.{name}"), Symbol::namespaced("app", name),
            ))
        }).collect(),
        async_imports: ["make", "relay", "consume"].into_iter().map(|name| AsyncImportMapping {
            wit_name: format!("{}#[static]marker.{name}", super::provider(canonical)),
            source: Symbol::namespaced("host", name),
        }).collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [(true, &resolve.worlds[world].imports), (false, &resolve.worlds[world].exports)] {
        let mut actual = Vec::new();
        for (key, item) in items {
            if let wit_parser::WorldItem::Interface { id, .. } = item {
                for (name, function) in &resolve.interfaces[*id].functions {
                    assert!(matches!(function.kind, wit_parser::FunctionKind::AsyncStatic(_)));
                    actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
        }
        let mut mapped = if importing { options.async_imports.iter().map(|m| m.wit_name.clone()).collect::<Vec<_>>() }
            else { options.exports.iter().map(|m| m.0.clone()).collect::<Vec<_>>() };
        actual.sort(); mapped.sort(); assert_eq!(actual, mapped);
        println!("upstream-async-static-exports importing={importing} paths={actual:?}");
    }
    println!("public-file-aot async-resource-static-exports canonical-provider={canonical} zero-sync-mappings=true compiler-source-sha256={}", suss_compile::compiler_source_sha256());
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all()).validate_all(&bytes).unwrap();
    let (mut depth, mut imports, mut exports) = (0, Vec::new(), Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            match &payload {
                wasmparser::Payload::ComponentImportSection(items) => imports.extend(items.clone().into_iter().map(|item| item.unwrap().name.name.to_owned())),
                wasmparser::Payload::ComponentExportSection(items) => exports.extend(items.clone().into_iter().map(|item| item.unwrap().name.name.to_owned())),
                _ => (),
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. } | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    imports.sort(); exports.sort();
    assert_eq!(imports, vec![super::provider(canonical).to_owned()]);
    assert_eq!(exports, vec!["mirror", "service"]);
    bytes
}
#[test]
fn async_resource_static_exports_preserve_imported_owner_identity() {
    let scopes = std::env::var("SUSS_ASYNC_STATIC_EXPORT_SCOPES")
        .map_or(10_000usize, |value| value.parse().unwrap());
    assert!(scopes >= 16);
    for canonical in [false, true] {
        let original = compile(canonical);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(&format!("async-resource-static-exports-canonical-{canonical}-observed-{observe}"), &bytes);
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(engine(), State {
                table: ResourceTable::new(), trace: trace.clone(), next: 1, peak_rep: 0,
            });
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(super::linker(canonical).instantiate_async(&mut store, &component)) {
                Ok(instance) => instance,
                Err(error) => { drop(store); panic!("static export instantiation failed after Store retirement: {error:#}"); }
            };
            let index = |store: &mut Store<State>, interface: &str, name: &str| {
                let (_, parent) = instance.get_export(&mut *store, None, interface).unwrap();
                instance.get_export(store, Some(&parent), name).unwrap().1
            };
            let mut makes = Vec::new();
            let mut relays = Vec::new();
            let mut consumes = Vec::new();
            for interface in ["service", "mirror"] {
                let i = index(&mut store, interface, "[static]marker.make");
                makes.push(instance.get_typed_func::<(u64, u32), (Resource<HostCounter>,)>(&mut store, i).unwrap());
                let i = index(&mut store, interface, "[static]marker.relay");
                relays.push(instance.get_typed_func::<(Resource<HostCounter>, u32), (Resource<HostCounter>,)>(&mut store, i).unwrap());
                let i = index(&mut store, interface, "[static]marker.consume");
                consumes.push(instance.get_typed_func::<(Resource<HostCounter>, u32), (u64,)>(&mut store, i).unwrap());
            }
            // Every macro failure consumes the complete Store before formatting
            // any native-only trace. No guest diagnostics/GC follow failure.
            macro_rules! healthy {
                ($result:expr) => {
                    match $result {
                        Ok(value) => value,
                        Err(error) => {
                            drop(store);
                            let s = trace.lock().unwrap();
                            eprintln!("failed-static-export-store-consumed starts={:?} returned={:?} backing={:?} io={:?} live={:?}",
                                s.starts, s.returned, s.backing_drops, s.io_drops, s.live);
                            panic!("static export failed: {error:#}");
                        }
                    }
                };
            }
            macro_rules! gated {
                ($func:expr, $params:expr, $ticket:expr) => {{
                    let call_result = drive(store.run_concurrent(async |accessor| {
                        let mut call = pin!($func.call_concurrent(accessor, $params));
                        std::future::poll_fn(|cx| {
                            if let Poll::Ready(result) = call.as_mut().poll(cx) {
                                return Poll::Ready(Err(match result {
                                    Err(error) => error,
                                    Ok(_) => wasmtime::Error::msg("static export completed before external release"),
                                }));
                            }
                            let mut s = trace.lock().unwrap();
                            if s.polled.contains(&$ticket) {
                                assert!(!s.released.contains(&$ticket));
                                assert_eq!(s.live.len(), 1);
                                s.released.insert($ticket);
                                for w in s.wakers.drain(..) { w.wake(); }
                                Poll::Ready(Ok(()))
                            } else {
                                s.wakers.push(cx.waker().clone()); Poll::Pending
                            }
                        }).await?;
                        accessor.with(|mut access| access.as_context_mut().gc(None))?;
                        call.await
                    })).and_then(|result| result);
                    healthy!(call_result)
                }};
            }
            for scope in 0..scopes {
                let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
                let side = scope % 2;
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let (owner,) = gated!(makes[side], (value, 10), 10);
                assert!(owner.owned());
                let physical = {
                    let backing = store.data().table.get(&owner).unwrap();
                    assert_eq!(backing.value, value);
                    (backing.id, (&**backing as *const Counter) as usize)
                };
                healthy!(store.gc(None));
                let (returned,) = gated!(relays[1-side], (owner, 20), 20);
                assert!(returned.owned());
                {
                    let backing = store.data().table.get(&returned).unwrap();
                    assert_eq!(backing.value, value);
                    assert_eq!((backing.id, (&**backing as *const Counter) as usize), physical);
                }
                healthy!(store.gc(None));
                if scope % 3 == 0 {
                    let backing = store.data_mut().table.delete(returned).unwrap();
                    drop(backing);
                } else {
                    let (actual,) = gated!(consumes[side], (returned, 30), 30);
                    assert_eq!(actual, value);
                }
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    let expected = if scope % 3 == 0 { vec![10,20] } else { vec![10,20,30] };
                    assert_eq!(s.starts.keys().copied().collect::<Vec<_>>(), expected);
                    assert_eq!(s.polled.iter().copied().collect::<Vec<_>>(), expected);
                    assert_eq!(s.returned, expected);
                    assert_eq!(s.io_drops, expected);
                    let original = s.starts[&10];
                    assert_eq!(original, (physical.0, value, physical.1));
                    assert!(s.starts.values().all(|identity| *identity == original));
                    assert_eq!(s.backing_drops, vec![physical.0]);
                    assert!(s.live.is_empty());
                }
                if observe {
                    for name in ["canonical-stats", "async-ownership-stats", "owned-result-stats"] {
                        let f = instance.get_typed_func::<(), (u64,)>(&mut store, name).unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        if name == "canonical-stats" { assert_eq!(n, 0); }
                        else { assert_eq!(n & 0xffff_ffff, 0); assert!(n >> 32 <= if name == "owned-result-stats" { 1 } else { 256 }); }
                    }
                    for driver in 0..6 {
                        let name = if driver == 0 { "async-retirement-stats".to_owned() } else { format!("async-retirement-stats-{driver}") };
                        let f = instance.get_typed_func::<(), (u32,)>(&mut store, &name).unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert_eq!(store.data().peak_rep, 0);
                if scope % 1000 == 999 {
                    println!("static-export-owned-progress canonical={canonical} observed={observe} completed={}", scope+1);
                }
            }
            println!("async-resource-static-exports canonical-provider={canonical} observed={observe} scopes={scopes} selected-interfaces=2 actual-static-kinds=true native-and-root-Pending=true checked-Pending-and-return-GC=true exact-physical-owner=true cross-interface-relay=true native-consume-and-caller-close=true initializer-authority-and-seal=true old-aliases-rejected-before-and-after-result=true queried-export-drivers=6-if-observed live=0 native-slots=1");
        }
    }
}

#[test]
fn async_resource_static_exports_data_preserves_nested_values_and_error_outcomes() {
    super::data::check_data(true);
}

#[test]
fn async_resource_static_exports_authority_precedes_user_macros() {
    super::authority::check_authority(true);
}

#[path = "async_resource_static_export_nested.rs"]
mod nested;

#[path = "async_resource_static_export_nominal.rs"]
mod nominal;

#[path = "async_resource_static_export_rust.rs"]
mod rust;
