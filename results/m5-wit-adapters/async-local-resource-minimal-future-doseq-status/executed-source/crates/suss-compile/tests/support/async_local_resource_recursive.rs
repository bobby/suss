//! Recursive borrows of real Source-defined resources, with independent call scopes.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
use wasmtime::component::{ComponentType, Lift, Lower};
const CANONICAL: &str = "test:local-recursive/counters@1.0.0";
#[derive(ComponentType, Lift, Lower, Clone)]
#[component(record)]
struct Packet {
    anchor: ResourceAny,
    leaves: Vec<Option<ResourceAny>>,
    tag: Result<(ResourceAny, String), String>,
    value: u64,
    label: String,
}
impl Packet {
    fn new(owner: ResourceAny, value: u64, label: &str, scope: usize) -> Self {
        Self {
            anchor: owner,
            leaves: (0..scope % 5)
                .map(|i| (i % 2 == 0).then_some(owner))
                .collect(),
            tag: if scope % 2 == 0 {
                Ok((owner, label.into()))
            } else {
                Err(label.into())
            },
            value,
            label: label.into(),
        }
    }
    fn count(&self) -> usize {
        1 + self.leaves.iter().filter(|v| v.is_some()).count() + usize::from(self.tag.is_ok())
    }
}
type Reply = Result<(u64, String, Vec<(u64, String)>), String>;
fn expected(value: u64, label: &str, count: usize, mode: usize) -> Reply {
    match mode {
        1 => Err(format!("typed:{label}")),
        2 => Err(format!("caught:{label}")),
        _ => Ok((
            value,
            format!("{label}✓"),
            vec![(value, label.into()); count],
        )),
    }
}
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom {})) (def gates (atom {})) (def finished (atom {}))
(defn queued [ticket] (contains? @gates ticket))
(defn signal [ticket]
 (if-let [gate (get @gates ticket)]
  (let [before (get @finished ticket) accepted (suss.async/resolve! gate true)]
   (when-not (and (false? before) (false? (get @finished ticket)) (false? (suss.async/resolve! gate false)))
    (throw "local completion ran inline or settled twice"))
   accepted) false))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value label] (suss.resource/create "RESOURCE_CONTEXT#counter" {:value value :label label} destroy))
(defn read [owner] (let [state (suss.resource/state owner)] [(:value state) (:label state)]))
(defn owners [packet]
 (let [base (reduce (fn [acc leaf] (if (= (nth leaf 0) :some) (conj acc (nth leaf 1)) acc)) [(:anchor packet)] (:leaves packet))]
  (if (= (nth (:tag packet) 0) :ok) (conj base (nth (nth (:tag packet) 1) 0)) base)))
(defn retained [ticket index]
 (try (let [state (suss.resource/state (nth (owners (get @saved ticket)) index))]
        (host/read-probe (:value state)) [:ok [(:value state) (:label state)]])
  (catch :default error [:err "expired"])))
(defn verify-states [value label states]
 (doseq [state states]
  (when-not (and (== value (:value state)) (= label (:label state))) (throw "recursive local fields changed"))))
(defn inspect [packet ticket fail source-error]
 (future
  (try
  (host/read-probe (+ 1000 ticket))
  (let [value (:value packet) label (:label packet) views (owners packet) before (mapv suss.resource/state views)]
   (host/read-probe (+ 2000 ticket))
   (when-let [previous (get @saved ticket)]
    (doseq [owner (owners previous)]
     (when-not (rejected (fn [] (suss.resource/state owner))) (throw "recursive local scope revived"))))
   (host/read-probe (if (map? (nth before 0)) 4000 4001))
   (host/read-probe (:value (nth before 0)))
   (verify-states value label before)
   (host/read-probe (+ 2100 ticket))
   (doseq [owner views]
    (when-not (and (rejected (fn [] (suss.resource/close! owner))) (rejected (fn [] (suss.resource/await-borrows owner))))
     (throw "recursive local borrow gained ownership")))
   (host/read-probe (+ 2200 ticket))
   (let [tag (:tag packet)]
    (when-not (= label (if (= (nth tag 0) :ok) (nth (nth tag 1) 1) (nth tag 1))) (throw "recursive tag changed")))
   (host/read-probe (+ 2300 ticket))
   (host/read-probe (+ 3000 ticket))
   (swap! saved assoc ticket packet)
   (try
    PAUSE_BODY
    (when source-error (throw [:caught label]))
    (if fail [:err (str "typed:" label)]
     [:ok [value (str label "✓") (mapv (fn [owner] (read owner)) views)]])
    (catch :default error
     (if (= error [:caught label]) [:err (str "caught:" label)] (throw error)))
    (finally
     (doseq [index (range (count views))]
      (when-not (identical? (nth before index) (suss.resource/state (nth views index)))
       (throw "recursive local state identity changed")))
     (swap! finished assoc ticket true)
     (swap! gates dissoc ticket))))
   (catch :default error [:err (str "diagnostic:" error)]))))"#;
