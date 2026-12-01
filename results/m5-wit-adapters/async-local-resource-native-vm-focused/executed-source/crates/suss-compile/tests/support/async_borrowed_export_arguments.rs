//! Actual incoming async views reject invalid transfers before native entry or allocation.
use super::super::*;
#[path = "async_allocation_attempts.rs"]
mod attempts;
const MAIN: &str = "test:borrowed-arguments/storage@1.0.0";
const CASES: u32 = 18;
const API: &str = r#"package test:borrowed-arguments@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;}
 record view {owner:borrow<counter>,wide:u64,label:string}
 mixed:async func(taken:option<own<counter>>,views:list<view>,ticket:u32)->tuple<u64,string>;
}
interface other {resource counter {constructor(value:u64);read:func()->u64;}}
world api {
 import storage;import foreign:other;use storage.{counter};
 export remember:async func(owner:borrow<counter>)->u64;
 export run:async func(owner:borrow<counter>,value:u64,label:string,row:u32,invalid:bool)->tuple<u64,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def stale (atom nil))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn remember [owner] (future (reset! stale owner) (host/read owner)))
(defn reject-arguments [owner donor closed foreign moved value label row views view]
     (let [effects (atom [])
           bad-owner (case row 0 7 5 closed 12 @stale 13 {:resource owner} 14 moved 15 [:resource owner] 16 foreign owner)
           bad-view (case row 1 (dissoc view :owner) 2 (assoc view :label 7) 3 (assoc view :wide -1) (assoc view :owner bad-owner))
           bad-views (case row 4 "not-a-list" 8 [view (assoc view :owner closed)] [bad-view bad-view])
           taken (case row 7 [:some owner] 9 [:some 123] 10 [:unknown] 17 [:some foreign] [:some donor])]
      (when-not (rejected (fn []
       (host/mixed
        (do (swap! effects conj :taken) taken)
        (do (swap! effects conj :views) (if (== row 11) (throw :argument) bad-views))
        (do (swap! effects conj :ticket) (if (== row 6) -1 900)))))
       (throw "invalid incoming view reached native provider"))
      (when-not (= @effects (if (== row 11) [:taken :views] [:taken :views :ticket]))
       (throw "incoming argument evaluation order changed"))))
