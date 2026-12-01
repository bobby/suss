//! Nested ownership of Source backing transfers through a suspended local call.
//! Prepared only; no compilation or runtime evidence.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
use wasmtime::component::{ComponentType, Lift, Lower};
#[derive(ComponentType, Lift, Lower, Clone)]
#[component(record)]
struct Packet {
    owner: Option<ResourceAny>,
    wide: u64,
    label: String,
    parts: Vec<(u64, String)>,
}
impl Packet {
    fn new(owner: ResourceAny, value: u64, scope: usize) -> Self {
        let label = format!("nested-own-{} λ\u{0}🦀", scope % 7);
        Self {
            owner: Some(owner),
            wide: value,
            label: label.clone(),
            parts: (0..scope % 5)
                .map(|i| (value.wrapping_sub(i as u64), label.clone()))
                .collect(),
        }
    }
    fn check(&self, value: u64, scope: usize) -> wasmtime::Result<ResourceAny> {
        let expected = Self::new(
            self.owner
                .ok_or_else(|| wasmtime::Error::msg("owning payload missing"))?,
            value,
            scope,
        );
        wasmtime::ensure!(
            self.wide == expected.wide
                && self.label == expected.label
                && self.parts == expected.parts,
            "nested wide/Unicode/NUL data changed"
        );
        Ok(self.owner.unwrap())
    }
}
const API: &str = r#"package test:async-local-nested-own@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;}
 record packet {owner:option<own<counter>>,wide:u64,label:string,parts:list<tuple<u64,string>>}
 relay:async func(packet:packet,ticket:u32)->packet;
 retained:func(ticket:u32)->result<u64,string>;
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const PROGRAM: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def saved (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn retained [ticket]
 (try (let [value (:value (suss.resource/state (get @saved ticket)))]
        (host/read-probe value) [:ok value])
  (catch :default error [:err "expired"])))
(defn relay [packet ticket]
 (future
  (let [owner (nth (:owner packet) 1) before (suss.resource/state owner)]
   (when-let [previous (get @saved ticket)]
    (when-not (rejected (fn [] (suss.resource/state previous))) (throw "previous moved local owner revived")))
   (swap! saved assoc ticket owner)
   (try
    (await (host/wait ticket))
    packet
    (finally
     (when-not (identical? before (suss.resource/state owner)) (throw "local owning state identity changed")))))))"#;