fn pending<F, T>(f: Pin<&mut F>, cx: &mut Context<'_>) -> wasmtime::Result<()>
where
    F: Future<Output = wasmtime::Result<T>> + ?Sized,
    T: std::fmt::Debug,
{
    match f.poll(cx) {
        Poll::Pending => Ok(()),
        Poll::Ready(Err(e)) => Err(e),
        Poll::Ready(Ok(value)) => Err(wasmtime::Error::msg(format!(
            "premature local reply: {value:?}"
        ))),
    }
}
fn compile(static_export: bool, canonical: bool, pending_io: bool) -> Vec<u8> {
    let member = if static_export {
        "[static]counter.inspect"
    } else {
        "inspect"
    };
    let declaration = "inspect:async func(packet:packet,ticket:u32,fail:bool,source-error:bool)->result<tuple<u64,string,list<tuple<u64,string>>>,string>;";
    let api = format!(
        r#"package test:local-recursive@1.0.0;
interface counters {{
 resource counter {{constructor(value:u64,label:string);read:func()->tuple<u64,string>;{}}}
 record packet {{anchor:borrow<counter>,leaves:list<option<borrow<counter>>>,tag:result<tuple<borrow<counter>,string>,string>,value:u64,label:string}}
 retained:func(ticket:u32,index:u32)->result<tuple<u64,string>,string>;queued:func(ticket:u32)->bool;signal:func(ticket:u32)->bool;
 {}
}}
world api {{import dropped:func(value:u64);import read-probe:func(value:u64);{}export {};}}"#,
        if static_export {
            declaration.replace("inspect:async", "inspect:static async")
        } else {
            String::new()
        },
        if static_export { "" } else { declaration },
        if pending_io {
            "import wait:async func(ticket:u32)->bool;"
        } else {
            ""
        },
        if canonical {
            "counters"
        } else {
            "api:counters"
        }
    );
    let path = if canonical { CANONICAL } else { "api" };
    let source = PROGRAM.replace("RESOURCE_CONTEXT", path).replace("PAUSE_BODY", if pending_io {"(await (host/wait ticket))"} else {"(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw \"local first completion changed\")))"});
    let options = AotOptions {
        imports: [("dropped", "dropped"), ("read-probe", "read-probe")]
            .into_iter()
            .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
            .collect(),
        async_imports: if pending_io {
            vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }]
        } else {
            vec![]
        },
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            (member, "inspect"),
            ("retained", "retained"),
            ("queued", "queued"),
            ("signal", "signal"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{path}#{p}"), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &api).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        assert!(
            matches!(item, wit_parser::WorldItem::Function(_)),
            "local resource acquired an imported provider"
        );
        imports.push(resolve.name_world_key(key));
    }
    imports.sort();
    assert_eq!(
        imports,
        if pending_io {
            vec!["dropped", "read-probe", "wait"]
        } else {
            vec!["dropped", "read-probe"]
        }
    );
    assert_eq!(resolve.worlds[world].exports.len(), 1);
    let (key, item) = resolve.worlds[world].exports.iter().next().unwrap();
    assert_eq!(resolve.name_world_key(key), path);
    let wit_parser::WorldItem::Interface { id, .. } = item else {
        panic!("missing local defining interface")
    };
    let interface = &resolve.interfaces[*id];
    assert_eq!(
        resolve.types[interface.types["counter"]].owner,
        wit_parser::TypeOwner::Interface(*id)
    );
    assert!(if static_export {
        matches!(
            interface.functions[member].kind,
            wit_parser::FunctionKind::AsyncStatic(_)
        )
    } else {
        matches!(
            interface.functions[member].kind,
            wit_parser::FunctionKind::AsyncFreestanding
        )
    });
    let mut actual = interface
        .functions
        .keys()
        .map(|n| format!("{path}#{n}"))
        .collect::<Vec<_>>();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    actual.sort();
    mapped.sort();
    assert_eq!(actual, mapped);
    println!(
        "public-file-aot local-recursive static={static_export} canonical={canonical} pending-io={pending_io} local-defining-interface=true complete-imports-mapped=true complete-exports=6 compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(&source),
        Sha256::digest(&api)
    );
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source_path, source).unwrap();
    std::fs::write(&wit, api).unwrap();
    compile_file_with_options(&source_path, &wit, Some("api"), &[], &options).unwrap()
}
#[test]
fn recursive_local_borrows_survive_static_and_freestanding_calls() {
    for static_export in [false, true] {
        for canonical in [false, true] {
            for pending_io in [false, true] {
                let original = compile(static_export, canonical, pending_io);
                let observed =
                    local_resource_stats::instrument(&async_owned_result_stats::instrument(
                        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
                    ));
                assert!(observed.starts_with(&original));
                let scopes = std::env::var("SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES")
                    .map_or(10000usize, |v| v.parse().unwrap());
                assert!(scopes >= 16);
                for (observe, bytes) in [(false, original), (true, observed)] {
                    artifact(
                        &format!(
                            "local-recursive-static-{static_export}-canonical-{canonical}-pending-{pending_io}-observed-{observe}"
                        ),
                        &bytes,
                    );
                    let component = Component::new(engine(), &bytes).unwrap();
                    let trace = Arc::new(Mutex::new(Trace::default()));
                    let mut store = Store::new(engine(), trace.clone());
                    store.set_fuel(100_000_000).unwrap();
                    macro_rules! healthy {
                        ($value:expr) => {
                            match $value {
                                Ok(v) => v,
                                Err(e) => {
                                    drop(store);
                                    let native = trace
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    panic!(
                                        "local lifetime Store consumed: {e:#}; native={native:?}"
                                    )
                                }
                            }
                        };
                    }
                    let instance =
                        healthy!(drive(linker().instantiate_async(&mut store, &component)));
                    let api = instance
                        .get_export_index(
                            &mut store,
                            None,
                            if canonical { CANONICAL } else { "api" },
                        )
                        .unwrap();
                    let ctor = instance
                        .get_export_index(&mut store, Some(&api), "[constructor]counter")
                        .unwrap();
                    let make = healthy!(
                        instance.get_typed_func::<(u64, String), (ResourceAny,)>(&mut store, ctor)
                    );
                    let index = instance
                        .get_export_index(&mut store, Some(&api), "[method]counter.read")
                        .unwrap();
                    let read = healthy!(
                        instance
                            .get_typed_func::<(ResourceAny,), ((u64, String),)>(&mut store, index)
                    );
                    let index = instance
                        .get_export_index(
                            &mut store,
                            Some(&api),
                            if static_export {
                                "[static]counter.inspect"
                            } else {
                                "inspect"
                            },
                        )
                        .unwrap();
                    let inspect = healthy!(
                        instance.get_typed_func::<(Packet, u32, bool, bool), (Reply,)>(
                            &mut store, index
                        )
                    );
                    let index = instance
                        .get_export_index(&mut store, Some(&api), "retained")
                        .unwrap();
                    let retained = healthy!(
                        instance.get_typed_func::<(u32, u32), (Result<(u64, String), String>,)>(
                            &mut store, index
                        )
                    );
                    let index = instance
                        .get_export_index(&mut store, Some(&api), "queued")
                        .unwrap();
                    let queued =
                        healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, index));
                    let index = instance
                        .get_export_index(&mut store, Some(&api), "signal")
                        .unwrap();
                    let signal =
                        healthy!(instance.get_typed_func::<(u32,), (bool,)>(&mut store, index));
                    let stats = if observe {
                        Some(healthy!(
                            instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats")
                        ))
                    } else {
                        None
                    };
                    let drivers = if observe {
                        driver_exports(&bytes)
                    } else {
                        vec![]
                    };
                    for scope in 0..scopes {
                        *trace.lock().unwrap() = Trace::default();
                        store.set_fuel(100_000_000).unwrap();
                        let values = [
                            u64::MAX - (scope % 5) as u64,
                            (1u64 << 63) + 7 + (scope % 7) as u64,
                        ];
                        let labels = [
                            format!("left:{scope}:λ🦀\0é"),
                            format!("right:{scope}:雪\0✓"),
                        ];
                        let mode = scope % 3;
                        let owners = [
                            healthy!(drive(
                                make.call_async(&mut store, (values[0], labels[0].clone()))
                            ))
                            .0,
                            healthy!(drive(
                                make.call_async(&mut store, (values[1], labels[1].clone()))
                            ))
                            .0,
                        ];
                        assert!(owners.iter().all(|v| v.owned()));
                        assert_eq!(owners[0].ty(), owners[1].ty());
                        for i in 0..2 {
                            assert_eq!(
                                healthy!(drive(read.call_async(&mut store, (owners[i],)))).0,
                                (values[i], labels[i].clone())
                            );
                        }
                        let first = scope % 2;
                        let last = 1 - first;
                        let tickets = [10, 20];
                        let packets = [
                            Packet::new(owners[0], values[0], &labels[0], scope),
                            Packet::new(owners[1], values[1], &labels[1], scope + 1),
                        ];
                        let counts = [packets[0].count(), packets[1].count()];
                        let result = drive(store.run_concurrent(async |accessor| {
                            let mut a = pin!(inspect.call_concurrent(
                                accessor,
                                (packets[0].clone(), 10, mode == 1, mode == 2)
                            ));
                            let mut b = pin!(inspect.call_concurrent(
                                accessor,
                                (packets[1].clone(), 20, mode == 1, mode == 2)
                            ));
                            let mut both = false;
                            for _ in 0..256 {
                                std::future::poll_fn(|cx| {
                                    pending(a.as_mut(), cx)?;
                                    pending(b.as_mut(), cx)?;
                                    Poll::Ready(Ok::<_, wasmtime::Error>(()))
                                })
                                .await?;
                                // call_concurrent first queues Wasm work. A host future
                                // which immediately returns Ready cannot run that queue;
                                // this independent guest call yields to the store driver.
                                wasmtime::ensure!(
                                    read.call_concurrent(accessor, (owners[0],)).await?.0
                                        == (values[0], labels[0].clone()),
                                    "caller backing changed while scheduling local methods"
                                );
                                if if pending_io {
                                    trace.lock().unwrap().polled.len() == 2
                                } else {
                                    queued.call_concurrent(accessor, (10,)).await?.0
                                        && queued.call_concurrent(accessor, (20,)).await?.0
                                } {
                                    both = true;
                                    break;
                                }
                            }
                            wasmtime::ensure!(
                                both,
                                "both local calls never became genuinely Pending"
                            );
                            accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                            wasmtime::ensure!(
                                trace.lock().unwrap().destructors.is_empty(),
                                "callee destroyed caller backing"
                            );
                            for i in 0..2 {
                                for leaf in 0..counts[i] {
                                    wasmtime::ensure!(
                                        retained
                                            .call_concurrent(accessor, (tickets[i], leaf as u32))
                                            .await?
                                            .0
                                            == Ok((values[i], labels[i].clone())),
                                        "local view expired while Pending"
                                    );
                                }
                            }
                            if let Some(stats) = &stats {
                                let n = stats.call_concurrent(accessor, ()).await?.0;
                                wasmtime::ensure!(
                                    n >> 32 == 2 && n & 0xffff_ffff <= 2,
                                    "local backing count changed while Pending: {n}"
                                );
                            }
                            if pending_io {
                                release(&trace, tickets[first]);
                            } else {
                                wasmtime::ensure!(
                                    signal.call_concurrent(accessor, (tickets[first],)).await?.0,
                                    "Source completion did not accept first outcome"
                                );
                            }
                            let value = if first == 0 {
                                a.as_mut().await?.0
                            } else {
                                b.as_mut().await?.0
                            };
                            wasmtime::ensure!(
                                value
                                    == expected(values[first], &labels[first], counts[first], mode),
                                "first exact local value changed"
                            );
                            let reads = trace.lock().unwrap().reads.len();
                            for leaf in 0..counts[first] {
                                wasmtime::ensure!(
                                    retained
                                        .call_concurrent(accessor, (tickets[first], leaf as u32))
                                        .await?
                                        .0
                                        == Err("expired".into()),
                                    "retired recursive leaf stayed usable"
                                );
                            }
                            wasmtime::ensure!(
                                trace.lock().unwrap().reads.len() == reads,
                                "expired local view entered Native read probe"
                            );
                            wasmtime::ensure!(
                                read.call_concurrent(accessor, (owners[first],)).await?.0
                                    == (values[first], labels[first].clone()),
                                "caller owner lost its Source backing before disposal"
                            );
                            wasmtime::ensure!(
                                trace.lock().unwrap().destructors.is_empty(),
                                "callee invoked the local destructor"
                            );
                            owners[first].resource_drop_concurrent(accessor).await?;
                            wasmtime::ensure!(
                                trace.lock().unwrap().destructors == [values[first]],
                                "first canonical Source destructor count/value changed"
                            );
                            accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                            std::future::poll_fn(|cx| {
                                if last == 0 {
                                    pending(a.as_mut(), cx)?
                                } else {
                                    pending(b.as_mut(), cx)?
                                }
                                Poll::Ready(Ok::<_, wasmtime::Error>(()))
                            })
                            .await?;
                            wasmtime::ensure!(
                                retained
                                    .call_concurrent(accessor, (tickets[last], 0))
                                    .await?
                                    .0
                                    == Ok((values[last], labels[last].clone())),
                                "caller disposal expired sibling"
                            );
                            if let Some(stats) = &stats {
                                let n = stats.call_concurrent(accessor, ()).await?.0;
                                wasmtime::ensure!(
                                    n >> 32 == 1 && n & 0xffff_ffff <= 2,
                                    "local backing sibling did not survive target disposal: {n}"
                                );
                            }
                            if pending_io {
                                release(&trace, tickets[last]);
                            } else {
                                wasmtime::ensure!(
                                    signal.call_concurrent(accessor, (tickets[last],)).await?.0,
                                    "Source completion did not accept first outcome"
                                );
                            }
                            let value = if last == 0 {
                                a.as_mut().await?.0
                            } else {
                                b.as_mut().await?.0
                            };
                            wasmtime::ensure!(
                                value == expected(values[last], &labels[last], counts[last], mode),
                                "sibling exact local value changed"
                            );
                            let reads = trace.lock().unwrap().reads.len();
                            for leaf in 0..counts[last] {
                                wasmtime::ensure!(
                                    retained
                                        .call_concurrent(accessor, (tickets[last], leaf as u32))
                                        .await?
                                        .0
                                        == Err("expired".into()),
                                    "retired recursive leaf stayed usable"
                                );
                            }
                            wasmtime::ensure!(
                                trace.lock().unwrap().reads.len() == reads,
                                "expired sibling entered Native read probe"
                            );
                            wasmtime::ensure!(
                                read.call_concurrent(accessor, (owners[last],)).await?.0
                                    == (values[last], labels[last].clone()),
                                "sibling owner lost its backing"
                            );
                            owners[last].resource_drop_concurrent(accessor).await?;
                            Ok::<_, wasmtime::Error>(())
                        }))
                        .and_then(|v| v);
                        healthy!(result);
                        healthy!(store.gc(None));
                        {
                            let s = trace.lock().unwrap();
                            assert_eq!(s.destructors, [values[first], values[last]]);
                            assert_eq!(
                                s.returned,
                                if pending_io {
                                    vec![tickets[first], tickets[last]]
                                } else {
                                    vec![]
                                }
                            );
                            assert_eq!(s.io_drops, s.returned);
                        }
                        if let Some(stats) = &stats {
                            let n = healthy!(drive(stats.call_async(&mut store, ()))).0;
                            assert_eq!(n >> 32, 0);
                            assert!(n & 0xffff_ffff <= 2);
                        }
                        if observe {
                            for (name, bound) in [
                                ("canonical-stats", 0),
                                ("async-ownership-stats", 64),
                                ("owned-result-stats", 2),
                            ] {
                                let f = healthy!(
                                    instance.get_typed_func::<(), (u64,)>(&mut store, name)
                                );
                                let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                                assert_eq!(n & 0xffff_ffff, 0);
                                assert!(n >> 32 <= bound);
                            }
                            for name in &drivers {
                                let f = healthy!(
                                    instance.get_typed_func::<(), (u32,)>(&mut store, name)
                                );
                                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                            }
                        }
                        if scope < 4 || (scope + 1) % 1000 == 0 {
                            println!(
                                "local-recursive static={static_export} canonical={canonical} pending-io={pending_io} observed={observe} scope={scope} exact-wide-values=true Source-state-identity=true caller-canonical-destructors=2 expired-before-Native-probe=true sibling-Pending-after-real-drop=true pool-live=0 pool-slots<=2"
                            );
                        }
                    }
                    println!(
                        "local-recursive static={static_export} canonical={canonical} pending-io={pending_io} observed={observe} scopes={scopes} pairs={scopes} Source-caller-destructors={} native-IO={} source-completions={} callback-entry-GC={} actual-post-Pending-GC={} checked-return-GC={scopes} callee-disposals=0 recursive-options-lists-result-tuple=true exact-Unicode-NUL=true normal-typed-caught=true one-selected-local-type=true drivers={} live=0",
                        2 * scopes,
                        if pending_io { 2 * scopes } else { 0 },
                        if pending_io { 0 } else { 2 * scopes },
                        if pending_io { 2 * scopes } else { 0 },
                        2 * scopes,
                        drivers.len()
                    );
                }
            }
        }
    }
}
