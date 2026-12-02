//! Unexpected native/VM errors consume the whole borrowed-call Store first.
use super::super::*;
#[path = "async_owned_fault_injection.rs"]
mod injection;
const API: &str = r#"package test:borrowed-arguments@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;}
 record view {owner:borrow<counter>,wide:u64,label:string}
 mixed:async func(taken:option<own<counter>>,views:list<view>,ticket:u32)->tuple<u64,string>;
}
world api {
 import storage;use storage.{counter};
 export run:async func(owner:borrow<counter>,value:u64,label:string,ticket:u32,caught:bool,cleanup:bool)->tuple<u64,string>;
 export run-alt:async func(owner:borrow<counter>,value:u64,label:string,ticket:u32,caught:bool,cleanup:bool)->tuple<u64,string>;
}"#;
const MAIN: &str = "test:borrowed-arguments/storage@1.0.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn work [owner value label ticket caught cleanup]
 (future
  (let [donor (host/open value)
        view {:owner owner :wide value :label label}]
   (try
    (when caught (throw :source-control))
    (let [request (host/mixed [:some donor] [view view] ticket)]
     (when-not (rejected (fn [] (host/read donor))) (throw :donor-did-not-move))
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw :incoming-owner-authority))
     (let [reply (await request)]
      (when-not (and (== (nth reply 0) value) (= (nth reply 1) label) (== (host/read owner) value))
       (throw :borrowed-value-changed))
      reply))
    (catch :default error
     (let [recovery (host/open 123)] (suss.resource/close! recovery))
     [value label])
    (finally
     (when-not (rejected (fn [] (host/read donor))) (suss.resource/close! donor))
     (when cleanup (let [extra (host/open 456)] (suss.resource/close! extra))))))))
