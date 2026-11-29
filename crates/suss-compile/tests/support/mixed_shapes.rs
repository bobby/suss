//! Mixed indirect ABI over all ordinary boundary value kinds. Native comparison
//! helpers are reused from this repository's independent async-data fixture.
use super::*;
fn assert_native(actual: &Val, expected: &Val) {
    match (actual, expected) {
        (Val::Float32(a), Val::Float32(e)) => {
            if e.is_nan() {
                assert!(a.is_nan());
            } else {
                assert_eq!(a.to_bits(), e.to_bits());
            }
        }
        (Val::Float64(a), Val::Float64(e)) => {
            if e.is_nan() {
                assert!(a.is_nan());
            } else {
                assert_eq!(a.to_bits(), e.to_bits());
            }
        }
        (Val::Record(a), Val::Record(e)) => {
            assert_eq!(a.len(), e.len());
            for ((ak, av), (ek, ev)) in a.iter().zip(e) {
                assert_eq!(ak, ek);
                assert_native(av, ev);
            }
        }
        (Val::Tuple(a), Val::Tuple(e))
        | (Val::List(a), Val::List(e))
        | (Val::FixedLengthList(a), Val::FixedLengthList(e)) => assert_native_list(a, e),
        (Val::Map(a), Val::Map(e)) => {
            let mut a = a.iter().collect::<Vec<_>>();
            let mut e = e.iter().collect::<Vec<_>>();
            a.sort_by_key(|(key, _)| format!("{key:?}"));
            e.sort_by_key(|(key, _)| format!("{key:?}"));
            assert_eq!(a.len(), e.len());
            for ((ak, av), (ek, ev)) in a.into_iter().zip(e) {
                assert_native(ak, ek);
                assert_native(av, ev);
            }
        }
        (Val::Variant(ak, a), Val::Variant(ek, e)) => {
            assert_eq!(ak, ek);
            assert_native_option(a, e);
        }
        (Val::Option(a), Val::Option(e)) => assert_native_option(a, e),
        (Val::Result(Ok(a)), Val::Result(Ok(e))) | (Val::Result(Err(a)), Val::Result(Err(e))) => {
            assert_native_option(a, e)
        }
        (Val::Flags(a), Val::Flags(e)) => {
            let mut a = a.clone();
            let mut e = e.clone();
            a.sort();
            e.sort();
            assert_eq!(a, e);
        }
        _ => assert_eq!(actual, expected),
    }
}
fn assert_native_list(actual: &[Val], expected: &[Val]) {
    assert_eq!(actual.len(), expected.len());
    for (a, e) in actual.iter().zip(expected) {
        assert_native(a, e);
    }
}
fn assert_native_option(actual: &Option<Box<Val>>, expected: &Option<Box<Val>>) {
    match (actual, expected) {
        (Some(a), Some(e)) => assert_native(a, e),
        (None, None) => (),
        _ => panic!("native case changed: {actual:?} != {expected:?}"),
    }
}

