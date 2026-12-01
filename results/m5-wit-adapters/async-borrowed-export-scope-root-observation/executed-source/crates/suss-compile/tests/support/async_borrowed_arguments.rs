//! Complete argument validation precedes mixed own/borrow handoff and allocation.
use super::*;
use wasmtime::component::{ComponentType, Lift};
#[path = "async_allocation_attempts.rs"]
mod attempts;
const API: &str = r#"package test:borrowed-arguments@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;}
 record view {owner:borrow<counter>,wide:u64,label:string}
 mixed:async func(taken:option<own<counter>>,views:list<view>,ticket:u32)->tuple<u64,string>;
}
world api {import wire:storage;export run:async func(value:u64,label:string,row:u32,invalid:bool)->tuple<u64,string>;}
"#;
const CANONICAL: &str = "test:borrowed-arguments/storage@1.0.0";
const CASES: u32 = 12;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [value label row invalid]
 (future
  (let [owner (host/open value) donor (host/open value) closed (host/open value)
        view {:owner owner :wide value :label label} views [view view]]
   (suss.resource/close! closed)
   (try
    (when invalid
     (let [effects (atom [])
           bad-views (case row
             0 [(assoc view :owner 7)]
             1 [(dissoc view :owner)]
             2 [(assoc view :label 7)]
             3 [(assoc view :wide -1)]
             4 "not-a-list"
             5 [(assoc view :owner closed)]
             8 [view (assoc view :owner closed)]
             views)
           taken (case row 7 [:some owner] 9 [:some 123] 10 [:unknown] [:some donor])]
      (when-not
       (rejected (fn []
        (host/mixed
         (do (swap! effects conj :taken) taken)
         (do (swap! effects conj :views) (if (== row 11) (throw :argument) bad-views))
         (do (swap! effects conj :ticket) (if (== row 6) -1 900)))))
       (throw "invalid mixed borrowed argument reached native provider"))
      (when-not (= @effects (if (== row 11) [:taken :views] [:taken :views :ticket]))
       (throw "mixed borrowed source argument order changed"))))
    (when-not (and (== (host/read owner) value) (== (host/read donor) value))
     (throw "invalid borrowed arguments changed an earlier owner"))
    (let [request (host/mixed [:some donor] views 10)]
     (when-not (rejected (fn [] (host/read donor))) (throw "valid owning donor did not move"))
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "valid loan permitted early close"))
     (let [reply (await request)]
      (when-not (and (== (nth reply 0) value) (= (nth reply 1) label) (== (host/read owner) value))
       (throw "mixed borrowed reply changed exact payload"))
      reply))
    (finally
     (await (suss.resource/await-borrows owner))
     (suss.resource/close! owner))))))"#;

