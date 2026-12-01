//! Distinct native nominal types and an actually expired incoming borrow.
use super::*;
#[path = "async_allocation_attempts.rs"]
mod attempts;
const MAIN: &str = "test:borrowed-arguments/storage@1.0.0";
const API: &str = r#"package test:borrowed-arguments@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;}
 record view {owner:borrow<counter>,wide:u64,label:string}
 mixed:async func(taken:option<own<counter>>,views:list<view>,ticket:u32)->tuple<u64,string>;
}
interface other {resource counter {constructor(value:u64);read:func()->u64;}}
world api {
 import storage;import foreign:other;use storage.{counter};
 export remember:func(value:borrow<counter>)->bool;
 export echo-owned:func(value:own<counter>)->own<counter>;
 export run:async func(value:u64,label:string,mode:u32,invalid:bool)->tuple<u64,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom nil))
(def moved (atom nil))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn echo-owned [owner] (host/read owner) (reset! moved owner) owner)
(defn remember [borrowed]
 (when-not (rejected (fn [] (host/read @moved))) (throw "synchronous own return revived its Source alias"))
 (host/read borrowed) (reset! held borrowed) true)
(defn reject-nominal [owner donor foreign value label mode before]
 (let [view {:owner (if (== mode 0) foreign owner) :wide value :label label}
       taken (if (== mode 1) [:some foreign] (if before [:some donor] [:none]))]
  (when-not (rejected (fn [] (host/mixed taken [view view] 900)))
   (throw "foreign nominal owner entered the main provider"))))
(defn reject-expired [value label]
 (when-not (rejected (fn [] (host/read @held))) (throw "escaped borrow was still synchronously readable"))
 (when-not (rejected (fn [] (suss.resource/await-borrows @held))) (throw "escaped borrow became an owned waiter"))
 (when-not
  (rejected (fn [] (host/mixed [:none] [{:owner @held :wide value :label label}] 900)))
  (throw "escaped borrow entered a pending import")))
(defn run [value label mode invalid]
 (future
  (let [owner (host/open value) donor (host/open value) foreign (host/foreign-open value)
        view {:owner owner :wide value :label label}]
   (try
    (when invalid
     (reject-nominal owner donor foreign value label mode true)
     (reject-expired value label))
    (when-not (and (== (host/read owner) value) (== (host/read donor) value)
                   (== (host/foreign-read foreign) value))
     (throw "invalid call changed an earlier nominal owner"))
    (let [request (host/mixed [:some donor] [view view] 10)]
     (when-not (rejected (fn [] (host/read donor))) (throw "valid donor failed to move"))
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "valid loan permitted early close"))
     (let [reply (await request)]
      (when invalid
       (reject-nominal owner donor foreign value label mode false)
       (reject-expired value label))
      (when-not (and (== (nth reply 0) value) (= (nth reply 1) label)
                    (== (host/read owner) value) (== (host/foreign-read foreign) value))
       (throw "nominal guard changed an exact valid result"))
      reply))
    (finally
     (await (suss.resource/await-borrows owner))
     (suss.resource/close! foreign)
     (suss.resource/close! owner))))))"#;

struct ForeignCounter(HostCounter);
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        exports: ["run", "remember", "echo-owned"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            (format!("{MAIN}#[constructor]counter"), "open"),
            (format!("{MAIN}#[method]counter.read"), "read"),
            ("foreign#[constructor]counter".into(), "foreign-open"),
            ("foreign#[method]counter.read".into(), "foreign-read"),
        ]
        .into_iter()
        .map(|(path, name)| (path, Symbol::namespaced("host", name)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{MAIN}#mixed"),
            source: Symbol::namespaced("host", "mixed"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for name in resolve.interfaces[*id].functions.keys() {
                actual.push(format!("{}#{name}", resolve.name_world_key(key)));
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
    println!(
        "public-file-aot borrowed-nominal selected-paths={actual:?} actual-sync-borrowed-export=remember compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
pub(super) fn linker() -> Linker<State> {
    let mut linker = super::arguments::linker(true);
    let mut foreign = linker.instance("foreign").unwrap();
    foreign
        .resource(
            "counter",
            ResourceType::host::<ForeignCounter>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                let owner = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<ForeignCounter>::new_own(rep))?;
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(owner.0.id);
                drop(owner);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    foreign
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                let owner = fresh(&mut ctx, value)?;
                let backing = ctx.data_mut().table.delete(owner)?;
                let resource = ctx.data_mut().table.push(ForeignCounter(backing))?;
                ctx.data_mut().peak_rep = ctx.data().peak_rep.max(resource.rep());
                Ok((resource,))
            },
        )
        .unwrap();
    foreign
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<ForeignCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "foreign receiver must be actually borrowed");
                Ok((ctx.data().table.get(&owner)?.0.value,))
            },
        )
        .unwrap();
    linker
}

