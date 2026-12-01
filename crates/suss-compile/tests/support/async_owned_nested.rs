//! Typed nested ownership through actual pending imports and exported calls.
//! Nested typed own resources through actual async imports AND exported calls.
use super::*;

#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
pub(super) struct Parcel {
    owner: Resource<HostCounter>,
    info: (u64, String),
}
pub(super) type Packet = Option<Vec<Parcel>>;
pub(super) type Reply = Result<Packet, String>;
pub(super) const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn owners [packet] (if (= (nth packet 0) :none) [] (mapv :owner (nth packet 1))))
(defn snapshot [values] (mapv (fn [owner] [(host/identity owner) (host/read owner)]) values))
(defn moved [values] (every? (fn [owner] (rejected (fn [] (host/read owner)))) values))
(defn run [packet ticket fail]
 (future
  (let [before-owners (owners packet) before (snapshot before-owners)
        request (host/nested packet ticket fail)]
   (if (moved before-owners) nil (throw "nested handoff did not commit every old alias"))
   (let [returned (await request)
         reply (try (throw [:source-caught returned])
                (catch :default error
                 (if (= (nth error 0) :source-caught) (nth error 1) (throw error))))]
    (if (moved before-owners) nil (throw "nested return revived an old alias"))
    (if (= (nth reply 0) :ok)
     (if (= before (snapshot (owners (nth reply 1)))) nil (throw "nested physical identity/value changed")) nil)
    reply))))"#;

