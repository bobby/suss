//! Incoming async views and Ready/unclaimed owned results retire independently.
//! Original Suss fixture, MIT OR Apache-2.0; extends imported-borrow result controls.
use super::*;
use sha2::{Digest, Sha256};
const API: &str = r#"package test:incoming-owned-results@1.0.0;
interface storage {
 resource counter {
  constructor(value:u64);read:func()->u64;identity:func()->u32;
  read-owned:async func(donor:own<counter>,ticket:u32)->own<counter>;
 }
}
world api {
 import storage;use storage.{counter};
 export retained:func(ticket:u32)->result<u64,string>;
 export run:async func(owner:borrow<counter>,donor:u64,ticket:u32,delayed:bool)->result<u64,string>;
 export run-alt:async func(owner:borrow<counter>,donor:u64,ticket:u32,delayed:bool)->result<u64,string>;
 export late-check:async func(ticket:u32)->bool;
 export status:func(ticket:u32)->u32;
 export cancel:func(ticket:u32)->tuple<bool,u32,u32>;
 export release:func(ticket:u32)->tuple<bool,u32,u32>;
}"#;
const MAIN: &str = "test:incoming-owned-results/storage@1.0.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def requests (atom {})) (def children (atom {})) (def gates (atom {}))
(def cancelled (atom #{})) (def finished (atom 0)) (def held (atom {}))
(defn retained [ticket] (try (suss.result/ok (host/read (get @held ticket))) (catch :default error (suss.result/err "expired"))))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn status [ticket] (if-let [request (get @requests ticket)] (suss.internal.async/status request) 0))
(defn cancel [ticket]
 (let [before @finished accepted (if-let [child (get @children ticket)] (suss.async/cancel! child) false)]
  (when accepted (swap! cancelled conj ticket)) (list accepted before @finished)))
(defn release [ticket]
 (let [before @finished accepted (if-let [gate (get @gates ticket)] (suss.async/resolve! gate nil) false)]
  (list accepted before @finished)))
(defn work [owner donor-value ticket delayed]
 (future
  (swap! held assoc ticket owner)
  (let [receiver-value (host/read owner) receiver-id (host/identity owner) donor (host/open donor-value)
        id (host/identity donor) request (host/read-owned owner donor ticket)]
   (swap! requests assoc ticket request)
   (try
    (when-not (rejected (fn [] (host/read donor))) (throw "borrowed method donor did not move"))
    (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "pending receiver allowed close"))
    (when delayed
     (let [gate (suss.async/completion)] (swap! gates assoc ticket gate) (await gate)))
    (let [returned (await request)]
     (try
      (when-not (and (== (host/read returned) donor-value) (== (host/identity returned) id)
                    (== (host/read owner) receiver-value)
                    (rejected (fn [] (host/read donor))))
       (throw "borrowed method changed returned physical donor or receiver"))
      donor-value
      (finally (suss.resource/close! returned))))
    (finally
     (when-not (== (status ticket) 1) (throw "cleanup requires the already Ready import"))
     (when (suss.async/cancel! request) (throw "cancelling Ready changed its outcome"))
     (when-not (and (== (host/read owner) receiver-value) (== (host/identity owner) receiver-id))
      (throw "incoming scope expired inside owning-result cleanup"))
     (swap! gates dissoc ticket)
     (swap! finished inc))))))
