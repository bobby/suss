//! Original Suss regression derived from the repository's async_owned_type_only.rs.
//! Asynchronous resource static functions retain their upstream function kinds,
//! explicit selected-world paths and physical imported-resource identity.
use super::*;
const CANONICAL: &str = "test:async-resource-statics/factory@1.0.0";
fn provider(canonical: bool) -> &'static str {
    if canonical { CANONICAL } else { "maker" }
}
const WIT: &str = r#"package test:async-resource-statics@1.0.0;
interface factory {
 resource marker {
  make: static async func(value:u64,ticket:u32)->own<marker>;
  relay: static async func(value:own<marker>,ticket:u32)->own<marker>;
  consume: static async func(value:own<marker>,ticket:u32)->u64;
 }
}
world api {
 import maker:factory;
 export run:async func(value:u64,close:bool)->u64;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(def init-authority (rejected (fn [] (host/make 1 900))))
(def init-sealed (rejected (fn [] (set! host/make identity))))
(defn run [value close]
 (future
  (when-not (and init-authority init-sealed) (throw "async-only initializer authority/seal failed"))
  (let [owner (await (host/make value 10))
        request (host/relay owner 20)]
   (when-not (rejected (fn [] (host/relay owner 901))) (throw "old type-only owner did not move"))
   (let [returned (await request)]
    (when-not (rejected (fn [] (host/relay owner 902))) (throw "old type-only alias revived after result"))
    (if close
     (do (suss.resource/close! returned)
         (when-not (rejected (fn [] (host/relay returned 903))) (throw "closed type-only alias accepted"))
         value)
     (let [consume (host/consume returned 30)]
      (when-not (rejected (fn [] (host/relay returned 904))) (throw "consumed type-only alias accepted"))
      (await consume)))))))"#;

fn compile(canonical_provider: bool) -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    let schema = if canonical_provider {
        WIT.replace(" import maker:factory;", " import factory;")
    } else {
        WIT.to_owned()
    };
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: ["make", "relay", "consume"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!("{}#[static]marker.{name}", provider(canonical_provider)),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty());
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    assert_eq!(resolve.worlds[world].imports.len(), 1);
    let mut actual_paths = Vec::new();
    for (key, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for (name, function) in &resolve.interfaces[*id].functions {
                assert!(matches!(
                    function.kind,
                    wit_parser::FunctionKind::AsyncStatic(_)
                ));
                actual_paths.push(format!("{}#{name}", resolve.name_world_key(key)));
            }
        }
    }
    actual_paths.sort();
    let mut mapped = options
        .async_imports
        .iter()
        .map(|m| m.wit_name.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(actual_paths, mapped);
    println!("upstream-resolved-async-static-paths={actual_paths:?}");
    println!(
        "public-file-aot async-resource-statics canonical-provider={canonical_provider} zero-sync-mappings=true selected-static-provider=true resource-static-provider={} compiler-source-sha256={}",
        provider(canonical_provider),
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut imports, mut exports) = (0, Vec::new(), Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            match &payload {
                wasmparser::Payload::ComponentImportSection(items) => imports.extend(
                    items
                        .clone()
                        .into_iter()
                        .map(|item| item.unwrap().name.name.to_owned()),
                ),
                wasmparser::Payload::ComponentExportSection(items) => exports.extend(
                    items
                        .clone()
                        .into_iter()
                        .map(|item| item.unwrap().name.name.to_owned()),
                ),
                _ => (),
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    imports.sort();
    exports.sort();
    assert_eq!(imports, vec![provider(canonical_provider).to_owned()]);
    assert_eq!(exports, vec!["run".to_owned()]);
    bytes
}
fn linker(canonical_provider: bool) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    linker
        .instance(provider(canonical_provider))
        .unwrap()
        .resource(
            "marker",
            ResourceType::host::<HostCounter>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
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
    let mut maker = linker.instance(provider(canonical_provider)).unwrap();
    maker
        .func_wrap_concurrent(
            "[static]marker.make",
            |accessor, (value, ticket): (u64, u32)| {
                let resource =
                    accessor.with(|mut access| fresh(&mut access.as_context_mut(), value));
                Box::pin(async move {
                    let mut operation = take(accessor, resource?, ticket);
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let resource = accessor.with(|mut access| {
                        let mut ctx = access.as_context_mut();
                        let resource = ctx.data_mut().table.push(owner)?;
                        ctx.data_mut().peak_rep = ctx.data().peak_rep.max(resource.rep());
                        ctx.gc(None)?;
                        Ok::<_, wasmtime::Error>(resource)
                    })?;
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((resource,))
                })
            },
        )
        .unwrap();
    maker
        .func_wrap_concurrent(
            "[static]marker.relay",
            |accessor, (owner, ticket): (Resource<HostCounter>, u32)| {
                let mut operation = take(accessor, owner, ticket);
                Box::pin(async move {
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let resource = accessor.with(|mut access| {
                        let mut ctx = access.as_context_mut();
                        let resource = ctx.data_mut().table.push(owner)?;
                        ctx.data_mut().peak_rep = ctx.data().peak_rep.max(resource.rep());
                        ctx.gc(None)?;
                        Ok::<_, wasmtime::Error>(resource)
                    })?;
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((resource,))
                })
            },
        )
        .unwrap();
    maker
        .func_wrap_concurrent(
            "[static]marker.consume",
            |accessor, (owner, ticket): (Resource<HostCounter>, u32)| {
                let mut operation = take(accessor, owner, ticket);
                Box::pin(async move {
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let value = owner.value;
                    drop(owner);
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((value,))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn async_resource_static_factories_relays_and_consumers_preserve_nominal_identity() {
    let scopes = std::env::var("SUSS_ASYNC_STATIC_SCOPES").map_or(10_000usize, |value| value.parse().unwrap());
    assert!(scopes >= 16);
    for canonical_provider in [false, true] {
        let original = compile(canonical_provider);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("async-resource-statics-canonical-{canonical_provider}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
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
            let instance =
                drive(linker(canonical_provider).instantiate_async(&mut store, &component))
                    .unwrap();
            let run = instance
                .get_typed_func::<(u64, bool), (u64,)>(&mut store, "run")
                .unwrap();
            for scope in 0..scopes {
                let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
                let close = scope % 3 == 0;
                *trace.lock().unwrap() = Trace {
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let execution = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (value, close)));
                    let tickets: &[u32] = if close { &[10, 20] } else { &[10, 20, 30] };
                    for &ticket in tickets {
                        std::future::poll_fn(|cx| {
                            assert!(
                                call.as_mut().poll(cx).is_pending(),
                                "static call completed before ticket {ticket} release"
                            );
                            let mut s = trace.lock().unwrap();
                            if s.polled.contains(&ticket) {
                                assert!(!s.released.contains(&ticket));
                                assert_eq!(s.live.len(), 1);
                                s.released.insert(ticket);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                                Poll::Ready(())
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await;
                        accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    }
                    call.await
                }))
                .and_then(|result| result);
                match execution {
                    Ok((actual,)) => assert_eq!(actual, value),
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!(
                            "failed-static-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                            s.starts,
                            s.returned,
                            s.canonical_drops,
                            s.backing_drops,
                            s.io_drops,
                            s.live
                        );
                        panic!("async static ownership failed: {error:#}");
                    }
                }
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    let original = s.starts[&10];
                    assert_eq!(original.1, value);
                    assert_eq!(s.starts[&20], original);
                    if !close {
                        assert_eq!(s.starts[&30], original);
                    }
                    let expected = if close {
                        vec![10, 20]
                    } else {
                        vec![10, 20, 30]
                    };
                    assert_eq!(s.starts.keys().copied().collect::<Vec<_>>(), expected);
                    assert_eq!(s.polled.iter().copied().collect::<Vec<_>>(), expected);
                    assert_eq!(s.returned, expected);
                    assert_eq!(s.io_drops, expected);
                    assert_eq!(s.backing_drops, vec![original.0]);
                    assert_eq!(
                        s.canonical_drops,
                        if close { vec![original.0] } else { vec![] }
                    );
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
                        let n = drive(f.call_async(&mut store, ())).unwrap().0;
                        if name == "canonical-stats" {
                            assert_eq!(n, 0);
                        } else {
                            assert_eq!(n & 0xffff_ffff, 0);
                            assert!(n >> 32 <= if name == "owned-result-stats" { 1 } else { 256 });
                        }
                    }
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
                assert_eq!(store.data().peak_rep, 0);
                if scope % 1000 == 999 {
                    println!("static-owned-progress canonical={canonical_provider} observed={observe} completed={}", scope + 1);
                }
            }
            println!(
                "async-resource-statics canonical-provider={canonical_provider} observed={observe} scopes={scopes} zero-sync-mappings=true selected-static-provider=true actual-static-kinds=true native-and-root-Pending-before-release=true checked-Pending-GC=true exact-physical-owner=true source-close-and-native-consume=true old-aliases-rejected=true initializer-authority-and-seal=true live=0 native-slots=1 lease-slots<=1-if-observed"
            );
        }
    }
}

#[path = "async_resource_static_data.rs"]
mod data;

#[path = "async_resource_static_cancel.rs"]
mod cancellation;

#[path = "async_resource_static_authority.rs"]
mod authority;

#[path = "async_resource_static_nested.rs"]
mod nested;

#[path = "async_resource_static_exports.rs"]
mod exports;
