//! Original Suss native oracle for ordinary data on imported async statics.
use super::super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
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
    component::{Component, Linker, ResourceType},
};

type Packet = (u64, String, Vec<Option<(u64, String)>>);
const CANONICAL: &str = "test:async-static-data/factory@1.0.0";
const WIT: &str = r#"package test:async-static-data@1.0.0;
interface factory {
 type packet = tuple<u64,string,list<option<tuple<u64,string>>>>;
 resource marker { echo: static async func(value:packet,mode:u32)->result<packet,string>; }
}
world api {
 import maker:factory;
 export run:async func(value:tuple<u64,string,list<option<tuple<u64,string>>>>,mode:u32)
  ->result<tuple<u64,string,list<option<tuple<u64,string>>>>,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [value mode]
 (future
  (try
   (let [reply (await (host/echo (list (first value) (str (second value) "|send") (nth value 2)) mode))]
    (if (= mode 2) (throw :source)
     (if (suss.result/err? reply) reply
      (let [v (suss.result/value reply)]
       (suss.result/ok (list (first v) (str (second v) "|return")
                    (conj (nth v 2) (list 42 "tail λ\u0000🦀"))))))))
   (catch :default error
    (if (= error :source) (suss.result/err "caught-source λ\u0000🦀") (throw error))))))"#;

