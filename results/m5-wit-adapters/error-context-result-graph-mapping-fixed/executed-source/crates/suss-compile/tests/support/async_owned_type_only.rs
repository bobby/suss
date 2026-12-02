//! Async owned handles from a type-only provider without synchronous mappings.
//! A named async factory uses a canonical type-only resource provider, with no
//! synchronous callable mappings, including explicit Source close and consume.
use super::*;
const TYPES: &str = "test:async-owned-contexts/types@1.0.0";
const WIT: &str = r#"package test:async-owned-contexts@1.0.0;
interface types { resource marker; }
interface factory {
 use types.{marker as token};
 make:async func(value:u64,ticket:u32)->own<token>;
 relay:async func(value:own<token>,ticket:u32)->own<token>;
 consume:async func(value:own<token>,ticket:u32)->u64;
}
world api {
 import types;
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

fn compile(implicit_dependency: bool) -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    let schema = if implicit_dependency {
        WIT.replace(" import types;", "")
    } else {
        WIT.to_owned()
    };
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: ["make", "relay", "consume"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!("maker#{name}"),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty());
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    assert_eq!(resolve.worlds[world].imports.len(), 2);
    println!(
        "public-file-aot async-owned-type-only implicit-dependency={implicit_dependency} zero-sync-mappings=true named-maker=true canonical-type-provider={TYPES} compiler-source-sha256={}",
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
    assert_eq!(imports, vec!["maker".to_owned(), TYPES.to_owned()]);
    assert_eq!(exports, vec!["run".to_owned()]);
    bytes
}
fn linker() -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    linker
        .instance(TYPES)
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
    let mut maker = linker.instance("maker").unwrap();
    maker
        .func_wrap_concurrent("make", |accessor, (value, ticket): (u64, u32)| {
            let resource = accessor.with(|mut access| fresh(&mut access.as_context_mut(), value));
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
        })
        .unwrap();
    maker
        .func_wrap_concurrent(
            "relay",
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
            "consume",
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
fn named_async_factory_preserves_type_only_owner_identity_with_zero_sync_mappings() {
    for implicit_dependency in [false, true] {
        let original = compile(implicit_dependency);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("async-owned-type-only-implicit-{implicit_dependency}-observed-{observe}"),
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
            let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
            let run = instance
                .get_typed_func::<(u64, bool), (u64,)>(&mut store, "run")
                .unwrap();
            for scope in 0..16usize {
                let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
                let close = scope % 3 == 0;
                *trace.lock().unwrap() = Trace {
                    released: [10, 20, 30].into_iter().collect(),
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                match drive(run.call_async(&mut store, (value, close))) {
                    Ok((actual,)) => assert_eq!(actual, value),
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!(
                            "failed-type-only-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                            s.starts,
                            s.returned,
                            s.canonical_drops,
                            s.backing_drops,
                            s.io_drops,
                            s.live
                        );
                        panic!("async type-only ownership failed: {error:#}");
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
            }
            println!(
                "async-owned-type-only implicit-dependency={implicit_dependency} observed={observe} scopes=16 zero-sync-mappings=true named-maker=true canonical-type-only=true exact-physical-owner=true source-close-and-native-consume=true old-aliases-rejected=true initializer-authority-and-seal=true live=0 native-slots=1 lease-slots<=1-if-observed"
            );
        }
    }
}
