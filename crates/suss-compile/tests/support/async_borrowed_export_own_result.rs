//! Borrowed incoming views cannot be promoted into owning asynchronous results.
use super::*;
const OWN_API: &str = r#"package test:incoming-borrow@1.0.0;
interface storage {resource counter {constructor(value:u64);read:func()->u64;}}
world api {
 import storage;use storage.{counter};
 export safe:async func(owner:borrow<counter>)->own<counter>;
 export leak:async func(owner:borrow<counter>)->own<counter>;
 export try-leak:async func(owner:borrow<counter>)->result<own<counter>,string>;
 export hold:async func(owner:borrow<counter>)->u64;
 export queued:func()->bool;
}"#;
const OWN_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gate (atom nil))
(defn queued [] (and (not (nil? @gate)) (== (suss.internal.async/status @gate) 0)))
(defn safe [owner] (future (host/open (host/read owner))))
(defn leak [owner] (future (host/read owner) owner))
(defn try-leak [owner] (future (host/read owner) (suss.result/ok owner)))
(defn hold [owner]
 (future (let [pending (suss.async/completion)] (reset! gate pending) (await pending) (host/read owner))))"#;
fn compile_own() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, OWN_SOURCE).unwrap();
    std::fs::write(&wit, OWN_API).unwrap();
    let options = AotOptions {
        exports: ["safe", "leak", "try-leak", "hold", "queued"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{STORAGE}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", OWN_API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        match item {
            wit_parser::WorldItem::Interface { id, .. } => {
                for (name, f) in &resolve.interfaces[*id].functions {
                    assert!(!f.kind.is_async());
                    imports.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
            wit_parser::WorldItem::Type { .. } => (),
            _ => panic!("unexpected import"),
        }
    }
    imports.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(imports, mapped);
    let mut exports = vec![];
    let mut borrowed = 0;
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected export")
        };
        if f.kind.is_async() {
            assert!(matches!(
                f.kind,
                wit_parser::FunctionKind::AsyncFreestanding
            ));
            assert!(
                matches!(f.params[0].ty,wit_parser::Type::Id(id)if matches!(resolve.types[id].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
            );
            borrowed += 1;
        }
        exports.push(resolve.name_world_key(key));
    }
    assert_eq!(borrowed, 4);
    exports.sort();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(exports, mapped);
    println!(
        "public-file-aot incoming-own-result imports={imports:?} exports={exports:?} borrowed-async=4 compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn resource_check_index(bytes: &[u8]) -> u32 {
    let (mut depth, mut found) = (0, None);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                for item in wasmparser::Parser::new(0)
                    .parse_all(&bytes[unchecked_range.start as usize..unchecked_range.end as usize])
                {
                    if let wasmparser::Payload::ExportSection(exports) = item.unwrap() {
                        for export in exports {
                            let export = export.unwrap();
                            if export.name == "\0suss.resource.adapter.check" {
                                assert!(found.replace(export.index).is_none());
                            }
                        }
                    }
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
    found.unwrap()
}
#[test]
fn incoming_views_cannot_return_as_owners_but_new_owners_can() {
    let original = compile_own();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("incoming-own-result-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let check_index = resource_check_index(&bytes);
        // Defined positive control: a distinct unscoped owner can be returned.
        {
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
            macro_rules! healthy {
                ($r:expr) => {
                    match $r {
                        Ok(v) => v,
                        Err(error) => {
                            drop(store);
                            panic!("safe owning result failed after Store retirement: {error:#}")
                        }
                    }
                };
            }
            let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
            let caller = healthy!(fresh(&mut store.as_context_mut(), u64::MAX));
            let rep = caller.rep();
            let safe = instance
                .get_typed_func::<(Resource<HostCounter>,), (Resource<HostCounter>,)>(
                    &mut store, "safe",
                )
                .unwrap();
            let returned = healthy!(drive(
                safe.call_async(&mut store, (Resource::<HostCounter>::new_borrow(rep),))
            ))
            .0;
            assert!(returned.owned());
            let first = store.data().table.get(&caller).unwrap();
            let second = store.data().table.get(&returned).unwrap();
            assert_eq!(first.value, second.value);
            assert_ne!(first.id, second.id);
            assert_ne!(
                (&**first as *const Counter) as usize,
                (&**second as *const Counter) as usize
            );
            drop(healthy!(store.data_mut().table.delete(returned)));
            drop(healthy!(store.data_mut().table.delete(caller)));
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            assert_eq!(trace.lock().unwrap().backing_drops, [2, 1]);
            assert!(trace.lock().unwrap().canonical_drops.is_empty());
            if observe {
                for name in super::super::driver_exports(&bytes) {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            println!(
                "incoming-own-result-safe observed={observe} caller-backings=1 new-owner-results=1 caller-disposals=2 callee-canonical-destructors=0"
            );
        }
        for nested in [false, true] {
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
            let instance = match drive(linker().instantiate_async(&mut store, &component)) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("own-result setup Store consumed: {error:#}")
                }
            };
            let caller = match fresh(&mut store.as_context_mut(), u64::MAX) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("caller setup Store consumed: {error:#}")
                }
            };
            let sibling = match fresh(&mut store.as_context_mut(), (1u64 << 63) + 7) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("sibling setup Store consumed: {error:#}")
                }
            };
            let reps = [caller.rep(), sibling.rep()];
            let hold = instance
                .get_typed_func::<(Resource<HostCounter>,), (u64,)>(&mut store, "hold")
                .unwrap();
            let queued = instance
                .get_typed_func::<(), (bool,)>(&mut store, "queued")
                .unwrap();
            let direct = instance
                .get_typed_func::<(Resource<HostCounter>,), (Resource<HostCounter>,)>(
                    &mut store, "leak",
                )
                .unwrap();
            let result=instance.get_typed_func::<(Resource<HostCounter>,),(Result<Resource<HostCounter>,String>,)>(&mut store,"try-leak").unwrap();
            let outcome = drive(store.run_concurrent(async |accessor| {
                let mut pending = pin!(
                    hold.call_concurrent(accessor, (Resource::<HostCounter>::new_borrow(reps[1]),))
                );
                let mut active = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(pending.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    if queued.call_concurrent(accessor, ()).await?.0 {
                        active = true;
                        break;
                    }
                }
                wasmtime::ensure!(active, "unrelated Source completion never became Pending");
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                if nested {
                    let _ = result
                        .call_concurrent(accessor, (Resource::<HostCounter>::new_borrow(reps[0]),))
                        .await?;
                } else {
                    let _ = direct
                        .call_concurrent(accessor, (Resource::<HostCounter>::new_borrow(reps[0]),))
                        .await?;
                }
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|v| v);
            // An ABI error is observed only after the entire Store is consumed.
            drop(store);
            let error = outcome.expect_err("incoming view was incorrectly returned as an owner");
            let message = format!("{error:#}");
            assert!(
                message.contains("uncaught exception propagated out of component"),
                "wrong owning-result ABI failure: {message}"
            );
            let backtrace = error
                .downcast_ref::<wasmtime::WasmBacktrace>()
                .expect("owning-result error lost its native backtrace");
            let first = backtrace.frames().first().unwrap();
            assert_eq!(
                first.func_index(),
                check_index,
                "failure bypassed the actual resource guard"
            );
            assert!(
                first
                    .module()
                    .exports()
                    .any(|export| export.name() == "\0suss.resource.adapter.check"),
                "wrong core module in resource guard failure"
            );
            let s = trace.lock().unwrap();
            let mut backing = s.backing_drops.clone();
            backing.sort();
            assert_eq!(backing, [1, 2]);
            assert!(s.canonical_drops.is_empty() && s.live.is_empty() && s.io_drops.is_empty());
            assert_eq!(s.reads, [1]);
            println!(
                "incoming-own-result-rejected observed={observe} nested={nested} sibling-Pending=true no-caller-canonical-destructor=true Store-backings={backing:?} resource-guard-function={check_index} error={message}"
            );
        }
    }
}