fn ordinary_packet(index: usize, text: &str) -> Val {
    let n = index % 3;
    let wide = [u64::MAX, 9_007_199_254_740_993, 0][n];
    Val::Record(vec![
        ("truth".into(), Val::Bool(n % 2 == 0)),
        ("tiny-s".into(), Val::S8([i8::MIN, i8::MAX, 0][n])),
        ("tiny-u".into(), Val::U8([0, u8::MAX, 1][n])),
        ("short-s".into(), Val::S16([i16::MIN, i16::MAX, 0][n])),
        ("short-u".into(), Val::U16([0, u16::MAX, 1][n])),
        ("int-s".into(), Val::S32([i32::MIN, i32::MAX, 0][n])),
        ("int-u".into(), Val::U32([0, u32::MAX, 1][n])),
        (
            "long-s".into(),
            Val::S64([i64::MIN, i64::MAX, 9_007_199_254_740_993][n]),
        ),
        ("long-u".into(), Val::U64(wide)),
        (
            "small".into(),
            Val::Float32([-0.0, f32::MAX, f32::NEG_INFINITY][n]),
        ),
        (
            "wide".into(),
            Val::Float64([f64::MAX, -0.0, f64::INFINITY][n]),
        ),
        ("scalar".into(), Val::Char(['\0', 'λ', '🦀'][n])),
        ("text".into(), Val::String(text.into())),
        (
            "rights".into(),
            Val::Flags(if n == 0 {
                vec![]
            } else {
                vec!["read".into(), "execute".into()]
            }),
        ),
        (
            "category".into(),
            Val::Enum(["first", "middle", "last"][n].into()),
        ),
        (
            "selected".into(),
            if index % 2 == 0 {
                Val::Variant("empty".into(), None)
            } else {
                Val::Variant(
                    "data".into(),
                    Some(Box::new(Val::Tuple(vec![
                        Val::String("λ\0🦀".into()),
                        Val::List(vec![Val::U8(0), Val::U8(255)]),
                    ]))),
                )
            },
        ),
        (
            "nested".into(),
            Val::List(vec![
                Val::Option(None),
                Val::Option(Some(Box::new(Val::Result(Ok(Some(Box::new(Val::Tuple(
                    vec![Val::U64(wide), Val::String("nested𝄞".into())],
                )))))))),
                Val::Option(Some(Box::new(Val::Result(Err(Some(Box::new(
                    Val::String("typed-error".into()),
                ))))))),
            ]),
        ),
        (
            "lookup".into(),
            Val::Map(vec![
                (
                    Val::String("λ🦀".into()),
                    Val::List(vec![
                        Val::Option(None),
                        Val::Option(Some(Box::new(Val::U64(wide)))),
                    ]),
                ),
                (Val::String("".into()), Val::List(vec![])),
            ]),
        ),
        (
            "fixed".into(),
            Val::FixedLengthList(vec![Val::U16(0), Val::U16(255), Val::U16(u16::MAX)]),
        ),
        (
            "maybe".into(),
            match index % 4 {
                0 => Val::Option(None),
                1 => Val::Option(Some(Box::new(Val::Option(None)))),
                _ => Val::Option(Some(Box::new(Val::Option(Some(Box::new(Val::Bool(
                    index % 4 == 3,
                ))))))),
            },
        ),
        (
            "empty".into(),
            if index % 2 == 0 {
                Val::Result(Ok(None))
            } else {
                Val::Result(Err(None))
            },
        ),
    ])
}

const WIT: &str = r#"package test:mixed-shapes;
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
 import tick:func();
 import prepare:func(value:packet,sequence:u32)->packet;
 import work:async func(value:packet,sequence:u32)->packet;
 import finish:func(value:packet)->packet;
 export run:async func(value:packet,sequence:u32)->packet;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(def marker (host/tick))
(defn run [packet sequence]
 (future
  (if (nil? marker) nil (throw "void initializer must yield nil"))
  (if (nil? (host/tick)) nil (throw "void sync call must yield nil"))
  (let [first (host/prepare (assoc packet :text (str (:text packet) "|source-before")) sequence)
        reply (await (host/work first sequence))]
   (host/finish (assoc reply :text (str (:text reply) "|source-after"))))))"#;