#[test]
fn distinct_nominal_owners_and_expired_incoming_borrows_reject_in_active_async_tasks() {
    check(false);
}
#[test]
fn nominal_and_expired_borrow_rejections_add_no_transfer_allocator_entries() {
    check(true);
}
fn check(counted: bool) {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, production) in [(false, original), (true, observed)] {
        let label = format!("borrowed-nominal-counted-{counted}-observed-{observe}");
        artifact(&(label.clone() + "-production"), &production);
        let bytes = if counted {
            attempts::instrument_canonical_allocator(&attempts::instrument_import(
                &production,
                0,
                "borrowed-frame-attempts",
            ))
        } else {
            production
        };
        if counted {
            artifact(&(label + "-executed"), &bytes);
        }
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<BTreeSet<_>>(),
            [MAIN, "foreign"].into_iter().collect::<BTreeSet<_>>()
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
        macro_rules! healthy {($r:expr)=>{match $r {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-borrowed-nominal-store-consumed entries={:?} starts={:?} backing={:?} io={:?} live={:?}",s.reads,s.starts,s.backing_drops,s.io_drops,s.live);panic!("nominal/expired borrowed control failed after Store retirement: {error:#}");}}};}
        store.set_fuel(100_000_000).unwrap();
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let remember = instance
            .get_typed_func::<(Resource<HostCounter>,), (bool,)>(&mut store, "remember")
            .unwrap();
        let echo = instance
            .get_typed_func::<(Resource<HostCounter>,), (Resource<HostCounter>,)>(
                &mut store,
                "echo-owned",
            )
            .unwrap();
        let run = instance
            .get_typed_func::<(u64, String, u32, bool), ((u64, String),)>(&mut store, "run")
            .unwrap();
        let counters = if counted {
            Some(
                ["canonical-allocation-attempts", "borrowed-frame-attempts"].map(|name| {
                    instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap()
                }),
            )
        } else {
            None
        };
        let mut control_delta = None;
        for scope in 0..scopes {
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let label = format!("nominal-{} λ\u{0}🦀", scope % 7);
            let mode = (scope % 2) as u32;
            for invalid in [false, true] {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let first = store.data().next;
                let native = healthy!(fresh(&mut store.as_context_mut(), value));
                let before_native = {
                    let owner = store.data().table.get(&native).unwrap();
                    (owner.id, owner.value, (&**owner as *const Counter) as usize)
                };
                let native = healthy!(drive(echo.call_async(&mut store, (native,)))).0;
                assert!(native.owned());
                {
                    let owner = store.data().table.get(&native).unwrap();
                    assert_eq!(
                        (owner.id, owner.value, (&**owner as *const Counter) as usize),
                        before_native
                    );
                }
                assert!(
                    healthy!(drive(remember.call_async(
                        &mut store,
                        (Resource::<HostCounter>::new_borrow(native.rep()),)
                    )))
                    .0
                );
                healthy!(store.gc(None));
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(s.live.len(), 1);
                    assert!(
                        s.canonical_drops.is_empty()
                            && s.backing_drops.is_empty()
                            && s.reads.is_empty()
                    );
                }
                let mut before = [0; 2];
                if let Some(counters) = &counters {
                    for (i, counter) in counters.iter().enumerate() {
                        before[i] = healthy!(drive(counter.call_async(&mut store, ()))).0;
                    }
                }
                let result=drive(store.run_concurrent(async |accessor|{
                    let mut call=pin!(run.call_concurrent(accessor,(value,label.clone(),mode,invalid)));
                    std::future::poll_fn(|cx|{
                        super::super::async_owned_nested::require_pending(call.as_mut(),cx)?;
                        let mut s=trace.lock().unwrap();
                        if s.polled.contains(&10){
                            if !(s.reads==[1010] && s.starts.len()==1 && s.starts[&10].0==first+1 && s.live.len()==4 && s.backing_drops.is_empty()){
                                return Poll::Ready(Err(wasmtime::Error::msg("nominal/expired rejection entered native or changed an earlier owner")));
                            }
                            Poll::Ready(Ok::<_,wasmtime::Error>(()))
                        }else{s.wakers.push(cx.waker().clone());Poll::Pending}
                    }).await?;
                    accessor.with(|mut a|a.as_context_mut().gc(None))?;
                    {let mut s=trace.lock().unwrap();s.released.insert(10);for w in s.wakers.drain(..){w.wake();}}
                    call.await
                })).and_then(|r|r);
                assert_eq!(healthy!(result).0, (value, label.clone()));
                if let Some(counters) = &counters {
                    let mut after = [0; 2];
                    for (i, counter) in counters.iter().enumerate() {
                        after[i] = healthy!(drive(counter.call_async(&mut store, ()))).0;
                    }
                    let delta = std::array::from_fn::<_, 2, _>(|i| {
                        after[i].checked_sub(before[i]).unwrap()
                    });
                    assert!(delta[0] > 0);
                    assert_eq!(delta[1], 1);
                    if invalid {
                        assert_eq!(
                            delta,
                            control_delta.take().unwrap(),
                            "nominal/expired guards add no actual allocator entries beyond matching valid transfer"
                        );
                    } else {
                        control_delta = Some(delta);
                    }
                    println!(
                        "borrowed-nominal-allocation observed={observe} scope={scope} mode={mode} invalid={invalid} canonical-delta={} frame-delta={}",
                        delta[0], delta[1]
                    );
                }
                healthy!(store.gc(None));
                {
                    let owner = store.data().table.get(&native).unwrap();
                    assert_eq!(
                        (owner.id, owner.value, (&**owner as *const Counter) as usize),
                        before_native
                    );
                }
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(s.reads, [1010]);
                    assert_eq!(s.backing_drops, [first + 2, first + 3, first + 1]);
                    assert_eq!(s.canonical_drops, [first + 3, first + 1]);
                    assert_eq!(s.io_drops, [10]);
                    assert_eq!(s.returned, [10]);
                    assert_eq!(s.live.len(), 1);
                    assert_eq!(s.live[&first], (value, before_native.2));
                }
                drop(healthy!(store.data_mut().table.delete(native)));
                assert!(store.data().table.is_empty());
                assert_eq!(
                    trace.lock().unwrap().backing_drops,
                    [first + 2, first + 3, first + 1, first]
                );
                assert!(trace.lock().unwrap().live.is_empty());
                if observe {
                    for (name, bound) in [
                        ("canonical-stats", 0),
                        ("async-ownership-stats", 64),
                        ("owned-result-stats", 1),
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
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
                assert!(store.data().peak_rep <= 3);
            }
        }
        println!(
            "borrowed-nominal counted={counted} observed={observe} scopes={scopes} pairs={scopes} calls={} native-origin-borrows-returned={} nominal-rejections={} expired-rejections={} backing-drops={} io-drops={} checked-borrow-return-GC={} checked-Pending-GC={} checked-return-GC={} actual-distinct-native-types=true before-and-after-valid-transfer=true live=0 native-slots<=4",
            2 * scopes,
            2 * scopes,
            2 * scopes,
            6 * scopes,
            8 * scopes,
            2 * scopes,
            2 * scopes,
            2 * scopes,
            2 * scopes
        );
    }
}
