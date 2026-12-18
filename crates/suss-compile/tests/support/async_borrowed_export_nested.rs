//! Recursive incoming borrows are independently scoped canonical entries, even
//! when many leaves refer to one caller-owned physical resource.
use super::*;
use wasmtime::component::{ComponentType, Lift, Lower};

const NESTED_PROVIDER: &str = "test:incoming-nested/storage@1.0.0";
#[derive(ComponentType, Lift, Lower)]
#[component(record)]
struct View {
    first: Resource<HostCounter>,
    rest: Vec<Resource<HostCounter>>,
    maybe: Option<Resource<HostCounter>>,
    outcome: Result<Resource<HostCounter>, String>,
    pair: (Resource<HostCounter>, String),
    value: u64,
    label: String,
}
#[derive(ComponentType, Lift, Lower)]
#[component(record)]
struct Packet {
    anchor: Resource<HostCounter>,
    payload: Option<Vec<View>>,
    value: u64,
    label: String,
}
#[derive(ComponentType, Lift, Lower, Debug, PartialEq)]
#[component(record)]
struct Report {
    identity: u32,
    value: u64,
    label: String,
    items: Vec<(u64, String)>,
}
type Reply = Result<Report, String>;

impl Packet {
    fn new(rep: u32, value: u64, label: &str, scope: usize) -> Self {
        let view = |variant: usize| View {
            first: Resource::new_borrow(rep),
            rest: (0..variant).map(|_| Resource::new_borrow(rep)).collect(),
            maybe: (variant != 0).then(|| Resource::new_borrow(rep)),
            outcome: if variant == 1 {
                Err(label.into())
            } else {
                Ok(Resource::new_borrow(rep))
            },
            pair: (Resource::new_borrow(rep), label.into()),
            value,
            label: label.into(),
        };
        let payload = match scope % 4 {
            0 => None,
            1 => Some(vec![]),
            2 => Some(vec![view((scope / 4) % 4)]),
            _ => Some(vec![view((scope / 4) % 4), view((scope / 4 + 1) % 4)]),
        };
        Self {
            anchor: Resource::new_borrow(rep),
            payload,
            value,
            label: label.into(),
        }
    }
    fn snapshots(&self, state: &State) -> wasmtime::Result<Vec<(u32, u64, usize)>> {
        let mut owners = vec![&self.anchor];
        if let Some(views) = &self.payload {
            for view in views {
                wasmtime::ensure!(
                    view.value == self.value
                        && view.label == self.label
                        && view.pair.1 == self.label,
                    "nested scalar/string fields changed"
                );
                if let Err(label) = &view.outcome {
                    wasmtime::ensure!(label == &self.label, "nested err field changed");
                }
                owners.extend([&view.first, &view.pair.0]);
                owners.extend(view.rest.iter());
                owners.extend(view.maybe.iter());
                if let Ok(owner) = &view.outcome {
                    owners.push(owner);
                }
            }
        }
        owners
            .into_iter()
            .map(|handle| {
                wasmtime::ensure!(!handle.owned(), "nested leaf acquired ownership");
                let owner = state.table.get(handle)?;
                wasmtime::ensure!(
                    owner.value == self.value,
                    "nested resource value differs from scalar field"
                );
                Ok((owner.id, owner.value, (&**owner as *const Counter) as usize))
            })
            .collect()
    }
}

const NESTED_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn view-owners [view]
 (let [base (into [(:first view) (nth (:pair view) 0)] (:rest view))
       base (if (some? (:maybe view)) (conj base (:maybe view)) base)]
  (if (suss.result/ok? (:outcome view)) (conj base (suss.result/value (:outcome view))) base)))
(defn owners [packet]
 (reduce (fn [acc view] (into acc (view-owners view))) [(:anchor packet)]
  (or (:payload packet) [])))
(defn retained [ticket index]
 (try (suss.result/ok (host/read (nth (owners (get @held ticket)) index)))
  (catch :default error (suss.result/err "expired"))))
