//! Incoming views survive child cancellation and awaited cleanup; siblings remain independent.
use super::*;
const API_CANCEL: &str = r#"package test:incoming-borrow@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;
 read-async:async func(ticket:u32)->u64;}
}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:borrow<counter>,ticket:u32,cleanup:bool)->result<u64,string>;
 export run-alt:async func(owner:borrow<counter>,ticket:u32,cleanup:bool)->result<u64,string>;
 export retained:func(ticket:u32)->result<u64,string>;
 export cancel-task:func(ticket:u32)->tuple<bool,u32,u32>;
 export stage:func(ticket:u32)->u32;
}"#;
const SOURCE_CANCEL: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def tasks (atom {})) (def stages (atom {}))
(defn retained [ticket]
 (try (suss.result/ok (host/read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn stage [ticket] (get @stages ticket 0))
(defn cancel-task [ticket]
 (let [before (stage ticket) accepted (suss.async/cancel! (get @tasks ticket))]
  (list accepted before (stage ticket))))
(defn child [owner ticket cleanup]
 (future
  (let [value (host/read owner) id (host/identity owner) request (host/read-async owner ticket)]
   (try
    (let [answer (await request)]
     (when-not (== value answer) (throw "incoming cancellation body payload changed")) answer)
    (finally
     (suss.async/cancel! request)
     (swap! stages assoc ticket 1)
     (when cleanup
      (let [answer (await (host/read-async owner (+ ticket 100)))]
       (when-not (== answer value) (throw "incoming awaited cleanup changed payload"))))
     (when-not (and (== (host/read owner) value) (== (host/identity owner) id))
      (throw "incoming view expired during child cleanup"))
     (swap! stages assoc ticket 2))))))
(defn work [owner ticket cleanup]
 (future
  (swap! held assoc ticket owner) (swap! stages assoc ticket 0)
  (let [task (child owner ticket cleanup)]
   (swap! tasks assoc ticket task)
   (try (suss.result/ok (await task)) (catch :default error (suss.result/err "cancelled"))))))
(defn run [owner ticket cleanup] (work owner ticket cleanup))
(defn run-alt [owner ticket cleanup] (work owner ticket cleanup))"#;
fn compile_cancel() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE_CANCEL).unwrap();
    std::fs::write(&wit, API_CANCEL).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "retained", "cancel-task", "stage"]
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
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{STORAGE}#[method]counter.read-async"),
            source: Symbol::namespaced("host", "read-async"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API_CANCEL).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        match item {
            wit_parser::WorldItem::Interface { id, .. } => {
                for (name, f) in &resolve.interfaces[*id].functions {
                    imports.push(format!("{}#{name}", resolve.name_world_key(key)));
                    if f.kind.is_async() {
                        assert!(matches!(f.kind, wit_parser::FunctionKind::AsyncMethod(_)));
                    }
                }
            }
            wit_parser::WorldItem::Type { .. } => (),
            _ => panic!("unexpected selected import"),
        }
    }
    imports.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(imports, mapped);
    let mut exports = vec![];
    let mut borrowed_async = 0;
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected export")
        };
        exports.push(resolve.name_world_key(key));
        if f.kind.is_async() {
            assert!(matches!(
                f.kind,
                wit_parser::FunctionKind::AsyncFreestanding
            ));
            assert!(
                matches!(f.params[0].ty,wit_parser::Type::Id(id) if matches!(resolve.types[id].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
            );
            borrowed_async += 1;
        }
    }
    exports.sort();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(exports, mapped);
    assert_eq!(borrowed_async, 2);
    println!(
        "incoming-source-cancel complete-imports={imports:?} complete-exports={exports:?} borrowed-async=2 upstream-kind=true"
    );
    println!(
        "public-file-aot incoming-borrow-source-cancel compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
#[test]
fn incoming_child_cancellation_keeps_views_live_through_awaited_cleanup_and_expires_only_the_target()
 {
    let original = compile_cancel();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_CANCEL_SCOPES")
        .map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-borrow-source-cancel-observed-{observe}"),
            &bytes,
        );
        let drivers = if observe {
            super::super::driver_exports(&bytes)
        } else {
            vec![]
        };
        assert_eq!(drivers.len(), if observe { 2 } else { 0 });
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [STORAGE]
        );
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
        macro_rules! healthy {($r:expr)=>{match $r {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-incoming-cancel-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",s.starts,s.returned,s.canonical_drops,s.backing_drops,s.io_drops,s.live);panic!("incoming cancellation failure after whole Store retirement: {error:#}");}}};}
        store.set_fuel(100_000_000).unwrap();
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let run = instance
            .get_typed_func::<(Resource<HostCounter>, u32, bool), (Result<u64, String>,)>(
                &mut store, "run",
            )
            .unwrap();
        let alt = instance
            .get_typed_func::<(Resource<HostCounter>, u32, bool), (Result<u64, String>,)>(
                &mut store, "run-alt",
            )
            .unwrap();
        let retained = instance
            .get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, "retained")
            .unwrap();
        let cancel = instance
            .get_typed_func::<(u32,), ((bool, u32, u32),)>(&mut store, "cancel-task")
            .unwrap();
        let stage = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "stage")
            .unwrap();
        let journal = if observe {
            Some(
                instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap(),
            )
        } else {
            None
        };
        let mut pending_gc = 0;
        let mut cleanup_calls = 0;
        let mut shapes = [0usize; 8];
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let values = [
                [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5],
                [
                    u64::MAX - 17,
                    (1u64 << 63) + 11,
                    9007199254740995,
                    1,
                    88,
                    1024,
                    57,
                ][scope % 7],
            ];
            let a = healthy!(fresh(&mut store.as_context_mut(), values[0]));
            let b = healthy!(fresh(&mut store.as_context_mut(), values[1]));
            let reps = [a.rep(), b.rep()];
            let expected = [&a, &b].map(|h| {
                let o = store.data().table.get(h).unwrap();
                (o.id, o.value, (&**o as *const Counter) as usize)
            });
            let first = if scope % 2 == 0 { 10 } else { 20 };
            let index = usize::from(first == 20);
            let last = 30 - first;
            let sibling = 1 - index;
            let cleanup = scope % 4 < 2;
            let distinct = scope / 4 % 2 != 0;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(
                    accessor,
                    (
                        Resource::<HostCounter>::new_borrow(reps[0]),
                        10,
                        cleanup && first == 10
                    )
                ));
                let mut b = pin!((if distinct { &alt } else { &run }).call_concurrent(
                    accessor,
                    (
                        Resource::<HostCounter>::new_borrow(reps[1]),
                        20,
                        cleanup && first == 20
                    )
                ));
                std::future::poll_fn(|cx| {
                    async_owned_nested::require_pending(a.as_mut(), cx)?;
                    async_owned_nested::require_pending(b.as_mut(), cx)?;
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        if !(s.starts[&10] == expected[0]
                            && s.starts[&20] == expected[1]
                            && s.live.len() == 2
                            && s.canonical_drops.is_empty()
                            && s.backing_drops.is_empty())
                        {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "incoming cancel native identity/ownership changed",
                            )));
                        }
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                pending_gc += 1;
                for (t, v) in [(10, values[0]), (20, values[1])] {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (t,)).await?.0 == Ok(v),
                        "active view expired before Source cancellation"
                    );
                }
                wasmtime::ensure!(
                    cancel.call_concurrent(accessor, (first,)).await?.0 == (true, 0, 0),
                    "Source cancellation was refused or ran inline cleanup"
                );
                let (accepted, before, after) = cancel.call_concurrent(accessor, (first,)).await?.0;
                wasmtime::ensure!(
                    !accepted && before == after,
                    "duplicate cancellation changed first outcome or ran inline"
                );
                if cleanup {
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(a.as_mut(), cx)?;
                        async_owned_nested::require_pending(b.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&(first + 100)) && s.io_drops.contains(&first) {
                            if !(s.starts[&(first + 100)] == expected[index]
                                && s.live.len() == 2
                                && s.backing_drops.is_empty()
                                && s.canonical_drops.is_empty()
                                && !s.returned.contains(&first))
                            {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "awaited incoming cleanup changed ownership or canceled result",
                                )));
                            }
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    wasmtime::ensure!(
                        stage.call_concurrent(accessor, (first,)).await?.0 == 1,
                        "cleanup was not actually entered"
                    );
                    for (t, v) in [(first, values[index]), (last, values[sibling])] {
                        wasmtime::ensure!(
                            retained.call_concurrent(accessor, (t,)).await?.0 == Ok(v),
                            "view expired during awaited cleanup"
                        );
                    }
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    pending_gc += 1;
                    cleanup_calls += 1;
                    let mut s = trace.lock().unwrap();
                    s.released.insert(first + 100);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let answer = if first == 10 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                wasmtime::ensure!(
                    answer == Err("cancelled".into()),
                    "child cancellation did not preserve canceled first outcome"
                );
                wasmtime::ensure!(
                    stage.call_concurrent(accessor, (first,)).await?.0 == 2,
                    "incoming parent retired before child cleanup finished"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (first,)).await?.0 == Err("expired".into()),
                    "canceled target view survived canonical return"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired canceled view reached native read"
                );
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Ok(values[sibling]),
                    "target cancellation expired pending sibling"
                );
                if let Some(journal) = journal {
                    wasmtime::ensure!(
                        journal.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1,
                        "nested canceled/cleanup loans did not drain before target return"
                    );
                }
                accessor.with(|mut access| {
                    let ctx = access.as_context_mut();
                    let o = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(reps[index]))?;
                    wasmtime::ensure!(
                        (o.id, o.value, (&**o as *const Counter) as usize) == expected[index],
                        "callee changed caller backing"
                    );
                    let o = access
                        .get()
                        .table
                        .delete(Resource::<HostCounter>::new_own(reps[index]))?;
                    drop(o);
                    Ok::<_, wasmtime::Error>(())
                })?;
                {
                    let mut s = trace.lock().unwrap();
                    wasmtime::ensure!(
                        s.live.len() == 1
                            && s.backing_drops == [expected[index].0]
                            && s.canonical_drops.is_empty()
                            && !s.released.contains(&first),
                        "target disposal disturbed pending sibling or released canceled body"
                    );
                    s.released.insert(last);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let reply = if last == 10 { a.await?.0 } else { b.await?.0 };
                wasmtime::ensure!(
                    reply == Ok(values[sibling]),
                    "pending sibling outcome changed"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Err("expired".into()),
                    "sibling view did not expire"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired sibling entered native read"
                );
                accessor.with(|mut a| {
                    drop(
                        a.get()
                            .table
                            .delete(Resource::<HostCounter>::new_own(reps[sibling]))?,
                    );
                    Ok::<_, wasmtime::Error>(())
                })?;
                Ok::<_, wasmtime::Error>(())
            }));
            healthy!(result);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty() && s.canonical_drops.is_empty());
                assert_eq!(s.backing_drops.len(), 2);
                assert_eq!(
                    s.io_drops,
                    if cleanup {
                        vec![first, first + 100, last]
                    } else {
                        vec![first, last]
                    }
                );
                assert_eq!(
                    s.returned,
                    if cleanup {
                        vec![first + 100, last]
                    } else {
                        vec![last]
                    }
                );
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
                    if name == "canonical-stats" {
                        assert_eq!(n, 0)
                    } else if name == "async-ownership-stats" {
                        assert_eq!(n >> 32, bound)
                    } else {
                        assert!(n >> 32 <= bound)
                    }
                }
                for name in &drivers {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            assert!(store.data().peak_rep <= 1);
            shapes[index + 2 * usize::from(cleanup) + 4 * usize::from(distinct)] += 1;
        }
        assert!(shapes.iter().all(|n| *n >= 2));
        println!(
            "incoming-source-cancel observed={observe} scopes={scopes} caller-disposals={} native-IO={} awaited-cleanup={cleanup_calls} checked-Pending-GC={pending_gc} checked-return-GC={scopes} body-never-released=true target-expired-before-native=true sibling-Pending-after-target-disposal=true cancel-not-inline=true duplicate-false=true canonical-owner-destructors=0 shapes={shapes:?} live=0",
            2 * scopes,
            2 * scopes + cleanup_calls
        );
    }
}