pub(super) const WORLD: &str = r#"world api { import storage;use storage.{parcel}; export run:async func(value:option<list<parcel>>,ticket:u32,fail:bool)->result<option<list<parcel>>,string>; }"#;
fn compile() -> Vec<u8> {
    compile_source(SOURCE, WORLD, &["run"])
}
pub(super) fn compile_source(source_text: &str, world: &str, exports: &[&str]) -> Vec<u8> {
    compile_source_with_static(source_text, world, exports, false)
}
pub(super) fn compile_source_with_static(source_text: &str, world: &str, exports: &[&str], static_imports: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let prefix = if static_imports {
        r#"package test:async-owned@1.0.0;
interface storage {
 resource counter {
  constructor(value:u64);read:func()->u64;identity:func()->u32;
  nested:static async func(value:option<list<parcel>>,ticket:u32,fail:bool)->result<option<list<parcel>>,string>;
  relay:static async func(value:own<counter>,ticket:u32)->own<counter>;
  consume:static async func(value:own<counter>,ticket:u32,fail:bool)->result<u64,string>;
 }
 record parcel { owner:own<counter>,info:tuple<u64,string>, }
}
"#.to_owned()
    } else {
        WIT[..WIT.find("world api").unwrap()].replace(" relay:async", " record parcel { owner:own<counter>,info:tuple<u64,string>, }\n nested:async func(value:option<list<parcel>>,ticket:u32,fail:bool)->result<option<list<parcel>>,string>;\n relay:async")
    };
    let schema = prefix + world;
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: exports
            .iter()
            .map(|name| ((*name).into(), Symbol::namespaced("app", *name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: ["relay", "consume", "nested"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: format!("{PROVIDER}#{}", pending_import_name(n, static_imports)),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    let mut selected = wit_parser::Resolve::default();
    let package = selected.push_str("api.wit", &schema).unwrap();
    let selected_world = selected.select_world(&[package], Some("api")).unwrap();
    let mut paths = Vec::new();
    let mut pending_kinds = 0;
    for (key, item) in &selected.worlds[selected_world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for (name, function) in &selected.interfaces[*id].functions {
                paths.push(format!("{}#{name}", selected.name_world_key(key)));
                if function.kind.is_async() {
                    if static_imports { assert!(matches!(function.kind, wit_parser::FunctionKind::AsyncStatic(_))); }
                    else { assert!(matches!(function.kind, wit_parser::FunctionKind::AsyncFreestanding)); }
                    pending_kinds += 1;
                }
            }
        }
    }
    let mut mappings = options.imports.iter().map(|(path, _)| path.clone())
        .chain(options.async_imports.iter().map(|mapping| mapping.wit_name.clone())).collect::<Vec<_>>();
    paths.sort(); mappings.sort(); assert_eq!(paths, mappings); assert_eq!(pending_kinds, 3);
    println!("nested-owned-resolved-paths={paths:?} static-imports={static_imports}");
    println!(
        "public-file-aot nested-owned static-imports={static_imports} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let b = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&b)
        .unwrap();
    b
}
fn native_linker() -> Linker<State> {
    native_linker_with_failure(None)
}
pub(super) fn native_linker_with_failure(fail_ticket: Option<u32>) -> Linker<State> {
    native_linker_with_failure_and_static(fail_ticket, false)
}
pub(super) fn native_linker_with_failure_and_static(fail_ticket: Option<u32>, static_imports: bool) -> Linker<State> {
    let mut l = linker_with_static_imports(static_imports);
    l.instance(PROVIDER)
        .unwrap()
        .func_wrap_concurrent(
            &pending_import_name("nested", static_imports),
            move |accessor, (packet, ticket, fail): (Packet, u32, bool)| {
                let (owned, trace) = accessor.with(|mut access| {
                    let mut ctx = access.as_context_mut();
                    let trace = ctx.data().trace.clone();
                    let owned = packet.map(|values| {
                        values
                            .into_iter()
                            .enumerate()
                            .map(|(index, p)| {
                                assert!(p.owner.owned());
                                let owner = ctx.data_mut().table.delete(p.owner).unwrap();
                                let address = (&*owner as *const Counter) as usize;
                                let scope = trace.lock().unwrap().mode;
                                assert_eq!(
                                    p.info,
                                    (
                                        owner.value.wrapping_add(17),
                                        format!("nested-λ𝄞-{ticket}-{index}-{scope}")
                                    )
                                );
                                assert!(
                                    trace
                                        .lock()
                                        .unwrap()
                                        .starts
                                        .insert(
                                            ticket * 10 + index as u32,
                                            (owner.id, owner.value, address)
                                        )
                                        .is_none()
                                );
                                (owner, p.info)
                            })
                            .collect::<Vec<_>>()
                    });
                    ctx.gc(None).unwrap();
                    (owned, trace)
                });
                let mut op = Operation {
                    ticket,
                    owner: None,
                    trace,
                };
                Box::pin(async move {
                    wait_packet(&mut op, &owned).await;
                    if fail_ticket == Some(ticket) {
                        return Err(wasmtime::Error::msg("nested-owned-native-operation-fault"));
                    }
                    let result = if fail {
                        drop(owned);
                        Err(format!("nested-error-λ𝄞-{ticket}"))
                    } else {
                        let packet = accessor.with(|mut access| {
                            let mut ctx = access.as_context_mut();
                            let packet = owned.map(|values| {
                                values
                                    .into_iter()
                                    .map(|(owner, info)| {
                                        let id = owner.id;
                                        let address = (&*owner as *const Counter) as usize;
                                        assert_eq!(
                                            ctx.data().trace.lock().unwrap().live[&id].1,
                                            address
                                        );
                                        let resource = ctx.data_mut().table.push(owner).unwrap();
                                        ctx.data_mut().peak_rep =
                                            ctx.data().peak_rep.max(resource.rep());
                                        Parcel {
                                            owner: resource,
                                            info,
                                        }
                                    })
                                    .collect::<Vec<_>>()
                            });
                            ctx.gc(None).unwrap();
                            packet
                        });
                        Ok(packet)
                    };
                    op.trace.lock().unwrap().returned.push(ticket);
                    Ok((result,))
                })
            },
        )
        .unwrap();
    l
}
type NativePacket = Option<Vec<(HostCounter, (u64, String))>>;
async fn wait_packet(op: &mut Operation, packet: &NativePacket) {
    let mut first = true;
    std::future::poll_fn(|cx| {
        let mut state = op.trace.lock().unwrap();
        for (owner, _) in packet.iter().flatten() {
            assert_eq!(
                state.live[&owner.id],
                (owner.value, (&**owner as *const Counter) as usize)
            );
        }
        if first {
            first = false;
            assert!(state.polled.insert(op.ticket));
            for waker in state.wakers.drain(..) {
                waker.wake();
            }
            state.wakers.push(cx.waker().clone());
            cx.waker().wake_by_ref();
            Poll::Pending
        } else if state.released.contains(&op.ticket) {
            Poll::Ready(())
        } else {
            state.wakers.push(cx.waker().clone());
            Poll::Pending
        }
    })
    .await;
}
/// Propagate an early guest error to the owner that consumes the entire Store.
pub(super) fn require_pending<F, T>(future: std::pin::Pin<&mut F>, cx: &mut Context<'_>) -> wasmtime::Result<()>
where F: Future<Output = wasmtime::Result<T>> + ?Sized {
    match future.poll(cx) {
        Poll::Pending => Ok(()),
        Poll::Ready(Err(error)) => Err(error),
        Poll::Ready(Ok(_)) => Err(wasmtime::Error::msg("nested call returned before external release")),
    }
}
pub(super) fn packet(store: &mut Store<State>, ticket: u32, scope: u32, kind: u32) -> Packet {
    if kind == 1 {
        return Some(vec![]);
    }
    if kind == 2 {
        return None;
    }
    let values = [
        [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope as usize % 5],
        [
            u64::MAX - 17,
            (1u64 << 63) + 11,
            9007199254740995,
            1,
            88,
            1024,
            57,
        ][scope as usize % 7],
    ];
    Some(
        values
            .into_iter()
            .enumerate()
            .map(|(index, value)| Parcel {
                owner: fresh(&mut store.as_context_mut(), value).unwrap(),
                info: (
                    value.wrapping_add(17),
                    format!("nested-λ𝄞-{ticket}-{index}-{scope}"),
                ),
            })
            .collect(),
    )
}
pub(super) fn dispose(
    accessor: &wasmtime::component::Accessor<State>,
    reply: Reply,
    ticket: u32,
    scope: u32,
    kind: u32,
    fail: bool,
) {
    if fail {
        assert!(matches!(reply,Err(ref s) if s==&format!("nested-error-λ𝄞-{ticket}")));
        return;
    }
    let packet = reply.unwrap();
    if kind == 2 {
        assert!(packet.is_none());
        return;
    }
    let values = packet.unwrap();
    if kind == 1 {
        assert!(values.is_empty());
        return;
    }
    assert_eq!(values.len(), 2);
    accessor.with(|mut access| {
        let mut ctx = access.as_context_mut();
        for (index, p) in values.into_iter().enumerate() {
            assert!(p.owner.owned());
            let owner = ctx.data_mut().table.delete(p.owner).unwrap();
            let expected = ctx.data().trace.lock().unwrap().starts[&(ticket * 10 + index as u32)];
            assert_eq!(
                (owner.id, owner.value, (&*owner as *const Counter) as usize),
                expected
            );
            assert_eq!(
                p.info,
                (
                    owner.value.wrapping_add(17),
                    format!("nested-λ𝄞-{ticket}-{index}-{scope}")
                )
            );
            drop(owner);
        }
        ctx.gc(None).unwrap();
    });
}
#[test]
fn nested_owned_records_options_lists_tuples_results_cross_both_async_directions() {
    check_nested_owned_with_static(false);
}
pub(super) fn check_nested_owned_with_static(static_imports: bool) {
    let original = compile_source_with_static(SOURCE, WORLD, &["run"], static_imports);
    let label = if static_imports { "async-static-nested" } else { "async-owned-nested" };
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = if static_imports {
        std::env::var("SUSS_ASYNC_STATIC_NESTED_SCOPES").map_or(64, |value| value.parse::<u32>().unwrap())
    } else {
        std::env::var("SUSS_ASYNC_OWNED_NESTED_SCOPES").map_or(10_000, |value| value.parse::<u32>().unwrap())
    };
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("{label}-observed-{observe}"), &bytes);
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
        let instance = match drive(native_linker_with_failure_and_static(None, static_imports).instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => { drop(store); panic!("nested control instantiation Store consumed: {error:#}"); }
        };
        let run = instance
            .get_typed_func::<(Packet, u32, bool), (Reply,)>(&mut store, "run")
            .unwrap();
        let mut total_backing = 0;
        let mut outcomes = BTreeSet::new();
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace {
                mode: scope,
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let a_kind = scope % 3;
            let b_kind = (scope / 3) % 3;
            let resource_count = 2 * usize::from(a_kind == 0) + 2 * usize::from(b_kind == 0);
            let a_packet = packet(&mut store, 10, scope, a_kind);
            let b_packet = packet(&mut store, 20, scope, b_kind);
            let fail_a = scope % 11 == 0;
            let fail_b = scope % 13 == 0;
            outcomes.insert((a_kind, fail_a));
            outcomes.insert((b_kind, fail_b));
            let first = if scope % 2 == 0 { 10 } else { 20 };
            let last = 30 - first;
            let execution = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (a_packet, 10, fail_a)));
                let mut b = pin!(run.call_concurrent(accessor, (b_packet, 20, fail_b)));
                std::future::poll_fn(|cx| {
                    if let Err(error) = require_pending(a.as_mut(), cx) { return Poll::Ready(Err(error)); }
                    if let Err(error) = require_pending(b.as_mut(), cx) { return Poll::Ready(Err(error)); }
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        assert_eq!(s.live.len(), resource_count);
                        s.released.insert(first);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Poll::Ready(Ok::<(), wasmtime::Error>(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                let reply = if first == 10 {
                    a.as_mut().await?.0
                } else {
                    b.as_mut().await?.0
                };
                dispose(
                    accessor,
                    reply,
                    first,
                    scope,
                    if first == 10 { a_kind } else { b_kind },
                    if first == 10 { fail_a } else { fail_b },
                );
                {
                    let mut s = trace.lock().unwrap();
                    assert_eq!(
                        s.live.len(),
                        if (if last == 10 { a_kind } else { b_kind }) == 0 {
                            2
                        } else {
                            0
                        }
                    );
                    assert!(s.canonical_drops.is_empty());
                    assert!(!s.returned.contains(&last));
                    s.released.insert(last);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let reply = if last == 10 { a.await?.0 } else { b.await?.0 };
                dispose(
                    accessor,
                    reply,
                    last,
                    scope,
                    if last == 10 { a_kind } else { b_kind },
                    if last == 10 { fail_a } else { fail_b },
                );
                Ok::<(), wasmtime::Error>(())
            }))
            .and_then(|result| result);
            if let Err(error) = execution {
                drop(store);
                let s = trace.lock().unwrap();
                eprintln!(
                    "failed-nested-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                    s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live
                );
                panic!("nested ownership failed: {error:#}");
            }
            if let Err(error) = store.gc(None) { drop(store); panic!("nested control GC Store consumed: {error:#}"); }
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                assert!(s.live.is_empty());
                assert_eq!(s.backing_drops.len(), resource_count);
                assert_eq!(s.io_drops.len(), 2);
                assert!(s.canonical_drops.is_empty());
            }
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = match drive(f.call_async(&mut store, ())) {
                        Ok((value,)) => value,
                        Err(error) => { drop(store); panic!("nested control observer Store consumed: {error:#}"); }
                    };
                    if name == "canonical-stats" {
                        assert_eq!(n, 0);
                    } else {
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= if name == "owned-result-stats" { 2 } else { 256 });
                    }
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                let n = match drive(f.call_async(&mut store, ())) {
                    Ok((value,)) => value,
                    Err(error) => { drop(store); panic!("nested control driver observer Store consumed: {error:#}"); }
                };
                assert_eq!(n, 0);
            }
            assert!(store.data().peak_rep <= 3);
            total_backing += resource_count;
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "{label} observed={observe} scope={scope} kinds=[{a_kind},{b_kind}] errors=[{fail_a},{fail_b}] first={first} backing-drops={resource_count} native-io-drops=2 source-canonical-drops=0 live=0 slots<=4"
                );
            }
        }
        if scopes >= 39 {
            assert_eq!(
                outcomes,
                (0..3)
                    .flat_map(|kind| [(kind, false), (kind, true)])
                    .collect()
            );
        }
        println!(
            "{label} observed={observe} scopes={scopes} backing-drops={total_backing} nested-resource-shapes=some-full/some-empty/none native-io={} source-canonical-drops=0 both-async-directions=true options-lists-records-tuples-results=true typed-error-move-committed=true caught-source-error-with-owned-payload=true",
            scopes * 2
        );
    }
}