(defn invoke [receiver donor ticket delayed]
 (when (== ticket 1) (reset! finished 0) (reset! cancelled #{}))
 (let [child (work receiver donor ticket delayed)]
  (swap! children assoc ticket child)
  (future
   (try (suss.result/ok (await child))
    (catch :default error (if (contains? @cancelled ticket) (suss.result/err "cancelled") (suss.result/err (str "guard:" error))))
    (finally (swap! children dissoc ticket))))))
(defn run [receiver donor ticket delayed] (invoke receiver donor ticket delayed))
(defn run-alt [receiver donor ticket delayed] (invoke receiver donor ticket delayed))
(defn late-check [ticket]
 (future
  (try
   (let [returned (await (get @requests ticket))]
    (rejected (fn [] (host/read returned))))
   (catch :default error true))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        exports: [
            "run",
            "run-alt",
            "retained",
            "late-check",
            "status",
            "cancel",
            "release",
        ]
        .into_iter()
        .map(|n| (n.into(), Symbol::namespaced("app", n)))
        .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{MAIN}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{MAIN}#[method]counter.read-owned"),
            source: Symbol::namespaced("host", "read-owned"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual = vec![];
    let mut methods = 0;
    for (key, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for (name, f) in &resolve.interfaces[*id].functions {
                actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                if let wit_parser::FunctionKind::AsyncMethod(resource) = f.kind {
                    let wit_parser::Type::Id(receiver) = f.params[0].ty else {
                        panic!("implicit receiver is not a handle")
                    };
                    assert!(
                        matches!(resolve.types[receiver].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(id))if id==resource)
                    );
                    methods += 1;
                }
            }
        }
    }
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    actual.sort();
    mapped.sort();
    assert_eq!(actual, mapped);
    assert_eq!(methods, 1);
    let mut exports = vec![];
    let mut incoming = 0;
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected interface export")
        };
        exports.push(resolve.name_world_key(key));
        if matches!(f.name.as_str(), "run" | "run-alt") {
            assert_eq!(f.kind, wit_parser::FunctionKind::AsyncFreestanding);
            assert!(
                matches!(f.params[0].ty, wit_parser::Type::Id(id) if matches!(resolve.types[id].kind, wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
            );
            incoming += 1;
        }
    }
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    exports.sort();
    mapped.sort();
    assert_eq!(exports, mapped);
    assert_eq!(incoming, 2);
    println!(
        "public-file-aot incoming-ready-owned-result upstream-AsyncMethod=1 implicit-borrow-self=true incoming-async-borrowed=2 complete-mappings=true selected-paths={actual:?} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(API)
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
struct ReturningIo {
    ticket: u32,
    owner: Option<HostCounter>,
    borrower: u32,
    trace: Arc<Mutex<Trace>>,
    returned: bool,
}
impl Drop for ReturningIo {
    fn drop(&mut self) {
        let mut s = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.returned {
            assert!(
                s.live.contains_key(&self.borrower),
                "receiver died before the owning operation returned"
            );
        }
        s.io_drops.push(self.ticket);
    }
}
fn linker() -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut instance = linker.instance(MAIN).unwrap();
    instance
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
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    instance
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| Ok((fresh(&mut ctx, value)?,)),
        )
        .unwrap();
    instance
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "read receiver must be borrowed");
                let owner = ctx.data().table.get(&owner)?;
                ctx.data().trace.lock().unwrap().reads.push(owner.id);
                Ok((owner.value,))
            },
        )
        .unwrap();
    instance
        .func_wrap(
            "[method]counter.identity",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "identity receiver must be borrowed");
                Ok((ctx.data().table.get(&owner)?.id,))
            },
        )
        .unwrap();
    instance.func_wrap_concurrent("[method]counter.read-owned",|accessor,(receiver,donor,ticket):(Resource<HostCounter>,Resource<HostCounter>,u32)|{
        let prepared=accessor.with(|mut a|{
            wasmtime::ensure!(!receiver.owned()&&donor.owned(),"actual method must borrow receiver and own donor");
            let mut ctx=a.as_context_mut();let owner=ctx.data().table.get(&receiver)?;let physical=(owner.id,owner.value,(&**owner as *const Counter)as usize);let donor=ctx.data_mut().table.delete(donor)?;let donated=(donor.id,donor.value,(&*donor as *const Counter)as usize);wasmtime::ensure!(physical.0!=donated.0,"donor aliases borrowed receiver");let trace=ctx.data().trace.clone();{let mut s=trace.lock().unwrap();s.starts.insert(ticket*10,physical);s.starts.insert(ticket*10+1,donated);}ctx.gc(None)?;Ok::<_,wasmtime::Error>((physical,donor,trace))
        });
        Box::pin(async move {
            let(physical,donor,trace)=prepared?;let mut io=ReturningIo{ticket,owner:Some(donor),borrower:physical.0,trace:trace.clone(),returned:false};
            std::future::poll_fn(|cx|{
                let alive=accessor.with(|mut a|{let owner=a.get().table.get(&receiver)?;wasmtime::ensure!((owner.id,owner.value,(&**owner as *const Counter)as usize)==physical,"borrowed receiver changed while donor pending");Ok::<_,wasmtime::Error>(())});if let Err(error)=alive{return Poll::Ready(Err(error));}
                let mut s=trace.lock().unwrap();s.polled.insert(ticket);if s.released.contains(&ticket){Poll::Ready(Ok(()))}else{s.wakers.push(cx.waker().clone());Poll::Pending}
            }).await?;
            let donor=io.owner.take().unwrap();let expected={let s=trace.lock().unwrap();s.starts[&(ticket*10+1)]};wasmtime::ensure!((donor.id,donor.value,(&*donor as *const Counter)as usize)==expected,"owned donor changed across real Pending I/O");
            let returned=accessor.with(|mut a|{let mut ctx=a.as_context_mut();let r=ctx.data_mut().table.push(donor)?;ctx.data_mut().peak_rep=ctx.data().peak_rep.max(r.rep());ctx.gc(None)?;Ok::<_,wasmtime::Error>(r)})?;
            io.returned=true;trace.lock().unwrap().returned.push(ticket);drop(io);Ok((returned,))
        })
    }).unwrap();
    linker
}

