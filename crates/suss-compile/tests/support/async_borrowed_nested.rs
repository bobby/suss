//! Explicit nested loans through resolved freestanding and static imports.
use super::*;
use wasmtime::component::{ComponentType, Lift, Lower};

#[derive(ComponentType, Lift)]
#[component(record)]
struct Views {
    first: Resource<HostCounter>,
    rest: Vec<Resource<HostCounter>>,
    maybe: Option<Resource<HostCounter>>,
    outcome: Result<Resource<HostCounter>, String>,
    pair: (Resource<HostCounter>, String),
    value: u64,
    label: String,
}
#[derive(ComponentType, Lower)]
#[component(record)]
struct Report {
    value: u64,
    label: String,
    items: Vec<(u64, String)>,
}
type Reply = Result<(u64, String, Vec<(u64, String)>), String>;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [value label mode]
 (future
  (let [owner (host/open value) shape (mod mode 4)]
   (try
    (let [views (suss.wit/map->Views {:first owner :rest (vec (repeat shape owner))
                 :maybe (if (== shape 0) nil owner)
                 :outcome (if (== shape 1) (suss.result/err label) (suss.result/ok owner))
                 :pair (list owner label) :value value :label label})
          request (host/inspect views 10 (== (mod mode 3) 1))]
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "nested loan allowed close"))
     (let [reply (await request)]
      (when-not (== value (host/read owner)) (throw "nested loan changed owner"))
      (when (== (mod mode 3) 2) (throw [:caught label]))
      (if (suss.result/err? reply) reply
       (let [report (-> (suss.result/value reply) (assoc :label (str label "✓"))
                        (update :items conj (list value "tail")))]
        (suss.result/ok (list (:value report) (:label report) (:items report)))))))
    (catch :default error
     (if (and (vector? error) (= (nth error 0) :caught))
      (suss.result/err (str "caught:" (nth error 1))) (throw error)))
    (finally (suss.resource/close! owner))))))"#;
