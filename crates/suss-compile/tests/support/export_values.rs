//! Independent native decoding of overlapping interface exports and sync data.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
#[path = "async_allocation_attempts.rs"]
mod async_allocation_attempts;
use std::{
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, ComponentExportIndex, Instance, Linker, Val},
};

const WIT: &str = r#"package test:export-values@1.2.3;
interface wire {
  record packet { ticket:u32, wide:u64, signed:s64, label:string, points:list<u64>, maybe:option<tuple<u64,string>> }
  exchange:async func(packet:packet,fail:bool)->result<packet,string>;
}
interface public {
  use wire.{packet};
  run:async func(packet:packet,mode:u32)->result<packet,string>;
  run-alt:async func(packet:packet,mode:u32)->result<packet,string>;
  peek:func(packet:packet)->tuple<u32,string,packet>;
  status:func()->tuple<u32,list<u32>>;
}
world api { import provider:wire; import probe:func(ticket:u32,stage:u32); export service:public; export extra:public; }"#;
const SOURCE: &str = r#"(ns app (:require [host] [sync] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) initialized))
(def calls 0) (def completed []) (def ^:dynamic *marker* "root")
(defn invoke-packet [packet mode offset]
  (future
    (binding [*marker* (:label packet)]
      (try
        (if (== marker 1) nil (throw "initialization replay"))
        (set! calls (+ calls 1))
        (let [reply (await (host/exchange
                           (assoc packet :wide (+' (:wide packet) 1) :signed (+' (:signed packet) -1)
                                         :label (str (:label packet) "|in")
                                         :points (conj (:points packet) 9007199254740993)) (== mode 1)))]
          (if (== mode 2) (throw "source sentinel")
            (if (suss.result/err? reply)
              (suss.result/err (str (suss.result/value reply) "|" *marker* "|" offset))
              (let [p (suss.result/value reply)]
                (suss.result/ok (assoc p :wide (+' (:wide p) offset) :signed (+' (:signed p) offset)
                              :label (str (:label p) "|" *marker* "|" offset)
                              :points (conj (:points p) 42)))))))
        (catch :default error (sync/probe (:ticket packet) 1) (suss.result/err (str "source|" *marker* "|" offset)))
        (finally (sync/probe (:ticket packet) 0) (set! completed (conj completed (:ticket packet))))))))
(defn run [packet mode] (invoke-packet packet mode 10))
(defn run-alt [packet mode] (invoke-packet packet mode 20))
(defn peek-packet [packet] (list calls *marker* (assoc packet :label (str (:label packet) "|peek"))))
(defn status [] (let [result (list calls completed)] (set! completed []) result))"#;