(defn run [owner value label row invalid]
 (future
  (let [moved (host/open value) donor (host/open value) closed (host/open value)
        foreign (host/foreign-open value) view {:owner owner :wide value :label label} views [view view]]
   (suss.resource/close! closed)
   (try
    (let [warm (await (host/mixed [:some moved] views 20))]
     (when-not (= warm [value label]) (throw "warmup changed payload")))
    (when-not (rejected (fn [] (host/read moved))) (throw "warmup donor did not move"))
    (when-not (rejected (fn [] (host/read @stale))) (throw "previous async scope did not expire"))
    (when invalid (reject-arguments owner donor closed foreign moved value label row views view))
    (when-not (and (== (host/read owner) value) (== (host/read donor) value) (== (host/foreign-read foreign) value))
     (throw "invalid incoming argument changed ownership"))
    (let [request (host/mixed [:some donor] views 10)]
     (when-not (rejected (fn [] (host/read donor))) (throw "valid donor did not move"))
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "incoming view acquired close authority"))
     (when-not (rejected (fn [] (suss.resource/await-borrows owner))) (throw "incoming view acquired owned waiter authority"))
     (let [reply (await request)]
      (when-not (and (= reply [value label]) (== (host/read owner) value)) (throw "incoming exact result changed"))
      reply))
    (finally (suss.resource/close! foreign))))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = API;
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: ["run", "remember"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| (format!("{MAIN}#{path}"), Symbol::namespaced("host", name)))
        .chain([
            (
                "foreign#[constructor]counter".into(),
                Symbol::namespaced("host", "foreign-open"),
            ),
            (
                "foreign#[method]counter.read".into(),
                Symbol::namespaced("host", "foreign-read"),
            ),
        ])
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{MAIN}#mixed"),
            source: Symbol::namespaced("host", "mixed"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual = vec![];
    let mut pending = 0;
    for (key, item) in &resolve.worlds[world].imports {
        let wit_parser::WorldItem::Interface { id, .. } = item else {
            assert!(matches!(item, wit_parser::WorldItem::Type { .. }));
            continue;
        };
        for (name, function) in &resolve.interfaces[*id].functions {
            actual.push(format!("{}#{name}", resolve.name_world_key(key)));
            if function.kind.is_async() {
                assert!(matches!(
                    function.kind,
                    wit_parser::FunctionKind::AsyncFreestanding
                ));
                pending += 1;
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
    assert_eq!(pending, 1);
    let mut exports = vec![];
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(function) = item else {
            panic!("unexpected root export")
        };
        assert!(matches!(
            function.kind,
            wit_parser::FunctionKind::AsyncFreestanding
        ));
        assert!(
            matches!(function.params[0].ty, wit_parser::Type::Id(id) if matches!(resolve.types[id].kind, wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
        );
        exports.push(resolve.name_world_key(key));
    }
    exports.sort();
    let mut mapped_exports = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped_exports.sort();
    assert_eq!(exports, mapped_exports);
    println!("incoming-arguments selected-async-borrowed-exports={exports:?}");

    println!(
        "public-file-aot incoming-borrow-arguments selected-paths={actual:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}

#[test]
fn incoming_views_reject_invalid_arguments_without_transfer_allocation_or_ownership_changes() {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, production) in [(false, original), (true, observed)] {
        let label = format!("incoming-borrow-arguments-observed-{observe}");
        artifact(&(label.clone() + "-production"), &production);
        let bytes = attempts::instrument_canonical_allocator(&attempts::instrument_import(
            &production,
            0,
            "borrowed-frame-attempts",
        ));
        artifact(&(label + "-executed"), &bytes);
        let drivers = if observe {
            super::driver_exports(&bytes)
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
                .collect::<BTreeSet<_>>(),
            [MAIN, "foreign"].into_iter().collect()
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
        macro_rules! healthy {($r:expr)=>{match $r {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-incoming-arguments-store-consumed entries={:?} starts={:?} backing={:?} io={:?} live={:?}",s.reads,s.starts,s.backing_drops,s.io_drops,s.live);panic!("incoming argument failure after whole Store retirement: {error:#}");}}};}
        store.set_fuel(100_000_000).unwrap();
        let instance = healthy!(drive(
            super::super::async_borrowed_imports::incoming_argument_linker()
                .instantiate_async(&mut store, &component)
        ));
        let run = instance
            .get_typed_func::<(Resource<HostCounter>, u64, String, u32, bool), ((u64, String),)>(
                &mut store, "run",
            )
            .unwrap();
        let remember = instance
            .get_typed_func::<(Resource<HostCounter>,), (u64,)>(&mut store, "remember")
            .unwrap();
        let counters = ["canonical-allocation-attempts", "borrowed-frame-attempts"].map(|name| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, name)
                .unwrap()
        });
        for row in 0..CASES {
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][row as usize % 5];
            let label = format!("incoming-guard-{} λ\u{0}🦀", row % 7);
            let mut control_delta = None;
            for invalid in [false, true] {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let first = store.data().next;
                let caller = healthy!(fresh(&mut store.as_context_mut(), value));
                let rep = caller.rep();
                let expected = {
                    let o = store.data().table.get(&caller).unwrap();
                    (o.id, o.value, (&**o as *const Counter) as usize)
                };
                assert_eq!(
                    healthy!(drive(remember.call_async(
                        &mut store,
                        (Resource::<HostCounter>::new_borrow(rep),)
                    )))
                    .0,
                    value
                );
                let mut before = [0; 2];
                for (i, c) in counters.iter().enumerate() {
                    before[i] = healthy!(drive(c.call_async(&mut store, ()))).0;
                }
                let result=drive(store.run_concurrent(async |accessor|{
                    let mut call=pin!(run.call_concurrent(accessor,(Resource::<HostCounter>::new_borrow(rep),value,label.clone(),row,invalid)));
                    std::future::poll_fn(|cx|{
                        super::super::async_owned_nested::require_pending(call.as_mut(),cx)?;
                        let mut s=trace.lock().unwrap();
                        if s.polled.contains(&20) && !s.released.contains(&20) {s.released.insert(20);for w in s.wakers.drain(..){w.wake();}}
                        if s.polled.contains(&10){
                            if !(s.reads==[1020,1010]&&s.starts.len()==2&&s.starts[&10]==expected&&s.starts[&20]==expected&&s.live.len()==3&&s.backing_drops==[first+3,first+1]) {return Poll::Ready(Err(wasmtime::Error::msg("invalid incoming arguments entered native or changed caller/donor")));}
                            Poll::Ready(Ok::<_,wasmtime::Error>(() ))
                        }else{s.wakers.push(cx.waker().clone());Poll::Pending}
                    }).await?;
                    accessor.with(|mut a|a.as_context_mut().gc(None))?;
                    {let mut s=trace.lock().unwrap();s.released.insert(10);for w in s.wakers.drain(..){w.wake();}}
                    call.await
                })).and_then(|r|r);
                assert_eq!(healthy!(result).0, (value, label.clone()));
                let mut after = [0; 2];
                for (i, c) in counters.iter().enumerate() {
                    after[i] = healthy!(drive(c.call_async(&mut store, ()))).0;
                }
                let delta =
                    std::array::from_fn::<_, 2, _>(|i| after[i].checked_sub(before[i]).unwrap());
                assert!(delta[0] > 0);
                assert_eq!(delta[1], 2, "only two valid imports allocate frames");
                if invalid {
                    assert_eq!(
                        delta,
                        control_delta.take().unwrap(),
                        "invalid incoming argument adds actual transfer allocations"
                    );
                } else {
                    control_delta = Some(delta);
                }
                healthy!(store.gc(None));
                assert_eq!(store.data().table.get(&caller).unwrap().value, value);
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(s.reads, [1020, 1010]);
                    assert_eq!(s.canonical_drops, [first + 3, first + 4]);
                    assert_eq!(
                        s.backing_drops,
                        [first + 3, first + 1, first + 2, first + 4]
                    );
                    assert_eq!(s.io_drops, [20, 10]);
                    assert_eq!(s.returned, [20, 10]);
                    assert_eq!(s.live.len(), 1);
                }
                drop(healthy!(store.data_mut().table.delete(caller)));
                assert!(store.data().table.is_empty());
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
                    for name in &drivers {
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, name)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 4);
                println!(
                    "incoming-arguments-allocation observed={observe} row={row} invalid={invalid} canonical-delta={} frame-delta={} caller-owned=true source-order=true expired-async-view=true",
                    delta[0], delta[1]
                );
            }
        }
        println!(
            "incoming-arguments observed={observe} cases={CASES} paired-calls={} backing-drops={} io-drops={} checked-Pending-GC={} caller-only-disposal=true live=0",
            2 * CASES,
            10 * CASES,
            4 * CASES,
            2 * CASES
        );
    }
}