#[derive(Clone)]
struct Case {
    index: usize,
    pending: bool,
    input: Val,
    prepare_request: Val,
    prepare_reply: Val,
    work_reply: Val,
    finish_request: Val,
    finish_reply: Val,
}
struct DropGuard(Arc<AtomicUsize>);
impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
#[test]
fn every_ordinary_shape_survives_mixed_sync_async_indirect_transfers() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for item in resolve.worlds[world]
        .imports
        .values()
        .chain(resolve.worlds[world].exports.values())
    {
        let wit_parser::WorldItem::Function(function) = item else {
            continue;
        };
        let abi = match (function.name.as_str(), &function.kind) {
            ("tick", _) => continue,
            ("run", _) => wit_parser::abi::AbiVariant::GuestExportAsync,
            (_, wit_parser::FunctionKind::AsyncFreestanding) => {
                wit_parser::abi::AbiVariant::GuestImportAsync
            }
            _ => wit_parser::abi::AbiVariant::GuestImport,
        };
        assert!(
            resolve.wasm_signature(abi, function).indirect_params,
            "{} must exercise the indirect ABI",
            function.name
        );
    }
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: vec![
            ("finish".into(), Symbol::namespaced("host", "finish")),
            ("tick".into(), Symbol::namespaced("host", "tick")),
            ("prepare".into(), Symbol::namespaced("host", "prepare")),
        ],
        async_imports: vec![AsyncImportMapping {
            wit_name: "work".into(),
            source: Symbol::namespaced("host", "work"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("mixed-shapes-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_MIXED_IMPORT_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["finish", "prepare", "tick", "work"]);
        let expected = Arc::new(Mutex::new(None::<Case>));
        let ticks = Arc::new(AtomicUsize::new(0));
        let prepares = Arc::new(AtomicUsize::new(0));
        let finishes = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let sync_gc = Arc::new(AtomicUsize::new(0));
        let async_gc = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let (count, collections) = (ticks.clone(), sync_gc.clone());
        linker
            .root()
            .func_new("tick", move |mut context, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                count.fetch_add(1, Ordering::SeqCst);
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        let (input, count, collections) = (expected.clone(), prepares.clone(), sync_gc.clone());
        linker
            .root()
            .func_new("prepare", move |mut context, _, params, results| {
                let case = input.lock().unwrap().clone().unwrap();
                assert_eq!(count.fetch_add(1, Ordering::SeqCst), case.index);
                assert_native_list(params, &[case.prepare_request, Val::U32(case.index as u32)]);
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = case.prepare_reply;
                Ok(())
            })
            .unwrap();
        let (input, count, collections) = (expected.clone(), finishes.clone(), sync_gc.clone());
        linker
            .root()
            .func_new("finish", move |mut context, _, params, results| {
                let case = input.lock().unwrap().clone().unwrap();
                assert_eq!(count.fetch_add(1, Ordering::SeqCst), case.index);
                assert_native_list(params, &[case.finish_request]);
                context.as_context_mut().gc(None)?;
                collections.fetch_add(1, Ordering::SeqCst);
                results[0] = case.finish_reply;
                Ok(())
            })
            .unwrap();
        let (input, count, disposals, collections) = (
            expected.clone(),
            starts.clone(),
            drops.clone(),
            async_gc.clone(),
        );
        linker
            .root()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                let case = input.lock().unwrap().clone().unwrap();
                assert_eq!(count.fetch_add(1, Ordering::SeqCst), case.index);
                assert_native_list(
                    params,
                    &[case.prepare_reply.clone(), Val::U32(case.index as u32)],
                );
                let guard = DropGuard(disposals.clone());
                let collections = collections.clone();
                Box::pin(async move {
                    let _guard = guard;
                    if case.pending {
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
                    }
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    collections.fetch_add(1, Ordering::SeqCst);
                    results[0] = case.work_reply;
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        assert_eq!(ticks.load(Ordering::SeqCst), 1);
        let run = instance.get_func(&mut store, "run").unwrap();
        for index in 0..24 {
            let case = Case {
                index,
                pending: index % 5 != 0,
                input: ordinary_packet(index, "λ𝄞\0"),
                prepare_request: ordinary_packet(index, "λ𝄞\0|source-before"),
                prepare_reply: ordinary_packet(index, "λ𝄞\0|source-before|sync-before"),
                work_reply: ordinary_packet(index, "λ𝄞\0|source-before|sync-before|async"),
                finish_request: ordinary_packet(
                    index,
                    "λ𝄞\0|source-before|sync-before|async|source-after",
                ),
                finish_reply: ordinary_packet(
                    index,
                    "λ𝄞\0|source-before|sync-before|async|source-after|sync-after",
                ),
            };
            *expected.lock().unwrap() = Some(case.clone());
            let params = [case.input.clone(), Val::U32(index as u32)];
            let mut result = [Val::Bool(false)];
            store.set_fuel(10_000_000).unwrap();
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, &params, &mut result).await
            }))
            .unwrap()
            .unwrap();
            assert_native_list(&result, &[case.finish_reply]);
            assert_eq!(ticks.load(Ordering::SeqCst), index + 2);
            for count in [&prepares, &finishes, &starts, &drops] {
                assert_eq!(count.load(Ordering::SeqCst), index + 1);
            }
            store.gc(None).unwrap();
            if kind == "observed" {
                let canonical = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(canonical.call_async(&mut store, ())).unwrap().0, 0);
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    64u64 << 32
                );
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(sync_gc.load(Ordering::SeqCst), 73);
        assert_eq!(async_gc.load(Ordering::SeqCst), 24);
    }
}
