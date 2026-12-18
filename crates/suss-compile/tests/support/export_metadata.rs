//! Selected root/interface aliases retain function kinds and external metadata.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, ComponentExportIndex, Instance, Linker, Val, types::ComponentItem},
};
const WIT: &str = r#"package test:export-meta@2.3.4;
interface public {
 @external-id("urn:suss:export-meta:run") run:async func(value:u64,label:string)->tuple<u64,string>;
 @external-id("urn:suss:export-meta:alt") run-alt:async func(value:u64,label:string)->tuple<u64,string>;
 @external-id("urn:suss:export-meta:peek") peek:func()->u32;
}
world api {
 import exchange:async func(value:u64,label:string)->tuple<u64,string>;
 @external-id("urn:suss:export-meta:service") export service:public;
 @external-id("urn:suss:export-meta:extra") export extra:public;
 @external-id("urn:suss:export-meta:root-run") export root-run:async func(value:u64,label:string)->tuple<u64,string>;
 @external-id("urn:suss:export-meta:root-peek") export root-peek:func()->u32;
 @external-id("urn:suss:export-meta:change") export change:func(restore:bool);
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized))
(def calls 0)
(defn invoke-work [value label offset]
 (future
  (if (== marker 1) nil (throw "initialization replay"))
  (set! calls (+ calls 1))
  (let [reply (await (host/exchange value (str label "|request")))]
   (list (+' (nth reply 0) offset) (str (nth reply 1) "|out|" offset)))))
(defn run [value label] (invoke-work value label 10))
(defn run-alt [value label] (invoke-work value label 20))
(defn root-run [value label] (invoke-work value label 30))
(defn peek [] calls)
(def original-run run)
(defn replacement-run [value label] (invoke-work value label 40))
(defn change [restore] (set! run (if restore original-run replacement-run)) nil)"#;
#[derive(Default)]
struct Trace {
    labels: Vec<String>,
    values: Vec<u64>,
    starts: Vec<usize>,
    polled: Vec<usize>,
    returned: Vec<usize>,
    drops: Vec<usize>,
    order: [usize; 5],
    released: bool,
    wakers: Vec<Waker>,
}
struct Operation(usize, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.1.lock().unwrap().drops.push(self.0);
    }
}
fn member(
    instance: Instance,
    store: &mut Store<()>,
    parent: &str,
    name: &str,
) -> ComponentExportIndex {
    let (_, view) = instance.get_export(&mut *store, None, parent).unwrap();
    instance
        .get_export(&mut *store, Some(&view), name)
        .unwrap()
        .1
}
#[test]
fn root_and_interface_exports_preserve_aliases_implements_external_ids_and_kinds() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: [
            ("service#run", "run"),
            ("service#run-alt", "run-alt"),
            ("service#peek", "peek"),
            ("extra#run", "run"),
            ("extra#run-alt", "run-alt"),
            ("extra#peek", "peek"),
            ("root-run", "root-run"),
            ("root-peek", "peek"),
            ("change", "change"),
        ]
        .into_iter()
        .rev()
        .map(|(path, name)| (path.into(), Symbol::namespaced("app", name)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "exchange".into(),
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    for (kind, bytes, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("export-metadata-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let ty = component.component_type();
        let imports = ty
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        assert_eq!(imports, ["exchange"]);
        let mut exports = ty
            .exports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        exports.sort();
        let mut expected = vec![
            "extra".to_owned(),
            "service".into(),
            "root-run".into(),
            "root-peek".into(),
            "change".into(),
        ];
        if observe {
            expected.extend(["canonical-stats", "async-ownership-stats"].map(str::to_owned));
            expected.extend((0..5).map(|i| {
                if i == 0 {
                    "async-retirement-stats".into()
                } else {
                    format!("async-retirement-stats-{i}")
                }
            }));
        }
        expected.sort();
        assert_eq!(exports, expected);
        for (name, id) in [
            ("service", "urn:suss:export-meta:service"),
            ("extra", "urn:suss:export-meta:extra"),
        ] {
            let item = ty.exports(engine()).find(|(n, _)| *n == name).unwrap().1;
            assert_eq!(item.external_id, Some(id));
            assert_eq!(item.implements, Some("test:export-meta/public@2.3.4"));
            let ComponentItem::ComponentInstance(public) = item.ty else {
                panic!("public interface")
            };
            let members = public.exports(engine()).collect::<Vec<_>>();
            assert_eq!(members.len(), 3);
            for (name, id, asynchronous) in [
                ("run", "urn:suss:export-meta:run", true),
                ("run-alt", "urn:suss:export-meta:alt", true),
                ("peek", "urn:suss:export-meta:peek", false),
            ] {
                let item = &members.iter().find(|(n, _)| *n == name).unwrap().1;
                assert_eq!(item.external_id, Some(id));
                let ComponentItem::ComponentFunc(f) = &item.ty else {
                    panic!("ordinary member")
                };
                assert_eq!(f.async_(), asynchronous);
            }
        }
        for (name, id, asynchronous) in [
            ("root-run", "urn:suss:export-meta:root-run", true),
            ("root-peek", "urn:suss:export-meta:root-peek", false),
            ("change", "urn:suss:export-meta:change", false),
        ] {
            let item = ty.exports(engine()).find(|(n, _)| *n == name).unwrap().1;
            assert_eq!(item.external_id, Some(id));
            let ComponentItem::ComponentFunc(f) = item.ty else {
                panic!("root function")
            };
            assert_eq!(f.async_(), asynchronous);
        }
        let trace = Arc::new(Mutex::new(Trace::default()));
        let native = trace.clone();
        let mut linker = Linker::new(engine());
        linker
            .root()
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let [Val::U64(value), Val::String(label)] = params else {
                    panic!("complete flat request")
                };
                let (value, label) = (*value, label.clone());
                let i = {
                    let mut s = native.lock().unwrap();
                    let i = s
                        .labels
                        .iter()
                        .position(|v| format!("{v}|request") == label)
                        .unwrap();
                    assert_eq!(value, s.values[i]);
                    assert!(!s.starts.contains(&i));
                    s.starts.push(i);
                    i
                };
                let native = native.clone();
                let operation = Operation(i, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.polled.push(i);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if s.released && s.order[s.returned.len()] == i {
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
                    results[0] = Val::Tuple(vec![
                        Val::U64(value + 7),
                        Val::String(format!("{label}|native")),
                    ]);
                    let mut s = native.lock().unwrap();
                    s.returned.push(i);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let mut functions = Vec::new();
        for (parent, name) in [
            ("service", "run"),
            ("service", "run-alt"),
            ("extra", "run"),
            ("extra", "run-alt"),
        ] {
            let i = member(instance, &mut store, parent, name);
            functions.push(
                instance
                    .get_typed_func::<(u64, String), ((u64, String),)>(&mut store, i)
                    .unwrap(),
            );
        }
        functions.push(instance.get_typed_func(&mut store, "root-run").unwrap());
        let mut peeks = Vec::new();
        for parent in ["service", "extra"] {
            let i = member(instance, &mut store, parent, "peek");
            peeks.push(
                instance
                    .get_typed_func::<(), (u32,)>(&mut store, i)
                    .unwrap(),
            );
        }
        peeks.push(instance.get_typed_func(&mut store, "root-peek").unwrap());
        let change = instance
            .get_typed_func::<(bool,), ()>(&mut store, "change")
            .unwrap();
        let memory = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let operations = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                .unwrap()
        });
        let drivers = if observe {
            (0..5)
                .map(|i| {
                    let name = if i == 0 {
                        "async-retirement-stats".into()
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
        for (round, order) in [[4, 3, 2, 1, 0], [1, 3, 0, 4, 2], [0, 1, 2, 3, 4]]
            .into_iter()
            .enumerate()
        {
            let labels = (0..5)
                .map(|i| format!("metadata-λ\0𝄞-{round}-{i}"))
                .collect::<Vec<_>>();
            let values = (0..5)
                .map(|i| [9007199254740993, u64::MAX - 100, 1u64 << 63, 0, 7][(i + round) % 5])
                .collect::<Vec<_>>();
            *trace.lock().unwrap() = Trace {
                labels: labels.clone(),
                values: values.clone(),
                order,
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                let mut pending = functions
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        Box::pin(f.call_concurrent(accessor, (values[i], labels[i].clone())))
                    })
                    .collect::<Vec<_>>();
                std::future::poll_fn(|cx| {
                    for p in &mut pending {
                        assert!(p.as_mut().poll(cx).is_pending());
                    }
                    let mut s = trace.lock().unwrap();
                    if s.polled.len() == 5 {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                for p in &peeks {
                    assert_eq!(
                        p.call_concurrent(accessor, ()).await.unwrap().0,
                        5 * (round as u32 + 1)
                    );
                }
                if observe {
                    assert_eq!(
                        operations
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (64u64 << 32) | 5
                    );
                    for d in &drivers {
                        assert_eq!(d.call_concurrent(accessor, ()).await.unwrap().0, 1);
                    }
                }
                {
                    let mut s = trace.lock().unwrap();
                    assert!(s.returned.is_empty() && s.drops.is_empty());
                    s.released = true;
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                // Existing continuations retain their function's captures;
                // later calls through either interface alias read the new Var.
                change
                    .call_concurrent(accessor, (round != 0,))
                    .await
                    .unwrap();
                let mut outputs = vec![None; 5];
                std::future::poll_fn(|cx| {
                    for (i, p) in pending.iter_mut().enumerate() {
                        if outputs[i].is_none() {
                            if let Poll::Ready(v) = Pin::as_mut(p).poll(cx) {
                                outputs[i] = Some(v.unwrap().0);
                            }
                        }
                    }
                    if outputs.iter().all(Option::is_some) {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
                outputs.into_iter().map(Option::unwrap).collect::<Vec<_>>()
            }))
            .unwrap();
            for (i, (wide, text)) in result.iter().enumerate() {
                let active_run = if round == 1 { 40 } else { 10 };
                let offset = [active_run, 20, active_run, 20, 30][i];
                assert_eq!(*wide, values[i] + 7 + offset);
                assert_eq!(*text, format!("{}|request|native|out|{offset}", labels[i]));
            }
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.returned, order);
                let mut drops = s.drops.clone();
                drops.sort();
                assert_eq!(drops, [0, 1, 2, 3, 4]);
            }
            if observe {
                assert_eq!(
                    drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                    0
                );
                assert_eq!(
                    drive(operations.unwrap().call_async(&mut store, ()))
                        .unwrap()
                        .0,
                    64u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            println!(
                "export-metadata kind={kind} round={round} mixed-root-interfaces=true aliases=2 metadata-preserved=true normal-var-rebind-and-restore=true native-order={order:?} exact-u64-unicode=true source-count={} native-drops=5 all-roots-retired=true",
                5 * (round + 1)
            );
        }
    }
}
