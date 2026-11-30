//! All ordinary export values and distinct signatures use shared encoders.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
#[path = "ordinary_export_values.rs"]
mod ordinary;
use ordinary::{assert_native, assert_native_list, ordinary_packet};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker, Val},
};
const WIT: &str = r#"package test:export-shapes;
world api {
 flags rights { read, write, execute }
 enum category { first, middle, last }
 variant selected { empty, data(tuple<string,list<u8>>) }
 record packet {
  truth:bool, tiny-s:s8, tiny-u:u8, short-s:s16, short-u:u16,
  int-s:s32, int-u:u32, long-s:s64, long-u:u64, small:f32, wide:f64,
  scalar:char, text:string, rights:rights, category:category, selected:selected,
  nested:list<option<result<tuple<u64,string>,string>>>,
  lookup:map<string,list<option<u64>>>, fixed:list<u16,3>,
  maybe:option<option<bool>>, empty:result,
 }
 import work:async func(value:packet,sequence:u32)->packet;
 import tick:async func();
 export run:async func(value:packet,sequence:u32)->packet;
 export run-alt:async func(value:packet,sequence:u32)->packet;
 export echo:func(value:packet)->packet;
 export zero:async func()->u32;
 export nothing:async func();
 export many:async func(wide:u64,label:string,values:list<option<u32>>)->tuple<u64,string,list<option<u32>>>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized))
(defn invoke-shape [packet sequence tag]
 (future
  (if (== marker 1) nil (throw "initialization replay"))
  (let [reply (await (host/work (assoc packet :text (str (:text packet) "|in|" tag)) sequence))]
   (assoc reply :text (str (:text reply) "|out|" tag)))))
(defn run [packet sequence] (invoke-shape packet sequence "run"))
(defn run-alt [packet sequence] (invoke-shape packet sequence "alt"))
(defn echo [packet] (assoc packet :text (str (:text packet) "|sync")))
(defn zero [] (future (if (nil? (await (host/tick))) 42 (throw "void import changed"))))
(defn nothing [] (future (if (nil? (await (host/tick))) nil (throw "void import changed"))))
(defn many [wide label values]
 (future
  (if (nil? (await (host/tick))) nil (throw "void import changed"))
  [wide (str label "|many") (conj values [:some 42])]))"#;
