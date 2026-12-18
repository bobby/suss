//! Incoming async call scopes remain live through a nested pending borrow.
//! Caller-owned native backing must outlive callee retirement and its sibling.
use super::super::*;
const STORAGE: &str = "test:incoming-borrow/storage@1.0.0";
const API: &str = r#"package test:incoming-borrow@1.0.0;
interface storage {
 resource counter {
  constructor(value:u64);read:func()->u64;identity:func()->u32;
  read-async:async func(ticket:u32)->u64;
 }
}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:borrow<counter>,ticket:u32)->tuple<u32,u64>;
 export run-alt:async func(owner:borrow<counter>,ticket:u32)->tuple<u32,u64>;
 export retained:func(ticket:u32)->result<u64,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn retained [ticket]
 (try (suss.result/ok (host/read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn work [owner ticket]
 (future
  (swap! held assoc ticket owner)
  (let [id (host/identity owner) before (host/read owner)]
   (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "incoming view acquired ownership"))
    (when-not (rejected (fn [] (suss.resource/await-borrows owner))) (throw "incoming view acquired owner-only waiter API"))
   (let [answer (await (host/read-async owner ticket))]
    (when-not (and (== before answer) (== before (host/read owner)) (== id (host/identity owner)))
     (throw "incoming borrow changed across suspension"))
    (list id answer)))))
(defn run [owner ticket] (work owner ticket))
(defn run-alt [owner ticket] (work owner ticket))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "retained"]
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
    println!(
        "public-file-aot incoming-borrow-lifetime compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
struct BorrowIo {
    ticket: u32,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for BorrowIo {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .io_drops
            .push(self.ticket);
    }
}
fn linker() -> Linker<State> {
    linker_for(STORAGE)
}
fn linker_for(provider: &str) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut storage = linker.instance(provider).unwrap();
    storage
        .resource(
            "counter",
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
                Ok(())
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| Ok((fresh(&mut ctx, value)?,)),
        )
        .unwrap();
    storage
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (handle,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!handle.owned(), "read must borrow its actual receiver");
                let owner = ctx.data().table.get(&handle)?;
                ctx.data().trace.lock().unwrap().reads.push(owner.id);
                Ok((owner.value,))
            },
        )
        .unwrap();
    storage
        .func_wrap(
            "[method]counter.identity",
            |ctx: StoreContextMut<'_, State>, (handle,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!handle.owned(), "identity must borrow its actual receiver");
                Ok((ctx.data().table.get(&handle)?.id,))
            },
        )
        .unwrap();
    storage
        .func_wrap_concurrent(
            "[method]counter.read-async",
            |accessor, (handle, ticket): (Resource<HostCounter>, u32)| {
                let prepared = accessor.with(|mut access| {
                    wasmtime::ensure!(
                        !handle.owned(),
                        "nested asynchronous call must actually borrow"
                    );
                    let owner = access.get().table.get(&handle)?;
                    let physical = (owner.id, owner.value, (&**owner as *const Counter) as usize);
                    let trace = access.get().trace.clone();
                    trace.lock().unwrap().starts.insert(ticket, physical);
                    Ok::<_, wasmtime::Error>((physical, trace))
                });
                Box::pin(async move {
                    let (physical, trace) = prepared?;
                    let io = BorrowIo {
                        ticket,
                        trace: trace.clone(),
                    };
                    std::future::poll_fn(|cx| {
                        let alive = accessor.with(|mut access| {
                            let owner = access.get().table.get(&handle)?;
                            Ok::<_, wasmtime::Error>((
                                owner.id,
                                owner.value,
                                (&**owner as *const Counter) as usize,
                            ))
                        });
                        match alive {
                            Err(error) => return Poll::Ready(Err(error)),
                            Ok(actual) => {
                                if actual != physical {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "incoming borrowed physical owner changed",
                                    )));
                                }
                            }
                        }
                        let mut state = trace.lock().unwrap();
                        state.polled.insert(ticket);
                        if state.released.contains(&ticket) {
                            Poll::Ready(Ok(()))
                        } else {
                            state.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    trace.lock().unwrap().returned.push(ticket);
                    drop(io);
                    Ok((physical.1,))
                })
            },
        )
        .unwrap();
    storage
        .func_wrap_concurrent(
            "[method]counter.inspect",
            |_, (_, _): (Resource<HostCounter>, u32)| {
                Box::pin(async {
                    Err::<((u32, u64),), _>(wasmtime::Error::msg(
                        "unused imported inspect entered native provider",
                    ))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn incoming_views_survive_nested_pending_borrows_and_expire_without_owning_the_caller() {
    execute_lifetimes(compile(), false, STORAGE);
}
fn execute_lifetimes(original: Vec<u8>, methods: bool, provider: &str) {
    let canonical = provider == STORAGE;
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_SCOPES")
        .map_or(10_000usize, |value| value.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!(
                "incoming-borrow-{}lifetime-observed-{observe}",
                if methods {
                    format!("method-canonical-{canonical}-")
                } else {
                    String::new()
                }
            ),
            &bytes,
        );
        let drivers = if observe {
            super::driver_exports(&bytes)
        } else {
            vec![]
        };
        assert_eq!(
            drivers.len(),
            if observe {
                if methods { 4 } else { 2 }
            } else {
                0
            }
        );
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [provider]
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
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($r:expr)=>{match $r {Ok(value)=>value,Err(error)=>{drop(store);let state=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);eprintln!("incoming-borrow-failed-Store-consumed live={:?} returned={:?} IO={:?} physical={:?} canonical={:?}",state.live,state.returned,state.io_drops,state.backing_drops,state.canonical_drops);panic!("incoming borrow failed after Store retirement: {error:#}")}}};}
        let instance = healthy!(drive(
            linker_for(provider).instantiate_async(&mut store, &component)
        ));
        let (run, alt) = if methods {
            let service = instance
                .get_export_index(&mut store, None, "service")
                .unwrap();
            let mirror = instance
                .get_export_index(&mut store, None, "mirror")
                .unwrap();
            let run = instance
                .get_export_index(&mut store, Some(&service), "[method]counter.inspect")
                .unwrap();
            let alt = instance
                .get_export_index(&mut store, Some(&mirror), "[method]counter.inspect")
                .unwrap();
            (
                instance
                    .get_typed_func::<(Resource<HostCounter>, u32), ((u32, u64),)>(&mut store, run)
                    .unwrap(),
                instance
                    .get_typed_func::<(Resource<HostCounter>, u32), ((u32, u64),)>(&mut store, alt)
                    .unwrap(),
            )
        } else {
            (
                instance
                    .get_typed_func::<(Resource<HostCounter>, u32), ((u32, u64),)>(
                        &mut store, "run",
                    )
                    .unwrap(),
                instance
                    .get_typed_func::<(Resource<HostCounter>, u32), ((u32, u64),)>(
                        &mut store, "run-alt",
                    )
                    .unwrap(),
            )
        };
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
            let a = healthy!(fresh(&mut store.as_context_mut(), values[0]));
            let b = healthy!(fresh(&mut store.as_context_mut(), values[1]));
            let reps = [a.rep(), b.rep()];
            let expected = [&a, &b].map(|handle| {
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
                    pin!((if scope % 4 < 2 { &run } else { &alt }).call_concurrent(
                        accessor,
                        (Resource::<HostCounter>::new_borrow(reps[1]), 20)
                    ));
                std::future::poll_fn(|cx| {
                    async_owned_nested::require_pending(a.as_mut(), cx)?;
                    async_owned_nested::require_pending(b.as_mut(), cx)?;
                    let state = trace.lock().unwrap();
                    if state.polled.len() == 2 {
                        if state.starts[&10] != expected[0] || state.starts[&20] != expected[1] {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "native physical receiver differs from actual caller owner",
                            )));
                        }
                        if state.live.len() != 2
                            || !state.backing_drops.is_empty()
                            || !state.canonical_drops.is_empty()
                        {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "callee acquired/destroyed caller ownership",
                            )));
                        }
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    } else {
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                for (ticket, value) in [(10, values[0]), (20, values[1])] {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (ticket,)).await?.0 == Ok(value),
                        "active scope expired while native call Pending"
                    );
                }
                {
                    let mut state = trace.lock().unwrap();
                    state.released.insert(first);
                    for w in state.wakers.drain(..) {
                        w.wake();
                    }
                }
                let reply = if first == 10 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                let index = usize::from(first == 20);
                wasmtime::ensure!(
                    reply == (expected[index].0, values[index]),
                    "target exact result changed"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (first,)).await?.0 == Err("expired".into()),
                    "completed incoming view remained usable"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired view reached native read"
                );
                let last = 30 - first;
                let sibling = 1 - index;
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Ok(values[sibling]),
                    "target scope expiration also expired Pending sibling"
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
                        "callee changed actual caller owner"
                    );
                    let owner = ctx
                        .data_mut()
                        .table
                        .delete(Resource::<HostCounter>::new_own(reps[index]))?;
                    drop(owner);
                    ctx.gc(None)?;
                    Ok::<_, wasmtime::Error>(())
                })?;
                {
                    let mut state = trace.lock().unwrap();
                    wasmtime::ensure!(
                        state.live.len() == 1
                            && state.io_drops == [first]
                            && state.canonical_drops.is_empty(),
                        "target retirement affected sibling or caller destructor"
                    );
                    state.released.insert(last);
                    for w in state.wakers.drain(..) {
                        w.wake();
                    }
                }
                let reply = if last == 10 { a.await?.0 } else { b.await?.0 };
                wasmtime::ensure!(
                    reply == (expected[sibling].0, values[sibling]),
                    "sibling exact result changed"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained.call_concurrent(accessor, (last,)).await?.0 == Err("expired".into()),
                    "sibling view escaped its completed scope"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired sibling reached native read"
                );
                accessor.with(|mut access| {
                    let owner = access
                        .get()
                        .table
                        .delete(Resource::<HostCounter>::new_own(reps[sibling]))?;
                    drop(owner);
                    Ok::<_, wasmtime::Error>(())
                })?;
                Ok::<_, wasmtime::Error>(())
            }));
            healthy!(result);
            healthy!(store.gc(None));
            {
                let state = trace.lock().unwrap();
                assert!(state.live.is_empty() && state.canonical_drops.is_empty());
                assert_eq!(state.backing_drops.len(), 2);
                assert_eq!(state.returned, vec![first, 30 - first]);
                assert_eq!(state.io_drops, state.returned);
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    // Each selected async import owns one fixed 64-slot journal;
                    // the private group observation sums capacities and roots.
                    ("async-ownership-stats", 64 * if methods { 2 } else { 1 }),
                    ("owned-result-stats", 2),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    if scope == 0 {
                        println!(
                            "incoming-borrow-counter methods={methods} canonical={canonical} name={name} live={} high-word={} expected-bound={bound}",
                            n & 0xffff_ffff,
                            n >> 32
                        );
                    }
                    assert_eq!(n & 0xffff_ffff, 0, "{name}: live state did not retire");
                    if name == "async-ownership-stats" {
                        assert_eq!(n >> 32, bound, "exact fixed journal capacity");
                    } else {
                        assert!(
                            n >> 32 <= bound,
                            "{name}: high word {} exceeds {bound}",
                            n >> 32
                        );
                    }
                }
                for name in &drivers {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
        }
        assert!(store.data().peak_rep <= 1);
        println!(
            "incoming-borrow-lifetime methods={methods} canonical={canonical} observed={observe} scopes={scopes} pairs={scopes} caller-physical-drops={} native-IO={} checked-Pending-GC={} checked-return-GC={scopes} borrowed-forwarding=true owner-only-waiter-API-rejected=true same-and-distinct-export-rows=true caller-ownership-preserved=true target-sibling-scopes-independent=true expired-before-native=true canonical-owner-destructor-calls=0 incoming-driver-queries-per-pair={} live=0 native-slots<=2",
            2 * scopes,
            2 * scopes,
            2 * scopes,
            drivers.len()
        );
    }
}

#[path = "async_borrowed_export_no_imports.rs"]
mod no_imports;

#[path = "async_borrowed_export_methods.rs"]
mod methods;

#[path = "async_borrowed_export_nested.rs"]
mod nested;

#[path = "async_borrowed_export_cancel.rs"]
mod source_cancel;

#[path = "async_borrowed_export_event6.rs"]
mod event6;

#[path = "async_borrowed_export_own_result.rs"]
mod own_result;

#[path = "async_borrowed_export_ready_owned.rs"]
mod ready_owned;
