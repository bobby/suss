//! An incoming borrow remains scoped to its async export even when no async
//! canonical import supplies suspension or wakeup. The caller resolves Source
//! completions through synchronous exports while retaining its own resources.
use super::*;

const NO_ASYNC_API: &str = r#"package test:incoming-borrow@1.0.0;
interface storage { resource counter {
 constructor(value:u64);read:func()->u64;identity:func()->u32;
}}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:borrow<counter>,ticket:u32)->tuple<u32,u64>;
 export queued:func(ticket:u32)->bool;
 export release:func(ticket:u32)->bool;
 export retained:func(ticket:u32)->result<u64,string>;
}"#;
const NO_ASYNC_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def gates (atom {})) (def finished (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn retained [ticket]
 (try (suss.result/ok (host/read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn queued [ticket] (contains? @gates ticket))
(defn release [ticket]
 (if-let [gate (get @gates ticket)]
  (let [before (get @finished ticket) accepted (suss.async/resolve! gate true)]
   (when-not (and (false? before) (false? (get @finished ticket))
                  (false? (suss.async/resolve! gate false)))
    (throw "completion ran inline or settled twice"))
   accepted)
  false))
(defn run [owner ticket]
 (future
  (let [id (host/identity owner) value (host/read owner) gate (suss.async/completion)]
   (swap! held assoc ticket owner) (swap! finished assoc ticket false)
   (swap! gates assoc ticket gate)
   (when-not (and (rejected (fn [] (suss.resource/close! owner)))
                  (rejected (fn [] (suss.resource/await-borrows owner))))
    (throw "incoming view acquired ownership"))
   (try
    (when-not (true? (await gate)) (throw "first completion outcome changed"))
    (when-not (and (== id (host/identity owner)) (== value (host/read owner)))
     (throw "incoming physical identity changed"))
    (swap! finished assoc ticket true)
    (list id value)
    (finally
     (when-not (and (== id (host/identity owner)) (== value (host/read owner)))
      (throw "incoming view expired before Source cleanup"))
     (swap! gates dissoc ticket))))))"#;

fn compile_no_async_imports() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, NO_ASYNC_SOURCE).unwrap();
    std::fs::write(&wit, NO_ASYNC_API).unwrap();
    let options = AotOptions {
        exports: ["run", "queued", "release", "retained"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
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
    let package = resolve.push_str("api.wit", NO_ASYNC_API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual_imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for (name, function) in &resolve.interfaces[*id].functions {
                assert!(!function.kind.is_async());
                actual_imports.push(format!("{}#{name}", resolve.name_world_key(key)));
            }
        }
    }
    let mut mapped = options
        .imports
        .iter()
        .map(|x| x.0.clone())
        .collect::<Vec<_>>();
    actual_imports.sort();
    mapped.sort();
    assert_eq!(actual_imports, mapped);
    let run = resolve.worlds[world]
        .exports
        .values()
        .find_map(|item| match item {
            wit_parser::WorldItem::Function(f) if f.name == "run" => Some(f),
            _ => None,
        })
        .unwrap();
    assert_eq!(run.kind, wit_parser::FunctionKind::AsyncFreestanding);
    let wit_parser::Type::Id(id) = run.params[0].ty else {
        panic!("missing borrow")
    };
    assert!(matches!(
        resolve.types[id].kind,
        wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))
    ));
    println!(
        "public-file-aot incoming-borrow-no-async-imports selected-async-imports=0 selected-sync-imports=3 async-exports=1 complete-import-mappings=true compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}

#[test]
fn source_completions_keep_incoming_borrows_live_without_async_imports() {
    let original = compile_no_async_imports();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_NO_IMPORT_SCOPES")
        .map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-borrow-no-async-imports-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [STORAGE]
        );
        let drivers = if observe {
            super::super::driver_exports(&bytes)
        } else {
            vec![]
        };
        assert_eq!(drivers.len(), if observe { 1 } else { 0 });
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
        macro_rules! healthy { ($value:expr) => { match $value { Ok(value) => value, Err(error) => {
            drop(store);
            let state = trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            eprintln!("incoming-no-async-imports-failed-Store-consumed physical={:?} canonical={:?} live={:?}", state.backing_drops, state.canonical_drops, state.live);
            panic!("incoming Source completion failed after Store retirement: {error:#}");
        } } }; }
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let run = instance
            .get_typed_func::<(Resource<HostCounter>, u32), ((u32, u64),)>(&mut store, "run")
            .unwrap();
        let queued = instance
            .get_typed_func::<(u32,), (bool,)>(&mut store, "queued")
            .unwrap();
        let release = instance
            .get_typed_func::<(u32,), (bool,)>(&mut store, "release")
            .unwrap();
        let retained = instance
            .get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, "retained")
            .unwrap();
        for scope in 0..scopes {
            {
                let mut state = trace.lock().unwrap();
                assert!(state.live.is_empty());
                *state = Trace::default();
            }
            store.set_fuel(100_000_000).unwrap();
            let values = [
                [u64::MAX, (1 << 63) + 7, 9007199254740993, 0, 29][scope % 5],
                [
                    u64::MAX - 17,
                    (1 << 63) + 11,
                    9007199254740995,
                    1,
                    88,
                    1024,
                    57,
                ][scope % 7],
            ];
            let owners = [
                healthy!(fresh(&mut store.as_context_mut(), values[0])),
                healthy!(fresh(&mut store.as_context_mut(), values[1])),
            ];
            let reps = owners.each_ref().map(|owner| owner.rep());
            let expected = owners.each_ref().map(|handle| {
                let owner = store.data().table.get(handle).unwrap();
                (owner.id, owner.value, (&**owner as *const Counter) as usize)
            });
            let first = if scope % 2 == 0 { 10 } else { 20 };
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a =
                    pin!(run.call_concurrent(
                        accessor,
                        (Resource::<HostCounter>::new_borrow(reps[0]), 10)
                    ));
                let mut b =
                    pin!(run.call_concurrent(
                        accessor,
                        (Resource::<HostCounter>::new_borrow(reps[1]), 20)
                    ));
                let mut ready = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(a.as_mut(), cx)?;
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    if queued.call_concurrent(accessor, (10,)).await?.0
                        && queued.call_concurrent(accessor, (20,)).await?.0
                    {
                        ready = true;
                        break;
                    }
                }
                wasmtime::ensure!(ready, "both actual Source completions must be pending");
                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                for (ticket, value) in [(10, values[0]), (20, values[1])] {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (ticket,)).await?.0 == Ok(value),
                        "active borrowed view expired"
                    );
                }
                wasmtime::ensure!(
                    release.call_concurrent(accessor, (first,)).await?.0,
                    "first Source completion not accepted"
                );
                let index = usize::from(first == 20);
                let sibling = 1 - index;
                let last = 30 - first;
                let reply = if first == 10 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(
                    reply == (expected[index].0, values[index]),
                    "first exact result changed"
                );
                wasmtime::ensure!(
                    !queued.call_concurrent(accessor, (first,)).await?.0,
                    "finished Source completion retained"
                );
                wasmtime::ensure!(
                    !release.call_concurrent(accessor, (first,)).await?.0,
                    "completed call settled again"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (first,)).await?.0 == Err("expired".into()),
                    "completed view remained usable"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired view entered native read"
                );
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Ok(values[sibling]),
                    "target retirement expired sibling"
                );
                accessor.with(|mut access| {
                    let mut ctx = access.as_context_mut();
                    let owner = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(reps[index]))?;
                    wasmtime::ensure!(
                        (owner.id, owner.value, (&**owner as *const Counter) as usize)
                            == expected[index],
                        "physical caller owner changed"
                    );
                    let owner = ctx
                        .data_mut()
                        .table
                        .delete(Resource::<HostCounter>::new_own(reps[index]))?;
                    drop(owner);
                    ctx.gc(None)?;
                    Ok::<_, wasmtime::Error>(())
                })?;
                wasmtime::ensure!(
                    trace.lock().unwrap().live.len() == 1,
                    "caller disposal affected pending sibling"
                );
                wasmtime::ensure!(
                    queued.call_concurrent(accessor, (last,)).await?.0,
                    "sibling completion disappeared"
                );
                wasmtime::ensure!(
                    release.call_concurrent(accessor, (last,)).await?.0,
                    "sibling completion not accepted"
                );
                let reply = if last == 10 { a.await?.0 } else { b.await?.0 };
                wasmtime::ensure!(
                    reply == (expected[sibling].0, values[sibling]),
                    "sibling exact result changed"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Err("expired".into()),
                    "sibling borrowed view remained live"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired sibling entered native read"
                );
                accessor.with(|mut access| {
                    drop(
                        access
                            .get()
                            .table
                            .delete(Resource::<HostCounter>::new_own(reps[sibling]))?,
                    );
                    Ok::<_, wasmtime::Error>(())
                })?;
                Ok::<_, wasmtime::Error>(())
            }));
            healthy!(result);
            healthy!(store.gc(None));
            {
                let state = trace.lock().unwrap();
                assert!(
                    state.live.is_empty()
                        && state.canonical_drops.is_empty()
                        && state.io_drops.is_empty()
                        && state.polled.is_empty()
                );
                assert_eq!(state.backing_drops.len(), 2);
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                for name in &drivers {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "incoming-no-async-imports observed={observe} scope={scope} caller-physical-drops=2 source-completions=2 native-async-IO=0 pending-sibling-isolated=true expired-before-native=true live=0"
                );
            }
        }
        assert!(store.data().peak_rep <= 1);
        println!(
            "incoming-no-async-imports observed={observe} scopes={scopes} pairs={scopes} caller-physical-drops={} source-completions={} native-async-IO=0 canonical-owner-destructor-calls=0 checked-Pending-GC={} checked-return-GC={scopes} no-inline-or-duplicate-completion=true driver-queries-per-pair={} live=0 native-slots<=2",
            2 * scopes,
            2 * scopes,
            2 * scopes,
            drivers.len()
        );
    }
}