fn compile() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, API).unwrap();
    let options = AotOptions {
        imports: [("dropped", "dropped"), ("read-probe", "read-probe")]
            .into_iter()
            .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("relay", "relay"),
            ("retained", "retained"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("api#{p}"), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    assert!(
        resolve.worlds[world]
            .imports
            .values()
            .all(|item| matches!(item, wit_parser::WorldItem::Function(_)))
    );
    let wit_parser::WorldItem::Interface { id, .. } =
        resolve.worlds[world].exports.values().next().unwrap()
    else {
        panic!("local own provider missing")
    };
    let interface = &resolve.interfaces[*id];
    let resource = interface.types["counter"];
    assert_eq!(
        resolve.types[resource].owner,
        wit_parser::TypeOwner::Interface(*id)
    );
    let f = &interface.functions["relay"];
    assert_eq!(f.kind, wit_parser::FunctionKind::AsyncFreestanding);
    let wit_parser::Type::Id(param) = f.params[0].ty else {
        panic!("own parameter missing")
    };
    let wit_parser::Type::Id(result) = f.result.unwrap() else {
        panic!("own result missing")
    };
    assert_eq!(param, result);
    let wit_parser::TypeDefKind::Record(record) = &resolve.types[param].kind else {
        panic!("nested record missing")
    };
    assert_eq!(
        record
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["owner", "wide", "label", "parts"]
    );
    let wit_parser::Type::Id(option) = record.fields[0].ty else {
        panic!("owner option missing")
    };
    let wit_parser::TypeDefKind::Option(wit_parser::Type::Id(handle)) = resolve.types[option].kind
    else {
        panic!("own option missing")
    };
    assert!(
        matches!(resolve.types[handle].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Own(r))if r==resource)
    );
    let mut actual = interface
        .functions
        .keys()
        .map(|n| format!("api#{n}"))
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
        "public-file-aot local-nested-own local-defining-interface=true actual-nested-own-param-result=true complete-exports=true compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(PROGRAM),
        Sha256::digest(API)
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
#[test]
fn nested_local_owners_and_exact_data_survive_pending_round_trips() {
    let original = compile();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES")
        .map_or(10000usize, |v| v.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("local-nested-own-observed-{observe}"), &bytes);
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
                        panic!("local lifetime Store consumed: {e:#}; native={native:?}")
                    }
                }
            };
        }
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
        let api = instance.get_export_index(&mut store, None, "api").unwrap();
        let ctor = instance
            .get_export_index(&mut store, Some(&api), "[constructor]counter")
            .unwrap();
        let make = healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, ctor));
        let index = instance
            .get_export_index(&mut store, Some(&api), "[method]counter.read")
            .unwrap();
        let read = healthy!(instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "relay")
            .unwrap();
        let inspect =
            healthy!(instance.get_typed_func::<(Packet, u32), (Packet,)>(&mut store, index));
        let index = instance
            .get_export_index(&mut store, Some(&api), "retained")
            .unwrap();
        let retained =
            healthy!(instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, index));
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
            let owners = [
                healthy!(drive(make.call_async(&mut store, (values[0],)))).0,
                healthy!(drive(make.call_async(&mut store, (values[1],)))).0,
            ];
            assert!(owners.iter().all(|v| v.owned()));
            assert_eq!(owners[0].ty(), owners[1].ty());
            for i in 0..2 {
                assert_eq!(
                    healthy!(drive(read.call_async(&mut store, (owners[i],)))).0,
                    values[i]
                );
            }
            let first = scope % 2;
            let last = 1 - first;
            let tickets = [10, 20];
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(
                    inspect
                        .call_concurrent(accessor, (Packet::new(owners[0], values[0], scope), 10))
                );
                let mut b = pin!(
                    inspect
                        .call_concurrent(accessor, (Packet::new(owners[1], values[1], scope), 20))
                );
                let mut both = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    // call_concurrent first queues Wasm work. A host future
                    // which immediately returns Ready cannot run that queue;
                    // this independent guest call yields to the store driver.
                    // The caller has transferred both canonical owners; yielding
                    // via Source's retained getter does not reuse those handles.
                    let _ = retained.call_concurrent(accessor, (10,)).await?;
                    yield_to_store().await;
                    if trace.lock().unwrap().polled.len() == 2 {
                        both = true;
                        break;
                    }
                }
                wasmtime::ensure!(both, "both local calls never became genuinely Pending");
                accessor.with(|mut cx| cx.as_context_mut().gc(None))?;
                wasmtime::ensure!(
                    trace.lock().unwrap().destructors.is_empty(),
                    "callee destroyed caller backing"
                );
                for i in 0..2 {
                    wasmtime::ensure!(
                        retained.call_concurrent(accessor, (tickets[i],)).await?.0 == Ok(values[i]),
                        "local view expired while Pending"
                    );
                }
                if let Some(stats) = &stats {
                    let n = stats.call_concurrent(accessor, ()).await?.0;
                    wasmtime::ensure!(
                        n >> 32 == 2 && n & 0xffff_ffff <= 2,
                        "local backing count changed while Pending: {n}"
                    );
                }
                release(&trace, tickets[first]);
                let returned = if first == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                let returned = returned.check(values[first], scope)?;
                wasmtime::ensure!(
                    returned.owned() && returned.ty() == owners[0].ty(),
                    "local own result lost ownership/nominality"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, (tickets[first],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "retired local view stayed usable"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired local view entered Native read probe"
                );
                wasmtime::ensure!(
                    read.call_concurrent(accessor, (returned,)).await?.0 == values[first],
                    "caller owner lost its Source backing before disposal"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().destructors.is_empty(),
                    "callee invoked the local destructor"
                );
                returned.resource_drop_concurrent(accessor).await?;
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
                        .call_concurrent(accessor, (tickets[last],))
                        .await?
                        .0
                        == Ok(values[last]),
                    "caller disposal expired sibling"
                );
                if let Some(stats) = &stats {
                    let n = stats.call_concurrent(accessor, ()).await?.0;
                    wasmtime::ensure!(
                        n >> 32 == 1 && n & 0xffff_ffff <= 2,
                        "local backing sibling did not survive target disposal: {n}"
                    );
                }
                release(&trace, tickets[last]);
                let returned = if last == 0 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                let returned = returned.check(values[last], scope)?;
                wasmtime::ensure!(
                    returned.owned() && returned.ty() == owners[0].ty(),
                    "local own result lost ownership/nominality"
                );
                let reads = trace.lock().unwrap().reads.len();
                wasmtime::ensure!(
                    retained
                        .call_concurrent(accessor, (tickets[last],))
                        .await?
                        .0
                        == Err("expired".into()),
                    "sibling view did not expire"
                );
                wasmtime::ensure!(
                    trace.lock().unwrap().reads.len() == reads,
                    "expired sibling entered Native read probe"
                );
                wasmtime::ensure!(
                    read.call_concurrent(accessor, (returned,)).await?.0 == values[last],
                    "sibling owner lost its backing"
                );
                returned.resource_drop_concurrent(accessor).await?;
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|v| v);
            healthy!(result);
            healthy!(store.gc(None));
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.destructors, [values[first], values[last]]);
                assert_eq!(s.returned, [tickets[first], tickets[last]]);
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
                    let f = healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, name));
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                for name in &drivers {
                    let f = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, name));
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                }
            }
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "local-nested-own observed={observe} scope={scope} exact-wide-values=true Source-state-identity=true caller-canonical-destructors=2 expired-before-Native-probe=true sibling-Pending-after-real-drop=true pool-live=0 pool-slots<=2"
                );
            }
        }
        println!(
            "local-nested-own observed={observe} scopes={scopes} pairs={scopes} Source-caller-destructors={} native-IO={} callback-entry-GC={} actual-post-Pending-GC={} checked-return-GC={scopes} callee-disposals=0 nested-owning-param-result=true Source-move-aliases-expired=true one-selected-local-type=true drivers={} live=0",
            2 * scopes,
            2 * scopes,
            2 * scopes,
            2 * scopes,
            drivers.len()
        );
    }
}