fn with_text(mut packet: Val, text: &str) -> Val {
    let Val::Record(fields) = &mut packet else {
        panic!("packet")
    };
    fields.iter_mut().find(|(n, _)| n == "text").unwrap().1 = Val::String(text.into());
    packet
}
#[derive(Default)]
struct Trace {
    requests: Vec<Val>,
    replies: Vec<Val>,
    starts: Vec<u32>,
    polled: Vec<u32>,
    returned: Vec<u32>,
    drops: Vec<u32>,
    order: [u32; 2],
    released: bool,
    ticks: u32,
    tick_returns: u32,
    tick_drops: u32,
    wakers: Vec<Waker>,
}
struct Operation(Option<u32>, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        let mut s = self.1.lock().unwrap();
        if let Some(n) = self.0 {
            s.drops.push(n);
        } else {
            s.tick_drops += 1;
        }
    }
}
#[test]
fn complete_export_shapes_and_zero_void_distinct_signatures_execute_indirect_abi() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (pkg, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[pkg], Some("api")).unwrap();
    let mut indirect = Vec::new();
    let mut voids = Vec::new();
    for item in resolve.worlds[world].exports.values() {
        if let wit_parser::WorldItem::Function(f) = item {
            let variant = if matches!(f.kind, wit_parser::FunctionKind::AsyncFreestanding) {
                wit_parser::abi::AbiVariant::GuestExportAsync
            } else {
                wit_parser::abi::AbiVariant::GuestExport
            };
            let abi = resolve.wasm_signature(variant, f);
            if ["run", "run-alt", "echo"].contains(&f.name.as_str()) {
                assert!(abi.indirect_params, "{} must be indirect", f.name);
                indirect.push(f.name.clone());
            }
            if ["zero", "nothing"].contains(&f.name.as_str()) {
                assert!(f.params.is_empty());
                voids.push(f.name.clone());
            }
            if f.name == "nothing" {
                assert!(f.result.is_none());
            }
            if f.name == "many" {
                assert_eq!(f.params.len(), 3);
            }
        }
    }
    assert_eq!(indirect.len(), 3);
    assert_eq!(voids.len(), 2);
    let options = AotOptions {
        exports: ["run", "run-alt", "echo", "zero", "nothing", "many"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        async_imports: ["work", "tick"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: n.into(),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    for (kind, bytes, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("export-shapes-{kind}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(imports, ["tick", "work"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::new(engine());
        let native = trace.clone();
        linker
            .root()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                let [packet, Val::U32(sequence)] = params else {
                    panic!("complete indirect native request")
                };
                let sequence = *sequence;
                assert!((1..=2).contains(&sequence));
                {
                    let mut s = native.lock().unwrap();
                    assert_native(packet, &s.requests[sequence as usize - 1]);
                    assert!(!s.starts.contains(&sequence));
                    s.starts.push(sequence);
                }
                let native = native.clone();
                let operation = Operation(Some(sequence), native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.polled.push(sequence);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if s.released && s.order[s.returned.len()] == sequence {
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
                    let mut s = native.lock().unwrap();
                    results[0] = s.replies[sequence as usize - 1].clone();
                    s.returned.push(sequence);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                })
            })
            .unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new_concurrent("tick", move |accessor, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                native.lock().unwrap().ticks += 1;
                let native = native.clone();
                let operation = Operation(None, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        if first {
                            first = false;
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    native.lock().unwrap().tick_returns += 1;
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance.get_func(&mut store, "run").unwrap();
        let alt = instance.get_func(&mut store, "run-alt").unwrap();
        let echo = instance.get_func(&mut store, "echo").unwrap();
        let zero = instance
            .get_typed_func::<(), (u32,)>(&mut store, "zero")
            .unwrap();
        let nothing = instance
            .get_typed_func::<(), ()>(&mut store, "nothing")
            .unwrap();
        let many = instance
            .get_typed_func::<(u64, String, Vec<Option<u32>>), ((u64, String, Vec<Option<u32>>),)>(
                &mut store, "many",
            )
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
                    instance
                        .get_typed_func::<(), (u32,)>(
                            &mut store,
                            if i == 0 {
                                "async-retirement-stats".into()
                            } else {
                                format!("async-retirement-stats-{i}")
                            },
                        )
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for round in 0..6usize {
            let distinct = round % 3 != 0;
            let tag = if distinct { "alt" } else { "run" };
            let other = if distinct { alt } else { run };
            let order = if round % 2 == 0 { [2, 1] } else { [1, 2] };
            let first = ordinary_packet(round, &format!("first-λ\0𝄞-{round}"));
            let second = ordinary_packet(round + 7, &format!("second-λ\0𝄞-{round}"));
            let ar = ordinary_packet(round + 5, &format!("reply-A-λ\0𝄞-{round}"));
            let br = ordinary_packet(round + 11, &format!("reply-B-λ\0𝄞-{round}"));
            *trace.lock().unwrap() = Trace {
                requests: vec![
                    with_text(first.clone(), &format!("first-λ\0𝄞-{round}|in|run")),
                    with_text(second.clone(), &format!("second-λ\0𝄞-{round}|in|{tag}")),
                ],
                replies: vec![ar.clone(), br.clone()],
                order,
                ..Default::default()
            };
            let ap = [first, Val::U32(1)];
            let bp = [second, Val::U32(2)];
            store.set_fuel(100_000_000).unwrap();
            let (aout, bout) = drive(store.run_concurrent(async |accessor| {
                let mut aout = [Val::Bool(false)];
                let mut bout = [Val::Bool(false)];
                {
                    let mut a = pin!(run.call_concurrent(accessor, &ap, &mut aout));
                    let mut b = pin!(other.call_concurrent(accessor, &bp, &mut bout));
                    std::future::poll_fn(|cx| {
                        assert!(a.as_mut().poll(cx).is_pending());
                        assert!(b.as_mut().poll(cx).is_pending());
                        let mut s = trace.lock().unwrap();
                        if s.polled.len() == 2 {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    let packet = ordinary_packet(round + 9, "sync-λ\0𝄞");
                    let mut output = [Val::Bool(false)];
                    echo.call_concurrent(accessor, &[packet.clone()], &mut output)
                        .await
                        .unwrap();
                    assert_native(&output[0], &with_text(packet, "sync-λ\0𝄞|sync"));
                    assert_eq!(zero.call_concurrent(accessor, ()).await.unwrap().0, 42);
                    nothing.call_concurrent(accessor, ()).await.unwrap();
                    let wide = [u64::MAX, 9007199254740993, 0][round % 3];
                    let label = format!("multi-λ\0𝄞-{round}");
                    let values = vec![None, Some(u32::MAX), Some(round as u32)];
                    let mut expected = values.clone();
                    expected.push(Some(42));
                    assert_eq!(
                        many.call_concurrent(accessor, (wide, label.clone(), values))
                            .await
                            .unwrap()
                            .0,
                        (wide, format!("{label}|many"), expected)
                    );
                    {
                        let s = trace.lock().unwrap();
                        assert!(s.returned.is_empty() && s.drops.is_empty());
                        assert_eq!((s.ticks, s.tick_returns, s.tick_drops), (3, 3, 3));
                    }
                    if observe {
                        assert_eq!(
                            operations
                                .unwrap()
                                .call_concurrent(accessor, ())
                                .await
                                .unwrap()
                                .0,
                            (128u64 << 32) | 2
                        );
                        let roots = if distinct {
                            [1, 1, 0, 0, 0]
                        } else {
                            [2, 0, 0, 0, 0]
                        };
                        for (d, n) in drivers.iter().zip(roots) {
                            assert_eq!(d.call_concurrent(accessor, ()).await.unwrap().0, n);
                        }
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        s.released = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    a.await.unwrap();
                    b.await.unwrap();
                }
                (aout, bout)
            }))
            .unwrap();
            assert_native_list(
                &aout,
                &[with_text(ar, &format!("reply-A-λ\0𝄞-{round}|out|run"))],
            );
            assert_native_list(
                &bout,
                &[with_text(br, &format!("reply-B-λ\0𝄞-{round}|out|{tag}"))],
            );
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.returned, order);
                let mut drops = s.drops.clone();
                drops.sort();
                assert_eq!(drops, [1, 2]);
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
                    128u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            println!(
                "export-shapes kind={kind} round={round} distinct={distinct} order={order:?} indirect-async=2 indirect-sync=1 zero-void-multiple=3 exact-all-ordinary=true native-drops=5 all-roots-retired=true"
            );
        }
    }
}