// Check complete arguments before move commit while a sibling owns pending I/O.
#[path = "async_allocation_attempts.rs"]
mod attempts;
const ARGUMENT_SOURCE: &str = r#"
(def validation-a (host/open 18446744073709551615N))
(def validation-b (host/open 9223372036854775817N))
(def validation-closed (let [owner (host/open 3)] (suss.resource/close! owner) owner))
(def validation-trace "")
(defn parcel [owner] {:owner owner :info [9007199254740993 "atomic-λ𝄞"]})
(defn check [kind]
 (future (let [a validation-a b validation-b p (parcel a) q (parcel b)]
  (set! validation-trace "")
  (cond
   (== kind 0) (rejected (fn [] (host/nested [:some [p {:owner b :info [0 :bad]}]] 99 false)))
   (== kind 1) (rejected (fn [] (host/nested [:some [p (parcel a)]] 99 false)))
   (== kind 2) (rejected (fn [] (host/nested [:some [p {:info [0 "missing-owner"]}]] 99 false)))
   (== kind 3) (rejected (fn [] (host/nested [:some [p (parcel nil)]] 99 false)))
   (== kind 4) (rejected (fn [] (host/nested [:some [p {:owner b :info [0]}]] 99 false)))
   (== kind 5) (rejected (fn [] (host/nested [:some [p {:owner b :info [-1 "bad-u64"]}]] 99 false)))
   (== kind 6) (rejected (fn [] (host/nested [:bad [p q]] 99 false)))
   (== kind 7) (rejected (fn [] (host/nested [:some {:owner a :info [0 "not-a-list"]}] 99 false)))
   (== kind 8) (rejected (fn [] (host/nested [:some [p (parcel validation-closed)]] 99 false)))
   (== kind 9) (rejected (fn [] (host/nested [:some [p (parcel 17)]] 99 false)))
   (== kind 10) (rejected (fn [] (host/nested [:some [p q]] 99 :bad)))
   (== kind 11) (rejected (fn [] (host/nested [:some [p q]] -1 false)))
   (== kind 12) (let [bad (rejected (fn [] (host/nested
      (do (set! validation-trace (str validation-trace "p")) [:some [p q]])
      (do (set! validation-trace (str validation-trace "t")) -1)
      (do (set! validation-trace (str validation-trace "f")) false))))]
     (and bad (= validation-trace "ptf")))
   (== kind 13) (let [bad (rejected (fn [] (host/nested
      (do (set! validation-trace (str validation-trace "p")) [:some [p q]])
      (do (set! validation-trace (str validation-trace "t")) (throw "source-later-error"))
      (do (set! validation-trace (str validation-trace "f")) false))))]
     (and bad (= validation-trace "pt")))
   (== kind 14) true
   :else false))))