#[derive(ComponentType, Lift)]
#[component(record)]
struct View {
    owner: Resource<HostCounter>,
    wide: u64,
    label: String,
}
fn provider(canonical: bool) -> &'static str {
    if canonical { CANONICAL } else { "wire" }
}
fn compile(canonical: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = if canonical {
        API.replace("import wire:storage", "import storage")
    } else {
        API.into()
    };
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
                format!("{}#{path}", provider(canonical)),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{}#mixed", provider(canonical)),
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
            panic!("unexpected root import")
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
    println!(
        "public-file-aot borrowed-mixed-arguments canonical={canonical} selected-paths={actual:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
pub(super) fn linker(canonical: bool) -> Linker<State> {
    linker_with_fault(canonical, None)
}
pub(super) fn linker_with_fault(canonical: bool, fault: Option<&'static str>) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut instance = linker.instance(provider(canonical)).unwrap();
    instance
        .resource(
            "counter",
            ResourceType::host::<HostCounter>(),
            move |mut ctx: StoreContextMut<'_, State>, rep| {
                if fault == Some("native-cleanup") {
                    let owner = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(rep))?;
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .canonical_drops
                        .push(owner.id);
                    return Err(wasmtime::Error::msg("borrowed-native-cleanup-fault"));
                }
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
            move |mut ctx: StoreContextMut<'_, State>, (value,): (u64,)| {
                if fault.is_some() && value == 123 {
                    ctx.data().trace.lock().unwrap().reads.push(999);
                }
                Ok((fresh(&mut ctx, value)?,))
            },
        )
        .unwrap();
    instance
        .func_wrap(
            "[method]counter.read",
            |ctx: StoreContextMut<'_, State>, (owner,): (Resource<HostCounter>,)| {
                wasmtime::ensure!(!owner.owned(), "read receiver was not borrowed");
                Ok((ctx.data().table.get(&owner)?.value,))
            },
        )
        .unwrap();
    instance
        .func_wrap_concurrent(
            "mixed",
            move |accessor, (taken, views, ticket): (Option<Resource<HostCounter>>, Vec<View>, u32)| {
                let trace = accessor.with(|mut a| a.get().trace.clone());
                trace.lock().unwrap().reads.push(1000 + ticket);
                Box::pin(async move {
                    wasmtime::ensure!(ticket == 10 || (fault.is_some() && ticket == 20), "invalid argument reached native entry");
                    let taken =
                        taken.ok_or_else(|| wasmtime::Error::msg("missing valid owned donor"))?;
                    wasmtime::ensure!(taken.owned() && views.len() == 2, "wrong ownership/shape");
                    let physical = accessor.with(|mut a| {
                        let state = a.get();
                        let donor = state.table.get(&taken)?;
                        let mut expected = None;
                        for view in &views {
                            wasmtime::ensure!(
                                !view.owner.owned(),
                                "nested owner was not a canonical borrow"
                            );
                            let owner = state.table.get(&view.owner)?;
                            let actual =
                                (owner.id, owner.value, (&**owner as *const Counter) as usize);
                            wasmtime::ensure!(
                                owner.id != donor.id
                                    && view.wide == owner.value
                                    && views[0].label == view.label,
                                "physical identity or independently decoded view changed"
                            );
                            if let Some(old) = expected {
                                wasmtime::ensure!(
                                    old == actual,
                                    "repeated borrow changed physical owner"
                                );
                            } else {
                                expected = Some(actual);
                            }
                        }
                        Ok::<_, wasmtime::Error>(expected.unwrap())
                    })?;
                    trace.lock().unwrap().starts.insert(ticket, physical);
                    let mut io = BorrowedIo {
                        trace: trace.clone(),
                        ticket,
                        id: physical.0,
                        healthy_return: false,
                    };
                    std::future::poll_fn(|cx| {
                        let alive = accessor.with(|mut a| {
                            for view in &views {
                                let owner = a.get().table.get(&view.owner)?;
                                wasmtime::ensure!(
                                    (owner.id, owner.value, (&**owner as *const Counter) as usize)
                                        == physical,
                                    "pending borrowed backing changed"
                                );
                            }
                            Ok::<_, wasmtime::Error>(())
                        });
                        if let Err(error) = alive {
                            return Poll::Ready(Err(error));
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
                    if fault == Some("native-operation") && ticket == 10 {
                        return Err(wasmtime::Error::msg("borrowed-native-operation-fault"));
                    }
                    io.healthy_return = true;
                    trace.lock().unwrap().returned.push(ticket);
                    drop(io);
                    let donor = accessor.with(|mut a| a.get().table.delete(taken))?;
                    drop(donor);
                    Ok(((physical.1, views[0].label.clone()),))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn nested_mixed_ownership_arguments_reject_before_handoff_and_preserve_source_order() {
    check(false);
}
#[test]
fn invalid_mixed_borrow_arguments_enter_no_extra_transfer_allocator() {
    check(true);
}
fn check(counted: bool) {
    for canonical in [false, true] {
        let original = compile(canonical);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, production) in [(false, original), (true, observed)] {
            let label = format!(
                "borrowed-arguments-counted-{counted}-canonical-{canonical}-observed-{observe}"
            );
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
                    .collect::<Vec<_>>(),
                [provider(canonical)]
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
            macro_rules! healthy {($r:expr)=>{match $r {Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-borrowed-arguments-store-consumed entries={:?} starts={:?} backing={:?} io={:?} live={:?}",s.reads,s.starts,s.backing_drops,s.io_drops,s.live);panic!("borrowed arguments failed after Store retirement: {error:#}");}}};}
            store.set_fuel(100_000_000).unwrap();
            let instance = healthy!(drive(
                linker(canonical).instantiate_async(&mut store, &component)
            ));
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
            for row in 0..CASES {
                let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][row as usize % 5];
                let label = format!("guard-{} λ\u{0}🦀", row % 7);
                for invalid in [false, true] {
                    *trace.lock().unwrap() = Trace::default();
                    store.set_fuel(100_000_000).unwrap();
                    let first = store.data().next;
                    let mut before = [0; 2];
                    if let Some(counters) = &counters {
                        for (i, counter) in counters.iter().enumerate() {
                            before[i] = healthy!(drive(counter.call_async(&mut store, ()))).0;
                        }
                    }
                    let result=drive(store.run_concurrent(async |accessor|{
                        let mut call=pin!(run.call_concurrent(accessor,(value,label.clone(),row,invalid)));
                        std::future::poll_fn(|cx|{
                            super::super::async_owned_nested::require_pending(call.as_mut(),cx)?;
                            let mut s=trace.lock().unwrap();
                            if s.polled.contains(&10){
                                if !(s.reads==[1010] && s.starts.len()==1 && s.live.len()==2 && s.backing_drops==[first+2]) {return Poll::Ready(Err(wasmtime::Error::msg("invalid call entered or changed an owner before valid Pending I/O")));}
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
                        assert_eq!(
                            delta[1], 1,
                            "only the valid call enters its import-frame allocator"
                        );
                        if invalid {
                            assert_eq!(
                                delta,
                                control_delta.take().unwrap(),
                                "invalid call adds no actual canonical/frame allocation attempts"
                            );
                        } else {
                            control_delta = Some(delta);
                        }
                        println!(
                            "borrowed-arguments-allocation canonical={canonical} observed={observe} row={row} invalid={invalid} canonical-delta={} frame-delta={}",
                            delta[0], delta[1]
                        );
                    }
                    healthy!(store.gc(None));
                    assert!(store.data().table.is_empty());
                    {
                        let s = trace.lock().unwrap();
                        assert_eq!(s.reads, [1010]);
                        assert_eq!(s.starts[&10].0, first);
                        assert_eq!(s.backing_drops, [first + 2, first + 1, first]);
                        assert_eq!(s.canonical_drops, [first + 2, first]);
                        assert_eq!(s.io_drops, [10]);
                        assert_eq!(s.returned, [10]);
                        assert!(s.live.is_empty());
                    }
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
                    assert!(store.data().peak_rep <= 2);
                }
            }
            println!(
                "borrowed-arguments counted={counted} canonical={canonical} observed={observe} cases={CASES} pairs={CASES} calls={} backing-drops={} io-drops={} source-order=true mixed-own-borrow-and-closed-rejected-before-native=true checked-Pending-GC={} checked-return-GC={} live=0 native-slots<=3",
                2 * CASES,
                6 * CASES,
                2 * CASES,
                2 * CASES,
                2 * CASES
            );
        }
    }
}