async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}
#[test]
fn incoming_scopes_outlive_ready_owned_results_and_expire_after_claim_or_child_cancellation() {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_INCOMING_READY_OWN_SCOPES")
        .map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-ready-owned-result-observed-{observe}"),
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
        macro_rules! healthy{($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-incoming-ready-owned-result-Store-consumed starts={:?} returned={:?} backing={:?} canonical={:?} IO={:?} live={:?}",s.starts,s.returned,s.backing_drops,s.canonical_drops,s.io_drops,s.live);panic!("incoming-ready-owned-result control failed after Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        type Reply = Result<u64, String>;
        let run = instance
            .get_typed_func::<(Resource<HostCounter>, u64, u32, bool), (Reply,)>(&mut store, "run")
            .unwrap();
        let alt = instance
            .get_typed_func::<(Resource<HostCounter>, u64, u32, bool), (Reply,)>(
                &mut store, "run-alt",
            )
            .unwrap();
        let retained = healthy!(
            instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, "retained")
        );
        let status = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, "status")
            .unwrap();
        let cancel = instance
            .get_typed_func::<(u32,), ((bool, u32, u32),)>(&mut store, "cancel")
            .unwrap();
        let release = instance
            .get_typed_func::<(u32,), ((bool, u32, u32),)>(&mut store, "release")
            .unwrap();
        let late = instance
            .get_typed_func::<(u32,), (bool,)>(&mut store, "late-check")
            .unwrap();
        let leases = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "owned-result-stats")
                .unwrap()
        });
        let journal = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                .unwrap()
        });
        for scope in 0..scopes {
            {
                let mut s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                *s = Trace::default();
            }
            store.set_fuel(100_000_000).unwrap();
            let receiver = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let donor = [
                u64::MAX - 17,
                (1u64 << 63) + 11,
                9007199254740995,
                1,
                88,
                1024,
                57,
            ][scope % 7];
            let sibling_receiver = [7, 9007199254740997, u64::MAX - 31][scope % 3];
            let sibling_donor = [u64::MAX - 57, 9007199254741001, 17, (1u64 << 63) + 19][scope % 4];
            let cancel_target = scope % 2 == 0;
            let caller_a = healthy!(fresh(&mut store.as_context_mut(), receiver));
            let caller_b = healthy!(fresh(&mut store.as_context_mut(), sibling_receiver));
            let reps = [caller_a.rep(), caller_b.rep()];
            let expected = [&caller_a, &caller_b].map(|r| {
                let owner = store.data().table.get(r).unwrap();
                (owner.id, owner.value, (&**owner as *const Counter) as usize)
            });
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (Resource::<HostCounter>::new_borrow(reps[0]), donor, 1, true)));
                let mut b = pin!(
                    alt.call_concurrent(accessor, (Resource::<HostCounter>::new_borrow(reps[1]), sibling_donor, 2, false))
                );
                std::future::poll_fn(|cx| {
                    super::super::super::async_owned_nested::require_pending(a.as_mut(), cx)?;
                    super::super::super::async_owned_nested::require_pending(b.as_mut(), cx)?;
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&1) && s.polled.contains(&2) {
                        if s.live.len() != 4 || !s.backing_drops.is_empty() {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "both receiver/donor pairs must survive real Pending I/O",
                            )));
                        }
                        if !(s.starts[&10] == expected[0]
                            && s.starts[&11].1 == donor
                            && s.starts[&20] == expected[1]
                            && s.starts[&21].1 == sibling_donor)
                        {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "independently decoded wide values changed",
                            )));
                        }
                        s.released.insert(1);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                let mut ready = false;
                for _ in 0..1000 {
                    std::future::poll_fn(|cx| {
                        super::super::super::async_owned_nested::require_pending(a.as_mut(), cx)?;
                        super::super::super::async_owned_nested::require_pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    let source_ready = status.call_concurrent(accessor, (1,)).await?.0 == 1;
                    let native_ready = {
                        let s = trace.lock().unwrap();
                        s.io_drops == [1] && s.returned == [1]
                    };
                    let lease_ready = if let Some(leases) = leases {
                        // Rows are registered before handoff: A is Ready and
                        // unclaimed, while B still owns its Pending producer row.
                        leases.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 2
                    } else {
                        true
                    };
                    let loan_ready = if let Some(journal) = journal {
                        journal.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1
                    } else {
                        true
                    };
                    if source_ready && native_ready && lease_ready && loan_ready {
                        ready = true;
                        break;
                    }
                    yield_once().await;
                }
                wasmtime::ensure!(
                    ready,
                    "owning import must actually become Ready and remain unclaimed before control"
                );
                if let (Some(leases), Some(journal)) = (leases, journal) {
                    let rows = leases.call_concurrent(accessor, ()).await?.0;
                    let operations = journal.call_concurrent(accessor, ()).await?.0;
                    println!("incoming-ready-owned-result-ready scope={scope} cancel={cancel_target} lease-rows={} pending-operations={}", rows & 0xffff_ffff, operations & 0xffff_ffff);
                }
                {
                    let s = trace.lock().unwrap();
                    wasmtime::ensure!(
                        s.live.len() == 4 && s.backing_drops.is_empty() && !s.released.contains(&2),
                        "Ready unclaimed result or sibling was disposed early"
                    );
                }
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                wasmtime::ensure!(retained.call_concurrent(accessor,(1,)).await?.0==Ok(receiver) && retained.call_concurrent(accessor,(2,)).await?.0==Ok(sibling_receiver),"incoming scopes expired while owning result Ready/unclaimed");
                let (accepted, before, after) = if cancel_target {
                    cancel.call_concurrent(accessor, (1,)).await?.0
                } else {
                    release.call_concurrent(accessor, (1,)).await?.0
                };
                wasmtime::ensure!(
                    accepted && before == after && before == 0,
                    "Source cancellation/settlement must be accepted without inline cleanup"
                );
                let again = if cancel_target {
                    cancel.call_concurrent(accessor, (1,)).await?.0
                } else {
                    release.call_concurrent(accessor, (1,)).await?.0
                };
                wasmtime::ensure!(
                    !again.0 && again.1 == again.2,
                    "duplicate control must be a false no-op"
                );
                let target = a.await?.0;
                wasmtime::ensure!(
                    target
                        == if cancel_target {
                            Err("cancelled".into())
                        } else {
                            Ok(donor)
                        },
                    "wrong claimed/cancelled target outcome: {target:?}"
                );
                {
                    let s = trace.lock().unwrap();
                    let ids = [s.starts[&11].0];
                    let mut drops = s.backing_drops.clone();
                    drops.sort();
                    let mut expected = ids.to_vec();
                    expected.sort();
                    wasmtime::ensure!(
                        drops == expected
                            && s.live.len() == 3
                            && s.returned == [1]
                            && s.io_drops == [1]
                            && !s.released.contains(&2),
                        "target must retire only its owned donor while both caller owners remain alive and sibling Pending"
                    );
                }
                let reads_before = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(retained.call_concurrent(accessor,(1,)).await?.0==Err("expired".into()),"retired incoming target scope remained valid");
                wasmtime::ensure!(trace.lock().unwrap().reads.len()==reads_before,"expired incoming target reached Native read");
                wasmtime::ensure!(retained.call_concurrent(accessor,(2,)).await?.0==Ok(sibling_receiver),"target retirement expired sibling incoming view");
                accessor.with(|mut a| {let mut cx=a.as_context_mut();let caller=cx.data_mut().table.delete(Resource::<HostCounter>::new_own(reps[0]))?;
                    wasmtime::ensure!((caller.id,caller.value,(&*caller as *const Counter)as usize)==expected[0],"target caller backing changed after owning result retirement");drop(caller);cx.gc(None)})?;
                wasmtime::ensure!(
                    status.call_concurrent(accessor, (1,)).await?.0 == 1,
                    "retiring owned payload must preserve Ready future status"
                );
                let reads_before = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    late.call_concurrent(accessor, (1,)).await?.0,
                    "retired owned payload was resurrected by a later await"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads_before,
                    "retired owned payload reached native read"
                );
                if let Some(leases) = leases {
                    let rows = leases.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff;
                    wasmtime::ensure!(
                        rows == 1,
                        "only the sibling Pending producer row may remain after target retirement"
                    );
                    println!("incoming-ready-owned-result-target-retired scope={scope} cancel={cancel_target} lease-rows={rows}");
                }
                if let Some(journal) = journal {
                    wasmtime::ensure!(
                        journal.call_concurrent(accessor, ()).await?.0 & 0xffff_ffff == 1,
                        "sibling operation must remain rooted after target retirement"
                    );
                }
                {
                    let mut s = trace.lock().unwrap();
                    s.released.insert(2);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                wasmtime::ensure!(
                    b.await?.0 == Ok(sibling_donor),
                    "sibling physical donor changed"
                );
                let reads_before=trace.lock().unwrap().reads.len();
                wasmtime::ensure!(retained.call_concurrent(accessor,(2,)).await?.0==Err("expired".into()),"sibling incoming scope remained valid after return");
                wasmtime::ensure!(trace.lock().unwrap().reads.len()==reads_before,"expired sibling entered Native read");
                accessor.with(|mut a| {let mut cx=a.as_context_mut();let caller=cx.data_mut().table.delete(Resource::<HostCounter>::new_own(reps[1]))?;
                    wasmtime::ensure!((caller.id,caller.value,(&*caller as *const Counter)as usize)==expected[1],"sibling physical caller backing changed");drop(caller);cx.gc(None)})?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|r| r);
            healthy!(result);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let mut drops = s.backing_drops.clone();
                drops.sort();
                let mut ids = s.starts.values().map(|p| p.0).collect::<Vec<_>>();
                ids.sort();
                assert_eq!(drops, ids);
                let mut canonical = s.canonical_drops.clone();
                canonical.sort();
                let mut donated = vec![s.starts[&11].0, s.starts[&21].0];
                donated.sort();
                assert_eq!(
                    canonical, donated,
                    "callee may canonically destroy only owned donor results, never incoming caller owners"
                );
                assert_eq!(s.io_drops, [1, 2]);
                assert_eq!(s.returned, [1, 2]);
                assert!(s.live.is_empty());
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
                        assert_eq!(n, 0);
                    } else {
                        assert!(n >> 32 <= bound);
                    }
                }
                for name in [
                    "async-retirement-stats",
                    "async-retirement-stats-1",
                    "async-retirement-stats-2",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            assert!(store.data().peak_rep <= 3);
        }
        println!(
            "incoming-ready-owned-result observed={observe} scopes={scopes} pairs={scopes} native-operations={} backing-drops={} owning-results-ready-before-control=true incoming-scopes-live-while-Ready=true claim-and-cancel-alternate=true sibling-Pending-through-target-retirement=true caller-backing-disposed-after-scope-retirement=true late-claim-rejected-before-native=true expired-incoming-rejected-before-native=true checked-Pending-GC={} checked-return-GC={scopes} live=0 native-slots<=4",
            2 * scopes,
            4 * scopes,
            2 * scopes
        );
    }
}