(defn peek [] [(host/read validation-a) (host/read validation-b)])
(defn finish [] (suss.resource/close! validation-b) (suss.resource/close! validation-a) nil)
"#;

#[test]
fn malformed_async_owned_arguments_preserve_all_earlier_owners_before_allocation() {
    check_malformed_arguments_with_static(false);
}
pub(super) fn check_malformed_arguments_with_static(static_imports: bool) {
    let label = if static_imports { "async-static-arguments" } else { "async-owned-arguments" };
    let world = WORLD.replace("export run:async", "export check:async func(kind:u32)->bool; export peek:func()->tuple<u64,u64>; export finish:func(); export run:async");
    let source = format!("{SOURCE}\n{ARGUMENT_SOURCE}");
    let original = compile_source_with_static(&source, &world, &["run", "check", "peek", "finish"], static_imports);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    // This variant deliberately changes only the allocator observer. It is not
    // described as an append-only prefix of the production component.
    let counted = attempts::instrument_canonical_allocator(&observed);
    for (kind, bytes) in [
        ("original", original),
        ("observed", observed),
        ("counted", counted),
    ] {
        artifact(&format!("{label}-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace {
            mode: 1,
            ..Default::default()
        }));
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
        let instance = match drive(native_linker_with_failure_and_static(None, static_imports).instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => { drop(store); panic!("nested control instantiation Store consumed: {error:#}"); }
        };
        let run = instance
            .get_typed_func::<(Packet, u32, bool), (Reply,)>(&mut store, "run")
            .unwrap();
        let check = instance
            .get_typed_func::<(u32,), (bool,)>(&mut store, "check")
            .unwrap();
        let peek = instance
            .get_typed_func::<(), ((u64, u64),)>(&mut store, "peek")
            .unwrap();
        let finish = instance
            .get_typed_func::<(), ()>(&mut store, "finish")
            .unwrap();
        let alloc = (kind == "counted").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-allocation-attempts")
                .unwrap()
        });
        let packet = packet(&mut store, 10, 1, 0);
        let execution = drive(store.run_concurrent(async |accessor| {
            let mut pending = pin!(run.call_concurrent(accessor, (packet, 10, false)));
            std::future::poll_fn(|cx| {
                if let Err(error) = require_pending(pending.as_mut(), cx) { return Poll::Ready(Err(error)); }
                let mut s = trace.lock().unwrap();
                if s.polled.contains(&10) {
                    Poll::Ready(Ok::<(), wasmtime::Error>(()))
                } else {
                    s.wakers.push(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await?;
            accessor.with(|mut access| access.as_context_mut().gc(None))?;
            let (live, canonical, backing, starts) = {
                let s = trace.lock().unwrap();
                assert_eq!(s.live.len(), 4);
                assert_eq!(s.canonical_drops.len(), 1);
                (
                    s.live.clone(),
                    s.canonical_drops.clone(),
                    s.backing_drops.clone(),
                    s.starts.clone(),
                )
            };
            for case in 0..14u32 {
                let control_start = if let Some(alloc) = alloc {
                    Some(alloc.call_concurrent(accessor, ()).await?.0)
                } else {
                    None
                };
                if let Some(count) = control_start {
                    assert!(count > 0, "positive pending nested transfer must exercise the actual canonical allocator");
                    if case == 0 { println!("{label}-allocation-positive pending-valid-transfer-attempts={count}"); }
                }
                assert!(check.call_concurrent(accessor, (14,)).await?.0);
                let control_delta = if let Some(alloc) = alloc {
                    Some(alloc.call_concurrent(accessor, ()).await?.0 - control_start.unwrap())
                } else {
                    None
                };
                let before = if let Some(alloc) = alloc {
                    Some(alloc.call_concurrent(accessor, ()).await?.0)
                } else {
                    None
                };
                assert!(
                    check.call_concurrent(accessor, (case,)).await?.0,
                    "accepted case {case}"
                );
                if let Some(alloc) = alloc {
                    let invalid_delta = alloc.call_concurrent(accessor, ()).await?.0 - before.unwrap();
                    assert_eq!(Some(invalid_delta), control_delta, "allocated before validation case {case}");
                    println!("{label}-allocation case={case} async-noop-delta={} invalid-call-delta={invalid_delta} no-extra-transfer-allocation=true", control_delta.unwrap());
                }
                assert_eq!(
                    peek.call_concurrent(accessor, ()).await?.0,
                    (u64::MAX, (1u64 << 63) + 9)
                );
                let s = trace.lock().unwrap();
                assert_eq!(s.live, live);
                assert_eq!(s.starts, starts);
                assert_eq!(s.canonical_drops, canonical);
                assert_eq!(s.backing_drops, backing);
                assert!(s.io_drops.is_empty());
                assert!(s.returned.is_empty());
            }
            {
                let mut s = trace.lock().unwrap();
                s.released.insert(10);
                for w in s.wakers.drain(..) {
                    w.wake();
                }
            }
            let reply = pending.await?.0;
            dispose(accessor, reply, 10, 1, 0, false);
            finish.call_concurrent(accessor, ()).await?;
            Ok::<(), wasmtime::Error>(())
        }))
        .and_then(|result| result);
        if let Err(error) = execution {
            drop(store);
            let s = trace.lock().unwrap();
            eprintln!(
                "failed-argument-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live
            );
            panic!("async argument ownership failed: {error:#}");
        }
        if let Err(error) = store.gc(None) { drop(store); panic!("nested control GC Store consumed: {error:#}"); }
        assert!(store.data().table.is_empty());
        {
            let s = trace.lock().unwrap();
            assert!(s.live.is_empty());
            assert_eq!(s.canonical_drops.len(), 3);
            assert_eq!(s.backing_drops.len(), 5);
            assert_eq!(s.io_drops, vec![10]);
        }
        if kind != "original" {
            for name in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
            ] {
                let f = instance
                    .get_typed_func::<(), (u64,)>(&mut store, name)
                    .unwrap();
                let n = match drive(f.call_async(&mut store, ())) {
                        Ok((value,)) => value,
                        Err(error) => { drop(store); panic!("nested control observer Store consumed: {error:#}"); }
                    };
                if name == "canonical-stats" {
                    assert_eq!(n, 0)
                } else {
                    assert_eq!(n & 0xffff_ffff, 0)
                }
            }
            let f = instance
                .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                .unwrap();
            let n = match drive(f.call_async(&mut store, ())) {
                    Ok((value,)) => value,
                    Err(error) => { drop(store); panic!("nested control driver observer Store consumed: {error:#}"); }
                };
                assert_eq!(n, 0);
            let f = instance
                .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats-1")
                .unwrap();
            let n = match drive(f.call_async(&mut store, ())) {
                    Ok((value,)) => value,
                    Err(error) => { drop(store); panic!("nested control driver observer Store consumed: {error:#}"); }
                };
                assert_eq!(n, 0);
        }
        assert!(store.data().peak_rep <= 3);
        println!(
            "{label} variant={kind} cases=14 complete-validation-before-transfer=true source-evaluation-order=true earlier-owners-live=true allocation-delta-vs-async-noop-only-counted=true pending-owned-sibling-isolated=true live=0"
        );
    }
}

// Execute exact generated Rust caller/provider components around Suss.
// Both generated Rust components and exact Suss bytes are nested unchanged.
fn generated_compose(provider: &[u8], source: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .async_(true)
        .params([("ticket", PrimitiveValType::U32)])
        .result(Some(PrimitiveValType::Bool.into()));
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::Bool.into()));
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("wait", ComponentTypeRef::Func(0));
    imports.import("gate", ComponentTypeRef::Func(1));
    outer.section(&imports);
    for bytes in [provider, source, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [("wait", ComponentExportKind::Func, 0)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: PROVIDER,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(PROVIDER, ComponentExportKind::Instance, 1)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Func,
        name: "run",
    });
    // wit-bindgen preserves the world-level `use storage.{parcel}` as a root
    // named type import. Supply that exact alias from the shared provider.
    aliases.alias(Alias::InstanceExport {
        instance: 1,
        kind: ComponentExportKind::Type,
        name: "parcel",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        2,
        [
            (PROVIDER, ComponentExportKind::Instance, 1),
            ("parcel", ComponentExportKind::Type, 2),
            ("run", ComponentExportKind::Func, 2),
            ("gate", ComponentExportKind::Func, 1),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("provider-view", ComponentExportKind::Instance, 0, None);
    exports.export("source-view", ComponentExportKind::Instance, 2, None);
    exports.export("consumer-view", ComponentExportKind::Instance, 3, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested
                        .push(&bytes[unchecked_range.start as usize..unchecked_range.end as usize]);
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, vec![provider, source, consumer]);
    bytes
}
fn generated_fixtures() -> (Vec<u8>, Vec<u8>) {
    use sha2::{Digest, Sha256};
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-async-owned-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let hashes = manifest["source_hashes"].as_object().unwrap();
    assert_eq!(hashes.len(), 7);
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "api.wit",
        "provider/Cargo.toml",
        "provider/src/lib.rs",
        "consumer/Cargo.toml",
        "consumer/src/lib.rs",
    ] {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            hashes[name].as_str().unwrap(),
            "unrecorded Rust fixture source change: {name}"
        );
    }
    let mut selected = vec![];
    for (name, variable) in [
        ("provider", "SUSS_ASYNC_OWNED_RUST_PROVIDER"),
        ("consumer", "SUSS_ASYNC_OWNED_RUST_CONSUMER"),
    ] {
        let checked = std::fs::read(fixture.join(format!("{name}.wasm"))).unwrap();
        assert_eq!(
            checked.len() as u64,
            manifest[name]["component_bytes"].as_u64().unwrap()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&checked)),
            manifest[name]["component_sha256"].as_str().unwrap()
        );
        let bytes = std::env::var_os(variable).map_or(checked, |path| std::fs::read(path).unwrap());
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        artifact(&format!("async-owned-generated-{name}"), &bytes);
        selected.push(bytes);
    }
    let consumer = selected.pop().unwrap();
    (selected.pop().unwrap(), consumer)
}
#[derive(Debug, Default)]
struct RustGate {
    first: u32,
    started: BTreeSet<u32>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    dropped: Vec<u32>,
    acknowledgments: u32,
    wakers: Vec<Waker>,
}
struct RustIo {
    ticket: u32,
    trace: Arc<Mutex<RustGate>>,
}
impl Drop for RustIo {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dropped
            .push(self.ticket);
    }
}
fn generated_linker() -> Linker<Arc<Mutex<RustGate>>> {
    let mut linker = Linker::<Arc<Mutex<RustGate>>>::new(engine());
    linker
        .root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut access| {
                let mut ctx = access.as_context_mut();
                (ctx.data().clone(), ctx.gc(None))
            });
            assert!(trace.lock().unwrap().started.insert(ticket));
            let operation = RustIo {
                ticket,
                trace: trace.clone(),
            };
            Box::pin(async move {
                gc?;
                std::future::poll_fn(|cx| {
                    let mut s = trace.lock().unwrap();
                    s.polled.insert(ticket);
                    if s.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                trace.lock().unwrap().returned.push(ticket);
                drop(operation);
                Ok((true,))
            })
        })
        .unwrap();
    linker
        .root()
        .func_wrap(
            "gate",
            |ctx: StoreContextMut<'_, Arc<Mutex<RustGate>>>, (): ()| {
                let mut s = ctx.data().lock().unwrap();
                if s.acknowledgments == 0 {
                    if s.polled.len() != 2 {
                        return Ok((false,));
                    }
                    assert!(s.returned.is_empty() && s.dropped.is_empty());
                    let first = s.first;
                    s.released.insert(first);
                } else {
                    assert_eq!(s.acknowledgments, 1);
                    assert_eq!(s.returned, vec![s.first]);
                    assert_eq!(s.dropped, vec![s.first]);
                    let last = 30 - s.first;
                    s.released.insert(last);
                }
                s.acknowledgments += 1;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                Ok((true,))
            },
        )
        .unwrap();
    linker
}
#[test]
fn generated_rust_caller_and_provider_preserve_nested_owners_through_suss() {
    let (provider, consumer) = generated_fixtures();
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_OWNED_RUST_SCOPES")
        .map_or(10_000, |value| value.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-owned-generated-source-observed-{observe}"),
            &source,
        );
        let bytes = generated_compose(&provider, &source, &consumer);
        artifact(
            &format!("async-owned-generated-composed-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(RustGate::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(generated_linker().instantiate_async(&mut store, &component)).unwrap();
        let ci = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let ei = instance
            .get_export_index(&mut store, Some(&ci), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32,), ((u32, u32),)>(&mut store, ei)
            .unwrap();
        let si = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let mut owners = 0;
        for scope in 0..scopes {
            *trace.lock().unwrap() = RustGate {
                first: if scope % 2 == 0 { 10 } else { 20 },
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let result = drive(exercise.call_async(&mut store, (scope,)));
            let (count, io) = match result {
                Ok((reply,)) => reply,
                Err(error) => {
                    drop(store);
                    eprintln!(
                        "generated-owned-failed-store-consumed native={:?}",
                        trace.lock().unwrap()
                    );
                    panic!("generated async ownership failed: {error:#}");
                }
            };
            assert_eq!(
                count,
                2 * u32::from(scope % 3 == 0) + 2 * u32::from((scope / 3) % 3 == 0)
            );
            assert_eq!(io, 2);
            owners += count;
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.acknowledgments, 2);
                assert_eq!(s.returned, vec![s.first, 30 - s.first]);
                assert_eq!(s.dropped, s.returned);
                assert_eq!(s.started.len(), 2);
            }
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let i = instance
                        .get_export_index(&mut store, Some(&si), name)
                        .unwrap();
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, i)
                        .unwrap();
                    let n = drive(f.call_async(&mut store, ())).unwrap().0;
                    if name == "canonical-stats" {
                        assert_eq!(n, 0)
                    } else {
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= if name == "owned-result-stats" { 2 } else { 256 });
                    }
                }
                let i = instance
                    .get_export_index(&mut store, Some(&si), "async-retirement-stats")
                    .unwrap();
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, i)
                    .unwrap();
                assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
            }
            if scope < 4 || (scope + 1) % 1000 == 0 {
                println!(
                    "async-owned-generated observed={observe} scope={scope} physical-rust-backing={count} native-io=2 pending-owned-sibling-isolated=true exact-nested-values=true live=0"
                );
            }
        }
        println!(
            "async-owned-generated observed={observe} scopes={scopes} physical-rust-backing={owners} native-io={} both-generated-rust-components=true both-async-directions=true",
            scopes * 2
        );
    }
}