#[derive(
    Debug,
    Clone,
    PartialEq,
    wasmtime::component::ComponentType,
    wasmtime::component::Lift,
    wasmtime::component::Lower,
)]
#[component(record)]
struct Packet {
    ticket: u32,
    wide: u64,
    signed: i64,
    label: String,
    points: Vec<u64>,
    maybe: Option<(u64, String)>,
}
fn sample(scope: usize, ticket: u32) -> Packet {
    Packet {
        ticket,
        wide: [
            9007199254740993,
            u64::MAX - 100,
            1,
            1u64 << 63,
            9007199254740994,
        ][scope % 5],
        signed: [
            i64::MIN + 100,
            i64::MAX - 100,
            -9007199254740993,
            0,
            17,
            -17,
            9007199254740993,
        ][scope % 7],
        label: format!("scope-{scope}-call-{ticket}-𝄞-e\u{301}"),
        points: (0..(scope + ticket as usize) % 13)
            .map(|n| u64::MAX - 10 - n as u64)
            .collect(),
        maybe: (scope % 6 < 3).then(|| {
            (
                [1, u64::MAX - 5, 9007199254740993][scope % 3],
                format!("maybe-{scope}-𝄞"),
            )
        }),
    }
}
fn request(p: &Packet) -> Packet {
    let mut p = p.clone();
    p.wide += 1;
    p.signed -= 1;
    p.label.push_str("|in");
    p.points.push(9007199254740993);
    p
}
fn reply(p: &Packet) -> Packet {
    let mut p = p.clone();
    p.wide += 2;
    p.signed -= 2;
    p.label.push_str("|native");
    p.points.push(1u64 << 63);
    p
}
fn expected(p: &Packet, mode: u32, offset: u64) -> Result<Packet, String> {
    match mode {
        1 => Err(format!("typed-𝄞-{}|{}|{offset}", p.ticket, p.label)),
        2 => Err(format!("source|{}|{offset}", p.label)),
        _ => {
            let mut out = reply(&request(p));
            out.wide += offset;
            out.signed += offset as i64;
            out.label.push_str(&format!("|{}|{offset}", p.label));
            out.points.push(42);
            Ok(out)
        }
    }
}
fn value(p: &Packet) -> Val {
    Val::Record(vec![
        ("ticket".into(), Val::U32(p.ticket)),
        ("wide".into(), Val::U64(p.wide)),
        ("signed".into(), Val::S64(p.signed)),
        ("label".into(), Val::String(p.label.clone())),
        (
            "points".into(),
            Val::List(p.points.iter().copied().map(Val::U64).collect()),
        ),
        (
            "maybe".into(),
            Val::Option(
                p.maybe
                    .as_ref()
                    .map(|(n, s)| Box::new(Val::Tuple(vec![Val::U64(*n), Val::String(s.clone())]))),
            ),
        ),
    ])
}
fn decode(value: &Val) -> Packet {
    let Val::Record(fields) = value else {
        panic!("native record: {value:?}")
    };
    assert_eq!(fields.len(), 6);
    let get = |name: &str| &fields.iter().find(|(key, _)| key == name).unwrap().1;
    let Val::U32(ticket) = get("ticket") else {
        panic!("ticket")
    };
    let Val::U64(wide) = get("wide") else {
        panic!("wide")
    };
    let Val::S64(signed) = get("signed") else {
        panic!("signed")
    };
    let Val::String(label) = get("label") else {
        panic!("label")
    };
    let Val::List(points) = get("points") else {
        panic!("points")
    };
    let points = points
        .iter()
        .map(|v| match v {
            Val::U64(n) => *n,
            _ => panic!("point"),
        })
        .collect();
    let Val::Option(maybe) = get("maybe") else {
        panic!("maybe")
    };
    let maybe = maybe.as_ref().map(|v| {
        let Val::Tuple(v) = v.as_ref() else {
            panic!("tuple")
        };
        let [Val::U64(n), Val::String(s)] = &v[..] else {
            panic!("option tuple")
        };
        (*n, s.clone())
    });
    Packet {
        ticket: *ticket,
        wide: *wide,
        signed: *signed,
        label: label.clone(),
        points,
        maybe,
    }
}
#[derive(Default)]
struct Trace {
    expected: Vec<(Packet, bool)>,
    starts: Vec<u32>,
    done: Vec<u32>,
    drops: Vec<u32>,
    order: [u32; 4],
    allow: bool,
    wakers: Vec<Waker>,
    probes: Vec<(u32, u32)>,
    failure: bool,
    native_failure: bool,
    failed: Vec<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Terminal {
    Complete,
    NativeError,
    VmError,
}
struct Operation(u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.1.lock().unwrap().drops.push(self.0);
    }
}
fn member(
    instance: Instance,
    store: &mut Store<()>,
    interface: &str,
    name: &str,
) -> ComponentExportIndex {
    let (_, interface) = instance.get_export(&mut *store, None, interface).unwrap();
    instance
        .get_export(&mut *store, Some(&interface), name)
        .unwrap()
        .1
}
fn exercise(bytes: &[u8], observed: bool, scopes: usize, terminal: Terminal, seed: usize) {
    let component = Component::new(engine(), bytes).unwrap();
    exercise_component(&component, observed, scopes, terminal, seed);
}
fn exercise_component(
    component: &Component,
    observed: bool,
    scopes: usize,
    terminal: Terminal,
    seed: usize,
) {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let mut linker = Linker::new(engine());
    for provider in ["provider", "test:export-values/wire@1.2.3"] {
        let native = trace.clone();
        linker
            .instance(provider)
            .unwrap()
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                assert_eq!(
                    provider, "provider",
                    "type dependency binding is retained but unused"
                );
                let [packet, Val::Bool(fail)] = params else {
                    panic!("native complete signature")
                };
                let packet = decode(packet);
                let ticket = packet.ticket;
                let fail = *fail;
                {
                    let mut s = native.lock().unwrap();
                    assert!((1..=4).contains(&ticket));
                    assert_eq!(
                        (&packet, fail),
                        (
                            &s.expected[ticket as usize - 1].0,
                            s.expected[ticket as usize - 1].1
                        )
                    );
                    assert!(!s.starts.contains(&ticket));
                    s.starts.push(ticket);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                let native = native.clone();
                let operation = Operation(ticket, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if s.allow
                            && s.starts.len() == 4
                            && (!s.failure || s.done.is_empty())
                            && s.order[s.done.len()] == ticket
                        {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    if native.lock().unwrap().native_failure {
                        native.lock().unwrap().failed.push(ticket);
                        wasmtime::bail!("overlapping-export-native-error-{ticket}");
                    }
                    results[0] = if fail {
                        Val::Result(Err(Some(Box::new(Val::String(format!(
                            "typed-𝄞-{ticket}"
                        ))))))
                    } else {
                        Val::Result(Ok(Some(Box::new(value(&reply(&packet))))))
                    };
                    let mut s = native.lock().unwrap();
                    s.done.push(ticket);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                })
            })
            .unwrap();
    }
    let probe = trace.clone();
    linker
        .root()
        .func_new("probe", move |mut store, _, params, results| {
            let [Val::U32(ticket), Val::U32(stage)] = params else {
                panic!("complete source probe signature")
            };
            assert!(results.is_empty());
            probe.lock().unwrap().probes.push((*ticket, *stage));
            store.gc(None)?;
            Ok(())
        })
        .unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(100_000_000).unwrap();
    let instance = drive(linker.instantiate_async(&mut store, component)).unwrap();
    let mut functions = Vec::new();
    for (interface, name) in [
        ("service", "run"),
        ("service", "run"),
        ("service", "run-alt"),
        ("extra", "run-alt"),
    ] {
        let index = member(instance, &mut store, interface, name);
        functions.push(
            instance
                .get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, index)
                .unwrap(),
        );
    }
    let mut peeks = Vec::new();
    for interface in ["service", "extra"] {
        let index = member(instance, &mut store, interface, "peek");
        peeks.push(
            instance
                .get_typed_func::<(Packet,), ((u32, String, Packet),)>(&mut store, index)
                .unwrap(),
        );
    }
    let index = member(instance, &mut store, "service", "status");
    let status = instance
        .get_typed_func::<(), ((u32, Vec<u32>),)>(&mut store, index)
        .unwrap();
    let memory = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
            .unwrap()
    });
    let operations = observed.then(|| {
        instance
            .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
            .unwrap()
    });
    let drivers = if observed {
        (0..4)
            .map(|i| {
                let name = if i == 0 {
                    "async-retirement-stats".to_owned()
                } else {
                    format!("async-retirement-stats-{i}")
                };
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, &name)
                    .unwrap()
            })
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    for round in 0..scopes {
        let scope = seed + round;
        let inputs = [
            sample(scope, 1),
            sample(scope, 2),
            sample(scope, 3),
            sample(scope, 4),
        ];
        let modes = if terminal != Terminal::Complete {
            [0; 4]
        } else {
            [
                (scope % 17) % 3,
                (scope % 19) % 3,
                (scope % 23) % 3,
                (scope % 29) % 3,
            ]
            .map(|n| n as u32)
        };
        let order = if scope % 2 == 0 {
            [4, 3, 2, 1]
        } else {
            [2, 4, 1, 3]
        };
        *trace.lock().unwrap() = Trace {
            expected: inputs
                .iter()
                .zip(modes)
                .map(|(p, mode)| (request(p), mode == 1))
                .collect(),
            order,
            failure: terminal != Terminal::Complete,
            native_failure: terminal == Terminal::NativeError,
            ..Default::default()
        };
        store.set_fuel(100_000_000).unwrap();
        let outcome = drive(store.run_concurrent(async |accessor| {
            let mut a = pin!(functions[0].call_concurrent(accessor, (inputs[0].clone(), modes[0])));
            let mut b = pin!(functions[1].call_concurrent(accessor, (inputs[1].clone(), modes[1])));
            let mut c = pin!(functions[2].call_concurrent(accessor, (inputs[2].clone(), modes[2])));
            let mut d = pin!(functions[3].call_concurrent(accessor, (inputs[3].clone(), modes[3])));
            let mut control = pin!(async {
                for peek in &peeks {
                    let ((count, marker, packet),) = peek
                        .call_concurrent(accessor, (inputs[0].clone(),))
                        .await
                        .unwrap();
                    assert_eq!(count, 4 * (round as u32 + 1));
                    assert_eq!(marker, "root");
                    let mut expected = inputs[0].clone();
                    expected.label.push_str("|peek");
                    assert_eq!(packet, expected);
                }
                assert_eq!(
                    status.call_concurrent(accessor, ()).await.unwrap().0,
                    (4 * (round as u32 + 1), vec![])
                );
                if observed {
                    assert_ne!(
                        memory
                            .as_ref()
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        0
                    );
                    assert_eq!(
                        operations
                            .as_ref()
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (128u64 << 32) | 4
                    );
                    for (driver, count) in drivers.iter().zip([2, 1, 0, 1]) {
                        assert_eq!(driver.call_concurrent(accessor, ()).await.unwrap().0, count);
                    }
                }
            });
            let mut control_done = false;
            let mut results: [Option<Result<Packet, String>>; 4] = std::array::from_fn(|_| None);
            std::future::poll_fn(|cx| {
                for (i, f) in [&mut a, &mut b, &mut c, &mut d].into_iter().enumerate() {
                    if results[i].is_none() {
                        if let Poll::Ready(result) = f.as_mut().poll(cx) {
                            match result {
                                Ok(result) => results[i] = Some(result.0),
                                Err(error) => return Poll::Ready(Err(error)),
                            }
                        }
                    }
                }
                if !control_done && trace.lock().unwrap().starts.len() == 4 {
                    if let Poll::Ready(()) = control.as_mut().poll(cx) {
                        control_done = true;
                        let mut s = trace.lock().unwrap();
                        assert!(s.done.is_empty());
                        s.allow = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                }
                if results.iter().all(Option::is_some) {
                    assert!(control_done);
                    Poll::Ready(Ok(results.clone().map(Option::unwrap)))
                } else {
                    Poll::Pending
                }
            })
            .await
        }));
        let result = match outcome {
            Err(error) => Err(error),
            Ok(result) => result,
        };
        if terminal != Terminal::Complete {
            let error =
                result.expect_err("unexpected native/VM errors must escape source handlers");
            let primary = format!("{error:#}");
            // No observer, source cleanup, recovery or other guest reentry after
            // this error. Dropping the Store must drop all four native owners.
            drop(store);
            let s = trace.lock().unwrap();
            assert_eq!(s.starts.len(), 4);
            let mut drops = s.drops.clone();
            drops.sort();
            assert_eq!(drops, [1, 2, 3, 4]);
            assert!(
                s.probes.is_empty(),
                "no source catch/finally after an unexpected error: {:?}",
                s.probes
            );
            if terminal == Terminal::NativeError {
                assert!(
                    primary.contains(&format!("overlapping-export-native-error-{}", order[0])),
                    "{primary}"
                );
                assert_eq!(s.failed, [order[0]]);
                assert!(s.done.is_empty());
            } else {
                assert!(primary.contains("unreachable"), "{primary}");
                assert!(s.failed.is_empty());
                assert_eq!(s.done, [order[0]]);
            }
            println!(
                "export-values terminal={terminal:?} seed={seed} accepted-native=4 actual-drops={drops:?} source-probes=0 failed-store-consumed=true primary={primary}"
            );
            return;
        }
        let results = result.unwrap();
        for (i, offset) in [10, 10, 20, 20].into_iter().enumerate() {
            assert_eq!(
                results[i],
                expected(&inputs[i], modes[i], offset),
                "scope={scope} slot={i}"
            );
        }
        {
            let s = trace.lock().unwrap();
            assert_eq!(s.done, order);
            let mut drops = s.drops.clone();
            drops.sort();
            assert_eq!(drops, [1, 2, 3, 4]);
            for ticket in 1..=4 {
                let stages = s
                    .probes
                    .iter()
                    .filter(|(id, _)| *id == ticket)
                    .map(|(_, stage)| *stage)
                    .collect::<Vec<_>>();
                assert_eq!(
                    stages,
                    if modes[ticket as usize - 1] == 2 {
                        vec![1, 0]
                    } else {
                        vec![0]
                    },
                    "source catch/finally effects once per invocation"
                );
            }
        }
        let ((calls, mut completed),) = drive(status.call_async(&mut store, ())).unwrap();
        assert_eq!(calls, 4 * (round as u32 + 1));
        completed.sort();
        assert_eq!(
            completed,
            [1, 2, 3, 4],
            "one finally per invocation including typed/source errors"
        );
        store.gc(None).unwrap();
        if observed {
            assert_eq!(
                drive(memory.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0,
                0
            );
            assert_eq!(
                drive(operations.as_ref().unwrap().call_async(&mut store, ()))
                    .unwrap()
                    .0,
                128u64 << 32
            );
            for driver in &drivers {
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        if (round + 1) % 1000 == 0 || round + 1 == scopes {
            println!(
                "export-values observed={observed} scopes={} native-calls={} distinct-export-drivers=4 exact-values=true per-task-bindings=true finally-once=true",
                round + 1,
                4 * (round + 1)
            );
        }
    }
}
fn components() -> (Vec<u8>, Vec<u8>) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let mut exports = Vec::new();
    for interface in ["extra", "service"] {
        for (name, source) in [
            ("status", "status"),
            ("peek", "peek-packet"),
            ("run-alt", "run-alt"),
            ("run", "run"),
        ] {
            exports.push((
                format!("{interface}#{name}"),
                Symbol::namespaced("app", source),
            ));
        }
    }
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = Vec::new();
    for (key, item) in &resolve.worlds[world].imports {
        let path = resolve.name_world_key(key);
        match item {
            wit_parser::WorldItem::Function(_) => imports.push(path),
            wit_parser::WorldItem::Interface { id, .. } => imports.extend(
                resolve.interfaces[*id]
                    .functions
                    .keys()
                    .map(|name| format!("{path}#{name}")),
            ),
            _ => (),
        }
    }
    imports.sort();
    assert_eq!(
        imports,
        [
            "probe",
            "provider#exchange",
            "test:export-values/wire@1.2.3#exchange"
        ]
    );
    let options = AotOptions {
        exports,
        imports: vec![("probe".into(), Symbol::namespaced("sync", "probe"))],
        async_imports: vec![
            AsyncImportMapping {
                wit_name: "provider#exchange".into(),
                source: Symbol::namespaced("host", "exchange"),
            },
            AsyncImportMapping {
                wit_name: "test:export-values/wire@1.2.3#exchange".into(),
                source: Symbol::namespaced("unused", "exchange"),
            },
        ],
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&bytes));
    (bytes, observed)
}
#[test]
fn overlapping_composite_interface_exports_keep_values_bindings_and_cleanup_isolated() {
    let (original, observed) = components();
    let scopes = std::env::var("SUSS_EXPORT_VALUE_SCOPES")
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(10_000);
    assert!(scopes > 0);
    artifact("export-values-original", &original);
    exercise(&original, false, scopes, Terminal::Complete, 0);
    artifact("export-values-observed", &observed);
    exercise(&observed, true, scopes, Terminal::Complete, 0);
}
#[test]
fn unexpected_export_errors_retire_other_pending_invocations_without_source_reentry() {
    let (original, observed) = components();
    let (vm, release) = async_allocation_attempts::trap_import_returned_data_free(&observed, 0);
    for (name, bytes, observed, terminal) in [
        (
            "export-error-original",
            original,
            false,
            Terminal::NativeError,
        ),
        (
            "export-error-observed",
            observed,
            true,
            Terminal::NativeError,
        ),
        ("export-error-vm", vm, true, Terminal::VmError),
    ] {
        artifact(name, &bytes);
        if terminal == Terminal::VmError {
            println!("export-error vm-release-function={release} actual-codec-ordinal=0");
        }
        // Share immutable compiled code; every payload still gets a fresh Store
        // and four new native operations, consumed after its own fatal error.
        let component = Component::new(engine(), &bytes).unwrap();
        for seed in 0..3 {
            exercise_component(&component, observed, 1, terminal, seed);
        }
    }
}