(defn run [owner value label ticket caught cleanup] (work owner value label ticket caught cleanup))
(defn run-alt [owner value label ticket caught cleanup] (work owner value label ticket caught cleanup))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| (format!("{MAIN}#{path}"), Symbol::namespaced("host", name)))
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
    let mut exported = vec![];
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected root export")
        };
        assert!(matches!(
            f.kind,
            wit_parser::FunctionKind::AsyncFreestanding
        ));
        assert!(
            matches!(f.params[0].ty,wit_parser::Type::Id(id)if matches!(resolve.types[id].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
        );
        exported.push(resolve.name_world_key(key));
    }
    exported.sort();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(exported, mapped);
    println!("incoming-fault complete-borrowed-async-exports={exported:?} upstream-kind=true");
    println!(
        "public-file-aot incoming-borrow-fault selected-paths={actual:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
#[test]
fn incoming_native_and_vm_failures_consume_the_store_before_trace_without_source_recovery() {
    let production = compile();
    artifact("incoming-borrow-fault-production", &production);
    // A healthy Source exception is observable; native/VM failures must bypass it.
    for observe in [false, true] {
        let bytes = if observe {
            async_owned_result_stats::instrument(&async_ownership_stats::instrument(
                &canonical_stats::instrument(&production),
            ))
        } else {
            production.clone()
        };
        artifact(
            &format!("incoming-borrow-fault-healthy-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        for caught in [false, true] {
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
                            panic!(
                                "healthy incoming-borrow-fault Store consumed before reporting: {error:#}"
                            );
                        }
                    }
                };
            }
            let instance = healthy!(drive(
                super::super::async_borrowed_imports::incoming_fault_linker(Some("healthy"))
                    .instantiate_async(&mut store, &component)
            ));
            let run = instance
                .get_typed_func::<(Resource<HostCounter>,u64, String, u32, bool,bool), ((u64, String),)>(&mut store, "run")
                .unwrap();
            let caller = healthy!(fresh(&mut store.as_context_mut(), u64::MAX));
            let rep = caller.rep();
            let label = "healthy λ\u{0}🦀".to_owned();
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(
                    accessor,
                    (
                        Resource::<HostCounter>::new_borrow(rep),
                        u64::MAX,
                        label.clone(),
                        10,
                        caught,
                        false
                    )
                ));
                if !caught {
                    std::future::poll_fn(|cx| {
                        async_owned_nested::require_pending(call.as_mut(), cx)?;
                        let mut s = trace.lock().unwrap();
                        if s.polled.contains(&10) {
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released.insert(10);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                }
                call.await
            }))
            .and_then(|r| r);
            assert_eq!(healthy!(result).0, (u64::MAX, label));
            healthy!(store.gc(None));
            assert_eq!(
                store.data().table.get(&caller).unwrap().value,
                u64::MAX,
                "callee changed actual caller backing"
            );
            drop(healthy!(store.data_mut().table.delete(caller)));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                assert_eq!(s.backing_drops.len(), if caught { 3 } else { 2 });
                assert_eq!(s.io_drops, if caught { vec![] } else { vec![10] });
                assert_eq!(s.reads, if caught { vec![999] } else { vec![1010] });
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
                for name in super::driver_exports(&bytes) {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, &name)
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            println!(
                "incoming-borrow-fault-healthy observed={observe} caught={caught} backing-drops={} IO-drops={} source-catch-observable=true incoming-caller-only-disposal=true live=0",
                if caught { 3 } else { 2 },
                if caught { 0 } else { 1 }
            );
        }
    }
    for mode in [
        "native-operation",
        "native-cleanup",
        "export-write",
        "import-read",
        "returned-free",
    ] {
        let (original, target) = match mode {
            "export-write" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "return-result", 2, 2);
                (b, Some(f))
            }
            "import-read" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "read-result", 1, 2);
                (b, Some(f))
            }
            "returned-free" => {
                let (b, f) = injection::trap_ordinary_codec(&production, "return-result", 5, 2);
                (b, Some(f))
            }
            _ => (production.clone(), None),
        };
        if let Some(function) = target {
            println!(
                "incoming-borrow-fault-injection mode={mode} codec=0 function={function} one-inserted-unreachable=true all-original-instructions-retained=true"
            );
        }
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("incoming-borrow-fault-{mode}-observed-{observe}"),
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
            let instance = match drive(
                super::super::async_borrowed_imports::incoming_fault_linker(Some(mode))
                    .instantiate_async(&mut store, &component),
            ) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("borrowed fault setup Store consumed: {error:#}");
                }
            };
            let run = instance
                .get_typed_func::<(Resource<HostCounter>,u64, String, u32, bool,bool), ((u64, String),)>(&mut store, "run")
                .unwrap();
            let alt = instance
                .get_typed_func::<(Resource<HostCounter>,u64, String, u32, bool,bool), ((u64, String),)>(&mut store, "run-alt")
                .unwrap();
            let caller_a = match fresh(&mut store.as_context_mut(), u64::MAX) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("incoming caller setup Store consumed: {error:#}")
                }
            };
            let caller_b = match fresh(&mut store.as_context_mut(), (1u64 << 63) + 7) {
                Ok(v) => v,
                Err(error) => {
                    drop(store);
                    panic!("incoming sibling setup Store consumed: {error:#}")
                }
            };
            let reps = [caller_a.rep(), caller_b.rep()];
            let expected = [&caller_a, &caller_b].map(|h| {
                let o = store.data().table.get(h).unwrap();
                (o.id, o.value, (&**o as *const Counter) as usize)
            });
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(
                    accessor,
                    (
                        Resource::<HostCounter>::new_borrow(reps[0]),
                        u64::MAX,
                        "target λ\u{0}🦀".into(),
                        10,
                        false,
                        mode == "native-cleanup"
                    )
                ));
                let mut b = pin!(alt.call_concurrent(
                    accessor,
                    (
                        Resource::<HostCounter>::new_borrow(reps[1]),
                        (1u64 << 63) + 7,
                        "sibling λ\u{0}🦀".into(),
                        20,
                        false,
                        false
                    )
                ));
                std::future::poll_fn(|cx| {
                    async_owned_nested::require_pending(b.as_mut(), cx)?;
                    async_owned_nested::require_pending(a.as_mut(), cx)?;
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        if !(s.live.len() == 4
                            && s.starts[&10] == expected[0]
                            && s.starts[&20] == expected[1]
                            && s.canonical_drops.is_empty()
                            && s.backing_drops.is_empty())
                        {
                            return Poll::Ready(Err(wasmtime::Error::msg(
                                "fault must start with both real borrowed owners/donors alive",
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
                {
                    let mut s = trace.lock().unwrap();
                    s.released.insert(10);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let _ = a.await?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|r| r);
            // No guest observation, recovery, GC or replay after an unexpected error.
            drop(store);
            let error = result.expect_err("fault did not abort the complete Store");
            let message = format!("{error:#}");
            let s = trace.lock().unwrap();
            let mut drops = s.backing_drops.clone();
            drops.sort();
            let mut io = s.io_drops.clone();
            io.sort();
            assert_eq!(
                drops,
                if mode == "native-cleanup" {
                    vec![1, 2, 3, 4, 5]
                } else {
                    vec![1, 2, 3, 4]
                }
            );
            assert_eq!(io, [10, 20]);
            assert!(s.live.is_empty());
            assert_eq!(s.starts.len(), 2);
            assert!(!s.reads.contains(&999));
            let mut entries = s.reads.clone();
            entries.sort();
            assert_eq!(
                entries,
                [1010, 1020],
                "unexpected native invocation or replay"
            );
            println!(
                "incoming-borrow-fault-native-entries mode={mode} observed={observe} entries={:?}",
                s.reads
            );

            assert_eq!(s.released, [10].into_iter().collect());
            assert_eq!([s.starts[&10], s.starts[&20]], expected);
            match mode {
                "native-operation" => {
                    assert!(message.contains("borrowed-native-operation-fault"));
                    assert!(s.returned.is_empty() && s.canonical_drops.is_empty());
                }
                "native-cleanup" => {
                    assert!(message.contains("borrowed-native-cleanup-fault"));
                    assert_eq!(s.returned, [10]);
                    assert_eq!(s.canonical_drops, [5]);
                }
                "import-read" => {
                    assert!(message.contains("unreachable"));
                    assert_eq!(s.returned, [10]);
                    assert!(s.canonical_drops.is_empty());
                }
                _ => {
                    assert!(message.contains("unreachable"));
                    assert_eq!(s.returned, [10]);
                    assert!(
                        s.canonical_drops.is_empty(),
                        "incoming caller resource must never have a callee owner destructor"
                    );
                }
            }
            println!(
                "incoming-borrow-failed-store-consumed mode={mode} observed={observe} starts={:?} returned={:?} canonical={:?} backing={:?} IO={:?} live={:?} sibling-never-released=true no-source-recovery=true caller-backing-only-Store-teardown=true error={message}",
                s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live
            );
        }
    }
}