(defn open [value] (host/open value))
(defn read [owner] (host/read owner))
(defn identity [owner] (host/identity owner))
(defn run [packet ticket fail source-error]
 (future
  (swap! held assoc ticket packet)
  (let [value (:value packet) label (:label packet) id (host/identity (:anchor packet))]
   (doseq [owner (owners packet)]
    (when-not (and (== value (host/read owner)) (== id (host/identity owner))
                  (rejected (fn [] (suss.resource/close! owner)))
                  (rejected (fn [] (suss.resource/await-borrows owner))))
     (throw "recursive incoming view acquired ownership or changed identity")))
   (try
    (let [reply (await (host/inspect packet ticket fail false))]
     (if (suss.result/err? reply) reply
      (do
       (when source-error (throw [:caught label]))
       (suss.result/ok (-> (suss.result/value reply) (assoc :label (str label "✓"))
                (update :items conj (list value "tail")))))))
    (catch :default error
     (if (= error [:caught label]) (suss.result/err (str "caught:" label)) (throw error)))
    (finally
     (doseq [owner (owners packet)]
      (when-not (and (== value (host/read owner)) (== id (host/identity owner)))
       (throw "recursive borrow expired before Source cleanup"))))))))"#;

fn schema(static_export: bool, canonical: bool) -> String {
    let function = "inspect:async func(packet:packet,ticket:u32,fail:bool,source-error:bool)->result<report,string>;";
    format!(
        r#"package test:incoming-nested@1.0.0;
interface storage {{
 resource counter {{ constructor(value:u64); read:func()->u64; identity:func()->u32; {} }}
 record view {{first:borrow<counter>,rest:list<borrow<counter>>,maybe:option<borrow<counter>>,outcome:result<borrow<counter>,string>,pair:tuple<borrow<counter>,string>,value:u64,label:string}}
 record packet {{anchor:borrow<counter>,payload:option<list<view>>,value:u64,label:string}}
 record report {{identity:u32,value:u64,label:string,items:list<tuple<u64,string>>}}
 {}
}}
world api {{ import {}; export service:storage; export mirror:storage;
 export retained:func(ticket:u32,index:u32)->result<u64,string>; }}"#,
        if static_export {
            function.replace("inspect:async", "inspect:static async")
        } else {
            String::new()
        },
        if static_export { "" } else { function },
        if canonical {
            "storage"
        } else {
            "maker:storage"
        }
    )
}
fn compile_nested(static_export: bool, canonical: bool) -> Vec<u8> {
    let api = schema(static_export, canonical);
    let provider = if canonical { NESTED_PROVIDER } else { "maker" };
    let member = if static_export {
        "[static]counter.inspect"
    } else {
        "inspect"
    };
    let mut exports = vec![("retained".into(), Symbol::namespaced("app", "retained"))];
    for alias in ["service", "mirror"] {
        for (function, source) in [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            (member, "run"),
        ] {
            exports.push((
                format!("{alias}#{function}"),
                Symbol::namespaced("app", source),
            ));
        }
    }
    let options = AotOptions {
        exports,
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(name, source)| {
            (
                format!("{provider}#{name}"),
                Symbol::namespaced("host", source),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{provider}#{member}"),
            source: Symbol::namespaced("host", "inspect"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &api).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        let mut paths = vec![];
        for (key, item) in items {
            let name = resolve.name_world_key(key);
            match item {
                wit_parser::WorldItem::Interface { id, .. } => {
                    for (member, f) in &resolve.interfaces[*id].functions {
                        paths.push(format!("{name}#{member}"));
                        if f.kind.is_async() {
                            assert!(if static_export {
                                matches!(f.kind, wit_parser::FunctionKind::AsyncStatic(_))
                            } else {
                                matches!(f.kind, wit_parser::FunctionKind::AsyncFreestanding)
                            });
                        }
                    }
                }
                wit_parser::WorldItem::Function(_) => paths.push(name),
                wit_parser::WorldItem::Type { .. } => (),
            }
        }
        let mut mapped = if importing {
            options
                .imports
                .iter()
                .map(|m| m.0.clone())
                .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
                .collect::<Vec<_>>()
        } else {
            options
                .exports
                .iter()
                .map(|m| m.0.clone())
                .collect::<Vec<_>>()
        };
        paths.sort();
        mapped.sort();
        assert_eq!(paths, mapped);
    }
    assert_eq!(options.exports.len(), 9);
    println!(
        "public-file-aot incoming-nested static={static_export} canonical={canonical} complete-imports=4 complete-exports=9 upstream-kind=true compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, NESTED_SOURCE).unwrap();
    std::fs::write(&wit, api).unwrap();
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}

fn nested_linker(static_export: bool, canonical: bool) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut provider = linker
        .instance(if canonical { NESTED_PROVIDER } else { "maker" })
        .unwrap();
    provider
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
    provider
        .func_wrap(
            "[constructor]counter",
            |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| Ok((fresh(&mut ctx, value)?,)),
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "read acquired ownership");
                let c = ctx.data().table.get(&owner)?;
                ctx.data().trace.lock().unwrap().reads.push(c.id);
                Ok((c.value,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.identity",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "identity acquired ownership");
                Ok((ctx.data().table.get(&owner)?.id,))
            },
        )
        .unwrap();
    provider
        .func_wrap_concurrent(
            if static_export {
                "[static]counter.inspect"
            } else {
                "inspect"
            },
            |accessor, (packet, ticket, fail, source_error): (Packet, u32, bool, bool)| {
                let prepared = accessor.with(|mut a| {
                    wasmtime::ensure!(
                        !source_error,
                        "Source-only error flag crossed native boundary"
                    );
                    let physical = packet.snapshots(a.get())?;
                    wasmtime::ensure!(
                        physical.iter().all(|p| *p == physical[0]),
                        "recursive physical identity differs"
                    );
                    let trace = a.get().trace.clone();
                    trace.lock().unwrap().starts.insert(ticket, physical[0]);
                    Ok::<_, wasmtime::Error>((physical, trace))
                });
                Box::pin(async move {
                    let (physical, trace) = prepared?;
                    let io = BorrowIo {
                        ticket,
                        trace: trace.clone(),
                    };
                    std::future::poll_fn(|cx| {
                        let actual = accessor.with(|mut a| packet.snapshots(a.get()));
                        match actual {
                            Err(e) => return Poll::Ready(Err(e)),
                            Ok(actual) => {
                                if actual != physical {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "nested backing changed across Pending",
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
                    let reply = if fail {
                        Err(format!("typed:{}", packet.label))
                    } else {
                        Ok(Report {
                            identity: physical[0].0,
                            value: packet.value,
                            label: packet.label.clone(),
                            items: physical
                                .iter()
                                .map(|p| (p.1, packet.label.clone()))
                                .collect(),
                        })
                    };
                    Ok((reply,))
                })
            },
        )
        .unwrap();
    linker
}

fn expected_reply(
    id: u32,
    value: u64,
    label: &str,
    leaves: usize,
    fail: bool,
    source_error: bool,
) -> Reply {
    if fail {
        Err(format!("typed:{label}"))
    } else if source_error {
        Err(format!("caught:{label}"))
    } else {
        let mut items = vec![(value, label.to_owned()); leaves];
        items.push((value, "tail".into()));
        Ok(Report {
            identity: id,
            value,
            label: format!("{label}✓"),
            items,
        })
    }
}

#[test]
fn recursive_incoming_views_survive_pending_static_and_freestanding_exports() {
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_NESTED_SCOPES")
        .map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for static_export in [true, false] {
        for canonical in [false, true] {
            let original = compile_nested(static_export, canonical);
            let observed = async_owned_result_stats::instrument(
                &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
            );
            assert!(observed.starts_with(&original));
            for (observe, bytes) in [(false, original), (true, observed)] {
                artifact(
                    &format!(
                        "incoming-nested-static-{static_export}-canonical-{canonical}-observed-{observe}"
                    ),
                    &bytes,
                );
                let component = Component::new(engine(), &bytes).unwrap();
                assert_eq!(
                    component
                        .component_type()
                        .imports(engine())
                        .map(|(name, _)| name)
                        .collect::<Vec<_>>(),
                    [if canonical { NESTED_PROVIDER } else { "maker" }]
                );
                let drivers = if observe {
                    super::super::driver_exports(&bytes)
                } else {
                    vec![]
                };
                assert_eq!(drivers.len(), if observe { 2 } else { 0 });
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
                macro_rules! healthy {($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let state=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);eprintln!("incoming-nested-failed-Store-consumed live={:?} physical={:?} canonical={:?} IO={:?}",state.live,state.backing_drops,state.canonical_drops,state.io_drops);panic!("nested incoming failure after Store retirement: {error:#}")}}};}
                let instance = healthy!(drive(
                    nested_linker(static_export, canonical)
                        .instantiate_async(&mut store, &component)
                ));
                let member = if static_export {
                    "[static]counter.inspect"
                } else {
                    "inspect"
                };
                let service = instance
                    .get_export_index(&mut store, None, "service")
                    .unwrap();
                let mirror = instance
                    .get_export_index(&mut store, None, "mirror")
                    .unwrap();
                let a = instance
                    .get_export_index(&mut store, Some(&service), member)
                    .unwrap();
                let b = instance
                    .get_export_index(&mut store, Some(&mirror), member)
                    .unwrap();
                let run = instance
                    .get_typed_func::<(Packet, u32, bool, bool), (Reply,)>(&mut store, a)
                    .unwrap();
                let alt = instance
                    .get_typed_func::<(Packet, u32, bool, bool), (Reply,)>(&mut store, b)
                    .unwrap();
                let retained = instance
                    .get_typed_func::<(u32, u32), (Result<u64, String>,)>(&mut store, "retained")
                    .unwrap();
                let mut total_leaves = 0usize;
                for scope in 0..scopes {
                    {
                        let mut state = trace.lock().unwrap();
                        assert!(state.live.is_empty());
                        *state = Trace::default();
                    }
                    store.set_fuel(100_000_000).unwrap();
                    let values = [
                        [u64::MAX, 1 << 63, 9007199254740993, 0, 29][scope % 5],
                        [
                            u64::MAX - 17,
                            (1 << 63) + 7,
                            9007199254740995,
                            1,
                            88,
                            1024,
                            57,
                        ][scope % 7],
                    ];
                    let labels = [
                        format!("nested-λ𝄞-\0-{scope}-10"),
                        format!("nested-λ𝄞-\0-{scope}-20"),
                    ];
                    let owners = [
                        healthy!(fresh(&mut store.as_context_mut(), values[0])),
                        healthy!(fresh(&mut store.as_context_mut(), values[1])),
                    ];
                    let reps = owners.each_ref().map(|o| o.rep());
                    let physical = owners.each_ref().map(|h| {
                        let o = store.data().table.get(h).unwrap();
                        (o.id, o.value, (&**o as *const Counter) as usize)
                    });
                    let packets = [
                        Packet::new(reps[0], values[0], &labels[0], scope),
                        Packet::new(reps[1], values[1], &labels[1], scope),
                    ];
                    let leaves = packets
                        .each_ref()
                        .map(|p| p.snapshots(store.data()).unwrap().len());
                    total_leaves += leaves.iter().sum::<usize>();
                    let fail = [scope % 11 == 0, scope % 13 == 0];
                    let source_error = [scope % 3 == 1, scope % 7 == 2];
                    let replies = [
                        expected_reply(
                            physical[0].0,
                            values[0],
                            &labels[0],
                            leaves[0],
                            fail[0],
                            source_error[0],
                        ),
                        expected_reply(
                            physical[1].0,
                            values[1],
                            &labels[1],
                            leaves[1],
                            fail[1],
                            source_error[1],
                        ),
                    ];
                    let first = if scope % 2 == 0 { 10 } else { 20 };
                    let [packet_a, packet_b] = packets;
                    let result = drive(store.run_concurrent(async |accessor| {
                        let mut a = pin!(
                            run.call_concurrent(accessor, (packet_a, 10, fail[0], source_error[0]))
                        );
                        let mut b =
                            pin!((if scope % 4 < 2 { &run } else { &alt }).call_concurrent(
                                accessor,
                                (packet_b, 20, fail[1], source_error[1])
                            ));
                        std::future::poll_fn(|cx| {
                            async_owned_nested::require_pending(a.as_mut(), cx)?;
                            async_owned_nested::require_pending(b.as_mut(), cx)?;
                            let state = trace.lock().unwrap();
                            if state.polled.len() == 2 {
                                if state.starts[&10] != physical[0]
                                    || state.starts[&20] != physical[1]
                                {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "caller identity differs at nested provider",
                                    )));
                                }
                                Poll::Ready(Ok::<_, wasmtime::Error>(()))
                            } else {
                                Poll::Pending
                            }
                        })
                        .await?;
                        accessor.with(|mut a| a.as_context_mut().gc(None))?;
                        for i in 0..2 {
                            for leaf in 0..leaves[i] {
                                wasmtime::ensure!(
                                    retained
                                        .call_concurrent(
                                            accessor,
                                            ((i as u32 + 1) * 10, leaf as u32)
                                        )
                                        .await?
                                        .0
                                        == Ok(values[i]),
                                    "live nested view expired"
                                );
                            }
                        }
                        {
                            let mut state = trace.lock().unwrap();
                            state.released.insert(first);
                            for w in state.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        let index = usize::from(first == 20);
                        let sibling = 1 - index;
                        let last = 30 - first;
                        let reply = if first == 10 {
                            a.as_mut().await?.0
                        } else {
                            b.as_mut().await?.0
                        };
                        wasmtime::ensure!(
                            reply == replies[index],
                            "first independently decoded nested outcome changed: {reply:?}"
                        );
                        let reads = trace.lock().unwrap().reads.len();
                        for leaf in 0..leaves[index] {
                            wasmtime::ensure!(
                                retained
                                    .call_concurrent(accessor, (first, leaf as u32))
                                    .await?
                                    .0
                                    == Err("expired".into()),
                                "completed nested leaf remained live"
                            );
                        }
                        wasmtime::ensure!(
                            trace.lock().unwrap().reads.len() == reads,
                            "expired nested leaf entered native read"
                        );
                        for leaf in 0..leaves[sibling] {
                            wasmtime::ensure!(
                                retained
                                    .call_concurrent(accessor, (last, leaf as u32))
                                    .await?
                                    .0
                                    == Ok(values[sibling]),
                                "target expiration affected sibling leaf"
                            );
                        }
                        accessor.with(|mut a| {
                            let mut ctx = a.as_context_mut();
                            let o = ctx
                                .data()
                                .table
                                .get(&Resource::<HostCounter>::new_borrow(reps[index]))?;
                            wasmtime::ensure!(
                                (o.id, o.value, (&**o as *const Counter) as usize)
                                    == physical[index],
                                "caller backing changed"
                            );
                            drop(
                                ctx.data_mut()
                                    .table
                                    .delete(Resource::<HostCounter>::new_own(reps[index]))?,
                            );
                            ctx.gc(None)?;
                            Ok::<_, wasmtime::Error>(())
                        })?;
                        {
                            let mut state = trace.lock().unwrap();
                            wasmtime::ensure!(
                                state.live.len() == 1
                                    && state.io_drops == [first]
                                    && state.canonical_drops.is_empty(),
                                "caller disposal affected Pending sibling"
                            );
                            state.released.insert(last);
                            for w in state.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        let reply = if last == 10 { a.await?.0 } else { b.await?.0 };
                        wasmtime::ensure!(
                            reply == replies[sibling],
                            "sibling independently decoded nested outcome changed"
                        );
                        let reads = trace.lock().unwrap().reads.len();
                        for leaf in 0..leaves[sibling] {
                            wasmtime::ensure!(
                                retained
                                    .call_concurrent(accessor, (last, leaf as u32))
                                    .await?
                                    .0
                                    == Err("expired".into()),
                                "sibling nested leaf remained live"
                            );
                        }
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
                            ("async-ownership-stats", 64),
                            ("owned-result-stats", 2),
                        ] {
                            let f = instance
                                .get_typed_func::<(), (u64,)>(&mut store, name)
                                .unwrap();
                            let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                            assert_eq!(n & 0xffff_ffff, 0);
                            if name == "async-ownership-stats" {
                                assert_eq!(n >> 32, bound);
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
                    if scope < 4 || (scope + 1) % 1000 == 0 {
                        println!(
                            "incoming-nested static={static_export} canonical={canonical} observed={observe} scope={scope} leaves={} caller-disposals=2 native-IO=2 all-leaves-expire-before-native=true sibling-isolated=true",
                            leaves.iter().sum::<usize>()
                        );
                    }
                }
                assert!(store.data().peak_rep <= 1);
                println!(
                    "incoming-nested static={static_export} canonical={canonical} observed={observe} scopes={scopes} pairs={scopes} borrowed-leaves={total_leaves} caller-disposals={} native-IO={} checked-Pending-GC={} checked-return-GC={scopes} shapes=4 inner-shapes=4 normal-typed-Source-errors=true source-assoc-conj=true all-leaves-expire-before-native=true canonical-owner-destructor-calls=0 driver-queries-per-pair={} live=0 native-slots<=2",
                    2 * scopes,
                    2 * scopes,
                    2 * scopes,
                    drivers.len()
                );
            }
        }
    }
}