fn compile(static_import: bool, canonical: bool) -> Vec<u8> {
    let provider = if canonical { PROVIDER } else { "wire" };
    let inspect = "inspect:async func(views:views,ticket:u32,fail:bool)->result<report,string>;";
    let schema = format!(
        "package test:async-owned@1.0.0; interface storage {{ resource counter {{constructor(value:u64);read:func()->u64;{} }} {} record views {{first:borrow<counter>,rest:list<borrow<counter>>,maybe:option<borrow<counter>>,outcome:result<borrow<counter>,string>,pair:tuple<borrow<counter>,string>,value:u64,label:string}} record report {{value:u64,label:string,items:list<tuple<u64,string>>}} }} world api {{ import {}; export run:async func(value:u64,label:string,mode:u32)->result<tuple<u64,string,list<tuple<u64,string>>>,string>; }}",
        if static_import {
            inspect.replace("inspect:async", "inspect:static async")
        } else {
            String::new()
        },
        if static_import { "" } else { inspect },
        if canonical { "storage" } else { "wire:storage" },
    );
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{provider}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!(
                "{provider}#{}",
                if static_import {
                    "[static]counter.inspect"
                } else {
                    "inspect"
                }
            ),
            source: Symbol::namespaced("host", "inspect"),
        }],
        ..Default::default()
    };
    let mut resolved = wit_parser::Resolve::default();
    let package = resolved.push_str("api.wit", &schema).unwrap();
    let world = resolved.select_world(&[package], Some("api")).unwrap();
    let mut paths = Vec::new();
    let mut pending = 0;
    for (key, item) in &resolved.worlds[world].imports {
        let wit_parser::WorldItem::Interface { id, .. } = item else {
            panic!("unexpected root import")
        };
        for (name, f) in &resolved.interfaces[*id].functions {
            paths.push(format!("{}#{name}", resolved.name_world_key(key)));
            if f.kind.is_async() {
                if static_import {
                    assert!(matches!(f.kind, wit_parser::FunctionKind::AsyncStatic(_)))
                } else {
                    assert!(matches!(
                        f.kind,
                        wit_parser::FunctionKind::AsyncFreestanding
                    ))
                }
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
    paths.sort();
    mapped.sort();
    assert_eq!(paths, mapped);
    assert_eq!(pending, 1);
    println!(
        "public-file-aot borrowed-nested static={static_import} canonical={canonical} complete-paths={paths:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
impl Views {
    fn snapshots(&self, state: &State) -> wasmtime::Result<Vec<(u32, u64, usize)>> {
        let mut refs = vec![&self.first, &self.pair.0];
        refs.extend(self.rest.iter());
        if let Some(owner) = &self.maybe {
            refs.push(owner)
        }
        if let Ok(owner) = &self.outcome {
            refs.push(owner)
        }
        refs.into_iter()
            .map(|r| {
                assert!(
                    !r.owned(),
                    "every nested handle must be an actual canonical borrow"
                );
                let c = state.table.get(r)?;
                Ok((c.id, c.value, (&**c as *const Counter) as usize))
            })
            .collect()
    }
}
fn linker(static_import: bool, canonical: bool) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut provider = linker
        .instance(if canonical { PROVIDER } else { "wire" })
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
                ctx.gc(None)?;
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
            |mut ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                assert!(!owner.owned());
                let c = ctx.data().table.get(&owner)?;
                let (id, value) = (c.id, c.value);
                ctx.data().trace.lock().unwrap().reads.push(id);
                ctx.gc(None)?;
                Ok((value,))
            },
        )
        .unwrap();
    provider
        .func_wrap_concurrent(
            if static_import {
                "[static]counter.inspect"
            } else {
                "inspect"
            },
            |accessor, (views, ticket, fail): (Views, u32, bool)| {
                let physical = accessor.with(|mut a| views.snapshots(a.get()));
                Box::pin(async move {
                    let physical = physical?;
                    assert!(physical.len() >= 2);
                    assert!(physical.iter().all(|p| *p == physical[0]));
                    assert_eq!(physical[0].1, views.value);
                    assert_eq!(views.pair.1, views.label);
                    if let Err(label) = &views.outcome {
                        assert_eq!(label, &views.label)
                    }
                    let trace = accessor.with(|mut a| a.get().trace.clone());
                    trace.lock().unwrap().starts.insert(ticket, physical[0]);
                    let mut io = BorrowedIo {
                        trace: trace.clone(),
                        ticket,
                        id: physical[0].0,
                        healthy_return: false,
                    };
                    std::future::poll_fn(|cx| {
                        let actual = accessor.with(|mut a| views.snapshots(a.get()));
                        match actual {
                            Err(e) => return Poll::Ready(Err(e)),
                            Ok(p) => assert_eq!(p, physical),
                        }
                        let mut s = trace.lock().unwrap();
                        s.polled.insert(ticket);
                        if s.released.contains(&ticket) {
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    io.healthy_return = true;
                    trace.lock().unwrap().returned.push(ticket);
                    drop(io);
                    let result = if fail {
                        Err(views.label)
                    } else {
                        Ok(Report {
                            value: views.value,
                            label: views.label.clone(),
                            items: vec![(views.value, views.label), (0, "native".into())],
                        })
                    };
                    Ok((result,))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn nested_freestanding_and_static_loans_preserve_repeated_borrows_and_error_outcomes() {
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for static_import in [false, true] {
        for canonical in [false, true] {
            let original = compile(static_import, canonical);
            let observed = async_owned_result_stats::instrument(
                &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
            );
            assert!(observed.starts_with(&original));
            for (observe, bytes) in [(false, original), (true, observed)] {
                artifact(
                    &format!(
                        "async-borrowed-nested-static-{static_import}-canonical-{canonical}-observed-{observe}"
                    ),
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
                macro_rules! healthy {($r:expr)=>{match $r {Ok(v)=>v,Err(error)=>{
                drop(store);let s=trace.lock().unwrap();eprintln!("failed-nested-loan-store-consumed backing={:?} io={:?} live={:?}",s.backing_drops,s.io_drops,s.live);panic!("nested loan failed after Store retirement: {error:#}");
            }}};}
                let instance = healthy!(drive(
                    linker(static_import, canonical).instantiate_async(&mut store, &component)
                ));
                let run = instance
                    .get_typed_func::<(u64, String, u32), (Reply,)>(&mut store, "run")
                    .unwrap();
                for scope in 0..scopes {
                    *trace.lock().unwrap() = Trace::default();
                    store.set_fuel(100_000_000).unwrap();
                    let value = [u64::MAX, 9007199254740993, 1u64 << 63, 0, 43][scope % 5];
                    let label = ["ascii", "λ水", "a\0b", "😀✓", "", "longer-label", "ß"][scope % 7]
                        .to_owned();
                    let mode = (scope % 12) as u32;
                    let input_label = label.clone();
                    let result = drive(store.run_concurrent(async |accessor| {
                        let mut call =
                            pin!(run.call_concurrent(accessor, (value, input_label, mode)));
                        std::future::poll_fn(|cx| {
                            if let Poll::Ready(r) = call.as_mut().poll(cx) {
                                return Poll::Ready(Err(r.err().unwrap_or_else(|| {
                                    wasmtime::Error::msg(
                                        "nested call completed before native release",
                                    )
                                })));
                            }
                            let mut s = trace.lock().unwrap();
                            if s.polled.contains(&10) {
                                assert_eq!(s.live.len(), 1);
                                assert!(s.backing_drops.is_empty());
                                Poll::Ready(Ok(()))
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
                                w.wake()
                            }
                        }
                        call.await
                    }))
                    .and_then(|r| r);
                    let expected = match mode % 3 {
                        1 => Err(label.clone()),
                        2 => Err(format!("caught:{label}")),
                        _ => Ok((
                            value,
                            format!("{label}✓"),
                            vec![
                                (value, label.clone()),
                                (0, "native".into()),
                                (value, "tail".into()),
                            ],
                        )),
                    };
                    assert_eq!(healthy!(result).0, expected);
                    healthy!(store.gc(None));
                    assert!(store.data().table.is_empty());
                    {
                        let s = trace.lock().unwrap();
                        let id = s.starts[&10].0;
                        assert_eq!(s.starts.len(), 1);
                        assert_eq!(s.backing_drops, [id]);
                        assert_eq!(s.canonical_drops, [id]);
                        assert_eq!(s.io_drops, [10]);
                        assert_eq!(s.returned, [10]);
                        assert_eq!(s.reads, [id]);
                        assert!(s.live.is_empty())
                    }
                    if observe {
                        for (name, bound) in [
                            ("canonical-stats", 0),
                            ("async-ownership-stats", 384),
                            ("owned-result-stats", 1),
                        ] {
                            let f = instance
                                .get_typed_func::<(), (u64,)>(&mut store, name)
                                .unwrap();
                            let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                            assert_eq!(n & 0xffff_ffff, 0);
                            assert!(n >> 32 <= bound);
                        }
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                    assert_eq!(store.data().peak_rep, 0);
                }
                println!(
                    "async-borrowed-nested static={static_import} canonical={canonical} observed={observe} scopes={scopes} shapes=4 outcomes=3 physical-repeated-borrows=true exact-wide-Unicode=true source-assoc-conj=true checked-Pending-GC={scopes} checked-return-GC={scopes} backing-drops={scopes} IO-drops={scopes} live=0 native-slots<=1"
                );
            }
        }
    }
}