#[derive(Default)]
struct Trace {
    input: Option<(Packet, u32)>,
    polled: bool,
    released: bool,
    returned: bool,
    drops: usize,
    wakers: Vec<Waker>,
}
struct State(Arc<Mutex<Trace>>);
struct Marker;
struct Operation(Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.0.lock().unwrap().drops += 1;
    }
}
fn provider(canonical: bool) -> &'static str {
    if canonical { CANONICAL } else { "maker" }
}
fn compile(canonical: bool, static_exports: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    let mut schema = if canonical {
        WIT.replace("import maker:factory;", "import factory;")
    } else {
        WIT.into()
    };
    if static_exports {
        let begin = schema.find(" export run:").unwrap();
        schema.truncate(begin);
        schema.push_str(" export service:factory; export mirror:factory; }\n");
    }
    std::fs::write(&wit, &schema).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let paths = resolve.worlds[world]
        .imports
        .iter()
        .flat_map(|(key, item)| {
            let wit_parser::WorldItem::Interface { id, .. } = item else {
                panic!("unexpected import")
            };
            resolve.interfaces[*id]
                .functions
                .iter()
                .map(|(name, function)| {
                    assert!(matches!(
                        function.kind,
                        wit_parser::FunctionKind::AsyncStatic(_)
                    ));
                    format!("{}#{name}", resolve.name_world_key(key))
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let path = format!("{}#[static]marker.echo", provider(canonical));
    assert_eq!(paths, [path.clone()]);
    let export_mappings = if static_exports {
        let mut actual = Vec::new();
        for (key, item) in &resolve.worlds[world].exports {
            let wit_parser::WorldItem::Interface { id, .. } = item else { panic!("expected exported static interface"); };
            for (name, f) in &resolve.interfaces[*id].functions {
                assert!(matches!(f.kind, wit_parser::FunctionKind::AsyncStatic(_)));
                actual.push(format!("{}#{name}", resolve.name_world_key(key)));
            }
        }
        actual.sort();
        assert_eq!(actual, ["mirror#[static]marker.echo", "service#[static]marker.echo"]);
        actual.into_iter().map(|path| (path, Symbol::namespaced("app", "run"))).collect()
    } else { vec![("run".into(), Symbol::namespaced("app", "run"))] };
    println!(
        "static-data canonical={canonical} static-exports={static_exports} upstream-paths={paths:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: export_mappings,
            async_imports: vec![AsyncImportMapping {
                wit_name: path,
                source: Symbol::namespaced("host", "echo"),
            }],
            ..Default::default()
        },
    )
    .unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
fn linker(canonical: bool) -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut p = linker.instance(provider(canonical)).unwrap();
    p.resource("marker", ResourceType::host::<Marker>(), |_, _| {
        Err(wasmtime::Error::msg(
            "ordinary static data unexpectedly drops a resource",
        ))
    })
    .unwrap();
    p.func_wrap_concurrent(
        "[static]marker.echo",
        |accessor, (value, mode): (Packet, u32)| {
            let trace = accessor.with(|mut access| access.as_context_mut().data().0.clone());
            assert!(
                trace
                    .lock()
                    .unwrap()
                    .input
                    .replace((value.clone(), mode))
                    .is_none()
            );
            Box::pin(async move {
                let operation = Operation(trace.clone());
                std::future::poll_fn(|cx| {
                    let mut s = trace.lock().unwrap();
                    if !s.polled {
                        s.polled = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    if s.released {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                let reply = if mode == 1 {
                    Err("typed λ\u{0}🦀".to_owned())
                } else {
                    Ok((
                        value.0.rotate_left(7),
                        format!("{}|provider", value.1),
                        value.2,
                    ))
                };
                trace.lock().unwrap().returned = true;
                drop(operation);
                Ok((reply,))
            })
        },
    )
    .unwrap();
    linker
}

#[test]
fn ordinary_static_data_preserves_exact_nested_values_typed_errors_and_caught_source_errors() {
    check_data(false);
}
pub(super) fn check_data(static_exports: bool) {
    let profile = if static_exports { "static-export-data" } else { "static-data" };
    let variable = if static_exports { "SUSS_ASYNC_STATIC_EXPORT_DATA_SCOPES" } else { "SUSS_ASYNC_STATIC_DATA_SCOPES" };
    let scopes = std::env::var(variable)
        .map_or(10_000usize, |value| value.parse().unwrap());
    assert!(scopes >= 16);
    for canonical in [false, true] {
        let original = compile(canonical, static_exports);
        let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("{profile}-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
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
            let mut store = Store::new(engine(), State(trace.clone()));
            store.set_fuel(100_000_000).unwrap();
            let instance = match drive(linker(canonical).instantiate_async(&mut store, &component))
            {
                Ok(instance) => instance,
                Err(error) => {
                    drop(store);
                    panic!("static data instantiation Store consumed: {error:#}");
                }
            };
            let mut runs = Vec::new();
            if static_exports {
                let mut expected = vec!["service", "mirror"];
                if observe { expected.extend(["canonical-stats", "async-ownership-stats", "async-retirement-stats", "async-retirement-stats-1"]); }
                assert_eq!(component.component_type().exports(engine()).map(|(name, _)| name).collect::<Vec<_>>(), expected);
                for interface in ["service", "mirror"] {
                    let (_, parent) = instance.get_export(&mut store, None, interface).unwrap();
                    let (_, index) = instance.get_export(&mut store, Some(&parent), "[static]marker.echo").unwrap();
                    runs.push(instance.get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, index).unwrap());
                }
            } else {
                runs.push(instance.get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, "run").unwrap());
            }
            for scope in 0..scopes {
                let wide = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
                let text = format!("scope-{} λ\u{0}🦀", scope % 7);
                let nested = (0..scope % 4)
                    .map(|i| {
                        if i % 3 == 0 {
                            None
                        } else {
                            Some((wide.wrapping_sub(i as u64), format!("nested-{i} β\u{0}")))
                        }
                    })
                    .collect::<Vec<_>>();
                let value = (wide, text, nested);
                let mode = (scope % 3) as u32;
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let run = runs[scope % runs.len()];
                let execution = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(run.call_concurrent(accessor, (value.clone(), mode)));
                    std::future::poll_fn(|cx| {
                        match call.as_mut().poll(cx) {
                            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                            Poll::Ready(Ok(_)) => {
                                return Poll::Ready(Err(wasmtime::Error::msg(
                                    "ordinary static returned before external release",
                                )));
                            }
                            Poll::Pending => (),
                        }
                        let mut s = trace.lock().unwrap();
                        if s.polled {
                            assert!(!s.released && !s.returned);
                            assert_eq!(
                                s.input,
                                Some(((wide, format!("{}|send", value.1), value.2.clone()), mode))
                            );
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    {
                        let mut s = trace.lock().unwrap();
                        s.released = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                    call.await
                }))
                .and_then(|result| result);
                let actual = match execution {
                    Ok((actual,)) => actual,
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!(
                            "static-data-store-consumed polled={} returned={} native-drops={}",
                            s.polled, s.returned, s.drops
                        );
                        panic!("ordinary static failed: {error:#}");
                    }
                };
                let expected = match mode {
                    1 => Err("typed λ\u{0}🦀".into()),
                    2 => Err("caught-source λ\u{0}🦀".into()),
                    _ => {
                        let mut nested = value.2.clone();
                        nested.push(Some((42, "tail λ\u{0}🦀".into())));
                        Ok((
                            wide.rotate_left(7),
                            format!("{}|send|provider|return", value.1),
                            nested,
                        ))
                    }
                };
                assert_eq!(actual, expected);
                if let Err(error) = store.gc(None) {
                    drop(store);
                    panic!("static data return GC Store consumed: {error:#}");
                }
                {
                    let s = trace.lock().unwrap();
                    assert!(s.returned);
                    assert_eq!(s.drops, 1);
                }
                if observe {
                    for name in ["canonical-stats", "async-ownership-stats"] {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        let count = match drive(f.call_async(&mut store, ())) {
                            Ok((n,)) => n,
                            Err(error) => {
                                drop(store);
                                panic!("static data observer Store consumed: {error:#}");
                            }
                        };
                        assert_eq!(count & 0xffff_ffff, 0);
                        if name == "canonical-stats" {
                            assert_eq!(count, 0);
                        } else {
                            assert!(count >> 32 <= 64);
                        }
                    }
                    for driver in 0..if static_exports { 2 } else { 1 } {
                    let name = if driver == 0 { "async-retirement-stats".to_owned() } else { format!("async-retirement-stats-{driver}") };
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, &name)
                        .unwrap();
                    let count = match drive(f.call_async(&mut store, ())) {
                        Ok((n,)) => n,
                        Err(error) => {
                            drop(store);
                            panic!("static data driver observer Store consumed: {error:#}");
                        }
                    };
                    assert_eq!(count, 0);
                    }
                }
                if scope % 1000 == 999 {
                    println!("{profile}-progress canonical={canonical} observed={observe} completed={}", scope + 1);
                }
            }
            println!(
                "{profile} canonical={canonical} observed={observe} scopes={scopes} exact-wide-unicode-nested=true native-root-Pending=true checked-Pending-GC={scopes} checked-return-GC={scopes} native-operation-drops={scopes} typed-error-and-caught-source-error=true observed-canonical-journal-driver=0-if-observed"
            );
        }
    }
}
