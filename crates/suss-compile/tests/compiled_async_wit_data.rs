//! Actual pending canonical data calls through public source-file compilation.
use suss_compile::portable_session::gc::*;
use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Config, Engine, Store,
    component::{Component, Instance, Linker, TypedFunc, Val},
};

#[path = "support/async_allocation_attempts.rs"]
mod async_allocation_attempts;
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;

const WIT: &str = r#"package test:async-data;
world api {
  record packet {
    wide: u64,
    signed: s64,
    label: string,
    points: list<u64>,
    maybe: option<tuple<u64,string>>,
  }
  import exchange: async func(value:packet, fail:bool)->result<packet,string>;
  export run: async func(value:packet, fail:bool)->result<packet,string>;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await]]))
(defn run [packet fail]
  (future
    (let [request (assoc packet :wide (+' (:wide packet) 1)
                               :signed (+' (:signed packet) 1))
          result (await (host/exchange request fail))]
      (if (suss.result/ok? result)
        (let [reply (suss.result/value result)]
          (suss.result/ok (assoc reply :label (str (:label reply) "|source")
                            :points (conj (:points reply) 9007199254740993))))
        result))))"#;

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
    wide: u64,
    signed: i64,
    label: String,
    points: Vec<u64>,
    maybe: Option<(u64, String)>,
}
fn value(packet: &Packet) -> Val {
    Val::Record(vec![
        ("wide".into(), Val::U64(packet.wide)),
        ("signed".into(), Val::S64(packet.signed)),
        ("label".into(), Val::String(packet.label.clone())),
        (
            "points".into(),
            Val::List(packet.points.iter().copied().map(Val::U64).collect()),
        ),
        (
            "maybe".into(),
            Val::Option(
                packet
                    .maybe
                    .as_ref()
                    .map(|(n, s)| Box::new(Val::Tuple(vec![Val::U64(*n), Val::String(s.clone())]))),
            ),
        ),
    ])
}
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_map(true)
            .wasm_component_model_fixed_length_lists(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .wasm_backtrace(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
struct WakeThread(std::thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn drive<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "canonical data transfer stalled"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(2));
            }
        }
    }
}

struct OwnershipStats {
    operations: TypedFunc<(), (u64,)>,
    invocation: TypedFunc<(), (u32,)>,
}
impl OwnershipStats {
    fn new(instance: Instance, store: &mut Store<()>) -> Self {
        Self {
            operations: instance
                .get_typed_func(&mut *store, "async-ownership-stats")
                .unwrap(),
            invocation: instance
                .get_typed_func(&mut *store, "async-retirement-stats")
                .unwrap(),
        }
    }
    fn assert_retired(&self, store: &mut Store<()>) {
        assert_eq!(
            drive(self.operations.call_async(&mut *store, ()))
                .unwrap()
                .0,
            64u64 << 32,
            "fixed 64 reusable slots, zero rooted operations"
        );
        assert_eq!(
            drive(self.invocation.call_async(&mut *store, ()))
                .unwrap()
                .0,
            0,
            "no invocation future or active/interrupted/quarantined/cancelled state"
        );
    }
}

struct DataCall<T> {
    input: T,
    request: T,
    reply: T,
    result: Result<T, String>,
    pending: bool,
}

fn data_calls<T>(
    wit_source: &str,
    source_text: &str,
    schema_imports: &[&str],
    label: &str,
    data_value: fn(&T) -> Val,
    cases: Vec<DataCall<T>>,
) where
    T: wasmtime::component::ComponentType
        + wasmtime::component::Lift
        + wasmtime::component::Lower
        + Clone
        + std::fmt::Debug
        + PartialEq
        + Send
        + Sync
        + 'static,
{
    let (original, observed) = data_components(wit_source, source_text, schema_imports, label);
    let engine = engine();
    for (artifact, bytes) in [("original", &original), ("observed", &observed)] {
        let component = Component::new(engine, bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine)
                .map(|(n, _)| n)
                .collect::<Vec<_>>(),
            ["exchange"]
        );
        let expected = Arc::new(Mutex::new(None::<(T, bool, T, bool)>));
        let polls = Arc::new(AtomicUsize::new(0));
        let received = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine);
        let (requests, polled, calls) = (expected.clone(), polls.clone(), received.clone());
        linker
            .root()
            .func_new_concurrent("exchange", move |_, _, params, results| {
                let (request, fail, reply, pending) = requests.lock().unwrap().clone().unwrap();
                let (polled, calls) = (polled.clone(), calls.clone());
                Box::pin(async move {
                    if pending {
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            polled.fetch_add(1, Ordering::SeqCst);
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
                    assert_eq!(params, &[data_value(&request), Val::Bool(fail)]);
                    calls.fetch_add(1, Ordering::SeqCst);
                    results[0] = if fail {
                        Val::Result(Err(Some(Box::new(Val::String("host-error".into())))))
                    } else {
                        Val::Result(Ok(Some(Box::new(data_value(&reply)))))
                    };
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance = match drive(linker.instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => {
                if let Some(exception) = store.take_pending_exception() {
                    let payload = exception.rooted_field(&mut store, 0).unwrap();
                    if let Some(value) = payload.anyref().flatten() {
                        if let Ok(Some(object)) = value.rooted_struct(&mut store) {
                            let fields = object.rooted_fields(&mut store).unwrap();
                            for field in &fields {
                                if let Some(value) = field.anyref().flatten() {
                                    if let Ok(Some(array)) = value.rooted_array(&mut store) {
                                        let values =
                                            array.rooted_elements(&mut store).unwrap();
                                        if values.iter().all(|v| {
                                            v.i32().is_some_and(|n| (0..=65535).contains(&n))
                                        }) {
                                            let units = values
                                                .iter()
                                                .map(|v| v.unwrap_i32() as u16)
                                                .collect::<Vec<_>>();
                                            eprintln!(
                                                "pending exception string: {:?}",
                                                String::from_utf16_lossy(&units)
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                drop(store);
                panic!("failed component initialization; Store retired: {error:#}");
            }
        };
        let run = instance
            .get_typed_func::<(T, bool), (Result<T, String>,)>(&mut store, "run")
            .unwrap();
        let stats = (artifact == "observed").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let ownership = (artifact == "observed").then(|| OwnershipStats::new(instance, &mut store));
        for (index, case) in cases.iter().enumerate() {
            let fail = case.result.is_err();
            *expected.lock().unwrap() =
                Some((case.request.clone(), fail, case.reply.clone(), case.pending));
            store.set_fuel(100_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (case.input.clone(), fail))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, case.result, "{label}/{artifact} call{index}");
            store.gc(None).unwrap();
            if let Some(stats) = stats {
                assert_eq!(
                    drive(stats.call_async(&mut store, ())).unwrap().0,
                    0,
                    "{label}/{artifact} live canonical blocks/bytes after call{index}"
                );
            }
            if let Some(stats) = &ownership {
                stats.assert_retired(&mut store);
            }
        }
        assert_eq!(received.load(Ordering::SeqCst), cases.len());
        assert!(
            polls.load(Ordering::SeqCst) >= 2 * cases.iter().filter(|case| case.pending).count()
        );
    }
}

fn packet_call(index: usize) -> DataCall<Packet> {
    let wide = [0, 9_007_199_254_740_993, u64::MAX - 8][index % 3];
    let input = Packet {
        wide,
        signed: i64::MIN,
        label: "λ𝄞\0".into(),
        points: vec![u64::MAX, wide],
        maybe: Some((wide, "nested𝄞".into())),
    };
    let mut request = input.clone();
    request.wide += 1;
    request.signed += 1;
    let mut reply = request.clone();
    reply.wide += 2;
    reply.label.push_str("|host");
    let result = if index % 2 == 1 {
        Err("host-error".into())
    } else {
        let mut output = reply.clone();
        output.label.push_str("|source");
        output.points.push(9_007_199_254_740_993);
        Ok(output)
    };
    DataCall {
        input,
        request,
        reply,
        result,
        pending: index % 5 != 0,
    }
}

#[test]
fn pending_public_data_calls_preserve_native_values_and_retire_owned_memory() {
    data_calls(
        WIT,
        SOURCE,
        &["packet"],
        "packet",
        value,
        (0..30).map(packet_call).collect(),
    );
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    wasmtime::component::ComponentType,
    wasmtime::component::Lift,
    wasmtime::component::Lower,
)]
#[component(record)]
struct Envelope {
    head: Packet,
    tails: (u64, u64, u64, u64, u64, u64, u64, u64),
}
fn envelope_value(envelope: &Envelope) -> Val {
    let (a, b, c, d, e, f, g, h) = envelope.tails;
    Val::Record(vec![
        ("head".into(), value(&envelope.head)),
        (
            "tails".into(),
            Val::Tuple([a, b, c, d, e, f, g, h].into_iter().map(Val::U64).collect()),
        ),
    ])
}
#[test]
fn pending_public_data_calls_use_indirect_parameters_and_task_return() {
    let wit = WIT.replace("  import exchange:",
        "  record envelope { head: packet, tails: tuple<u64,u64,u64,u64,u64,u64,u64,u64> }\n  import exchange:")
        .replace("value:packet", "value:envelope")
        .replace("->result<packet,string>", "->result<envelope,string>");
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for item in resolve.worlds[world]
        .imports
        .values()
        .chain(resolve.worlds[world].exports.values())
    {
        if let wit_parser::WorldItem::Function(function) = item {
            for abi in [
                wit_parser::abi::AbiVariant::GuestImportAsync,
                wit_parser::abi::AbiVariant::GuestExportAsync,
            ] {
                assert!(resolve.wasm_signature(abi, function).indirect_params);
            }
            // A result used as the single parameter of synchronous lowering has
            // exactly the task.return flat/indirect threshold (16 flat values).
            let mut returned = function.clone();
            returned.params = vec![wit_parser::Param {
                name: "result".into(),
                ty: function.result.unwrap(),
                span: Default::default(),
            }];
            returned.result = None;
            assert!(
                resolve
                    .wasm_signature(wit_parser::abi::AbiVariant::GuestImport, &returned)
                    .indirect_params
            );
        }
    }
    let source = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defn run [envelope fail]
      (future
        (let [packet (:head envelope)
              request (assoc packet :wide (+' (:wide packet) 1)
                                    :signed (+' (:signed packet) 1))
              result (await (host/exchange (assoc envelope :head request) fail))]
          (if (suss.result/ok? result)
            (let [returned (suss.result/value result) reply (:head returned)]
              (suss.result/ok (assoc returned :head
                (assoc reply :label (str (:label reply) "|source")
                             :points (conj (:points reply) 9007199254740993)))))
            result))))"#;
    let cases = (0..30)
        .map(|index| {
            let packet = packet_call(index);
            let tails = (u64::MAX, 0, 9_007_199_254_740_993, index as u64, 4, 5, 6, 7);
            DataCall {
                input: Envelope {
                    head: packet.input,
                    tails,
                },
                request: Envelope {
                    head: packet.request,
                    tails,
                },
                reply: Envelope {
                    head: packet.reply,
                    tails,
                },
                result: packet.result.map(|head| Envelope { head, tails }),
                pending: packet.pending,
            }
        })
        .collect();
    data_calls(
        &wit,
        source,
        &["packet", "envelope"],
        "indirect",
        envelope_value,
        cases,
    );
}

fn data_components(
    wit_source: &str,
    source_text: &str,
    schema_imports: &[&str],
    label: &str,
) -> (Vec<u8>, Vec<u8>) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_source).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "exchange".into(),
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    // Runtime import iteration excludes schema-only types. Preserve/check both
    // the actual selected binary imports and the runtime provider contract.
    let mut depth = 0;
    let mut selected_imports = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&original) {
        match payload.unwrap() {
            wasmparser::Payload::Version { .. } => depth += 1,
            wasmparser::Payload::End(_) => depth -= 1,
            wasmparser::Payload::ComponentImportSection(section) if depth == 1 => {
                for item in section {
                    let item = item.unwrap();
                    selected_imports.push((item.name.name.to_owned(), item.ty.kind()));
                }
            }
            _ => {}
        }
    }
    let mut expected_imports = schema_imports
        .iter()
        .map(|name| ((*name).to_owned(), wasmparser::ComponentExternalKind::Type))
        .collect::<Vec<_>>();
    expected_imports.push(("exchange".into(), wasmparser::ComponentExternalKind::Func));
    assert_eq!(selected_imports, expected_imports);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (name, bytes) in [("original", &original), ("observed", &observed)] {
        use sha2::{Digest, Sha256};
        println!(
            "artifact={label}-{name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_DATA_ARTIFACT_DIR") {
            let directory = std::path::PathBuf::from(path);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(format!("{label}-{name}.wasm")), bytes).unwrap();
        }
    }
    (original, observed)
}

#[derive(Clone)]
struct DynamicCall {
    input: Vec<Val>,
    request: Vec<Val>,
    reply: Vec<Val>,
    result: Vec<Val>,
    pending: bool,
}

// Compare unordered maps without hiding float/negative-zero representation or
// option/result/variant distinctions in the rest of the native value graph.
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

fn dynamic_data_calls(
    wit: &str,
    source: &str,
    schemas: &[&str],
    label: &str,
    cases: Vec<DynamicCall>,
) {
    let (original, observed) = data_components(wit, source, schemas, label);
    for (artifact, bytes) in [("original", &original), ("observed", &observed)] {
        let component = Component::new(engine(), bytes).unwrap();
        let expected = Arc::new(Mutex::new(None::<DynamicCall>));
        let calls = Arc::new(AtomicUsize::new(0));
        let polls = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let (host_expected, host_calls, host_polls) =
            (expected.clone(), calls.clone(), polls.clone());
        linker
            .root()
            .func_new_concurrent("exchange", move |_, _, params, results| {
                let case = host_expected.lock().unwrap().clone().unwrap();
                let (calls, polls) = (host_calls.clone(), host_polls.clone());
                Box::pin(async move {
                    assert_native_list(params, &case.request);
                    if case.pending {
                        let mut first = true;
                        std::future::poll_fn(|cx| {
                            polls.fetch_add(1, Ordering::SeqCst);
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
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(results.len(), case.reply.len());
                    results.clone_from_slice(&case.reply);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance.get_func(&mut store, "run").unwrap();
        let stats = (artifact == "observed").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let ownership = (artifact == "observed").then(|| OwnershipStats::new(instance, &mut store));
        for (index, case) in cases.iter().enumerate() {
            *expected.lock().unwrap() = Some(case.clone());
            let mut output = vec![Val::Bool(false); case.result.len()];
            store.set_fuel(100_000_000).unwrap();
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, &case.input, &mut output)
                    .await
            }))
            .unwrap()
            .unwrap();
            assert_native_list(&output, &case.result);
            store.gc(None).unwrap();
            if let Some(stats) = stats {
                assert_eq!(
                    drive(stats.call_async(&mut store, ())).unwrap().0,
                    0,
                    "{label}/{artifact} canonical memory after call{index}"
                );
            }
            if let Some(stats) = &ownership {
                stats.assert_retired(&mut store);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), cases.len());
        assert!(
            polls.load(Ordering::SeqCst) >= 2 * cases.iter().filter(|case| case.pending).count()
        );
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

#[test]
fn pending_data_preserves_every_ordinary_shape_and_nested_case() {
    let wit = r#"package test:async-shapes;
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
      import exchange: async func(value:packet, sequence:u32)->packet;
      export run: async func(value:packet, sequence:u32)->packet;
    }"#;
    let source = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defn run [packet sequence]
      (future
        (let [request (assoc packet :text (str (:text packet) "|request"))
              reply (await (host/exchange request sequence))]
          (assoc reply :text (str (:text reply) "|source")))))"#;
    let cases = (0..24)
        .map(|index| DynamicCall {
            input: vec![ordinary_packet(index, "λ𝄞\0"), Val::U32(index as u32)],
            request: vec![
                ordinary_packet(index, "λ𝄞\0|request"),
                Val::U32(index as u32),
            ],
            reply: vec![ordinary_packet(index, "λ𝄞\0|request|host")],
            result: vec![ordinary_packet(index, "λ𝄞\0|request|host|source")],
            pending: index % 5 != 0,
        })
        .collect();
    dynamic_data_calls(
        wit,
        source,
        &["rights", "category", "selected", "packet"],
        "ordinary",
        cases,
    );
}

#[test]
fn zero_arguments_void_results_and_distinct_async_signatures_execute() {
    let imports = "(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))";
    let fixtures = [
        (
            "zero-import",
            "import exchange: async func()->string; export run: async func(value:u32)->tuple<u32,string>;",
            "(defn run [value] (future (list value (await (host/exchange)))))",
            DynamicCall {
                input: vec![Val::U32(u32::MAX)],
                request: vec![],
                reply: vec![Val::String("λ\0🦀".into())],
                result: vec![Val::Tuple(vec![
                    Val::U32(u32::MAX),
                    Val::String("λ\0🦀".into()),
                ])],
                pending: true,
            },
        ),
        (
            "void-import",
            "import exchange: async func(text:string,wide:u64); export run: async func()->string;",
            "(defn run [] (future (await (host/exchange \"λ🦀\" 18446744073709551615N)) \"done𝄞\"))",
            DynamicCall {
                input: vec![],
                request: vec![Val::String("λ🦀".into()), Val::U64(u64::MAX)],
                reply: vec![],
                result: vec![Val::String("done𝄞".into())],
                pending: true,
            },
        ),
        (
            "void-export",
            "import exchange: async func()->u32; export run: async func();",
            "(defn run [] (future (await (host/exchange)) nil))",
            DynamicCall {
                input: vec![],
                request: vec![],
                reply: vec![Val::U32(u32::MAX)],
                result: vec![],
                pending: true,
            },
        ),
    ];
    for (label, functions, source, case) in fixtures {
        let wit = format!("package test:async-signatures; world api {{ {functions} }}");
        let source = format!("{imports} {source}");
        let mut immediate = case.clone();
        immediate.pending = false;
        dynamic_data_calls(&wit, &source, &[], label, vec![case, immediate]);
    }
}

#[test]
fn varied_data_success_errors_and_cancellation_retire_ten_thousand_scopes() {
    const SCOPES: usize = 10_000;
    let wit = WIT.replace("fail:bool", "mode:u32");
    let source = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (def trace 0)
    (defn run [packet mode]
      (future
        (if (== mode 4)
          (suss.result/ok (assoc packet :wide trace))
          (do
            (if (not= trace (:signed packet)) (throw "cleanup count changed") nil)
            (let [dependency (host/exchange packet mode)]
              (if (>= mode 2) (suss.async/cancel! dependency) nil)
              (try (await dependency)
                (catch :default error (suss.result/err "cancelled"))
                (finally (def trace (+ trace 1)))))))))"#;
    let (original, observed) = data_components(&wit, source, &["packet"], "retirement");
    for (artifact, bytes) in [("original", &original), ("observed", &observed)] {
        let component = Component::new(engine(), bytes).unwrap();
        struct Operation(Arc<AtomicUsize>);
        impl Drop for Operation {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let starts = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let returns = Arc::new(AtomicUsize::new(0));
        let expected = Arc::new(Mutex::new(None::<(Packet, u32)>));
        let mut linker = Linker::new(engine());
        let (host_starts, host_drops, host_returns, host_expected) = (
            starts.clone(),
            drops.clone(),
            returns.clone(),
            expected.clone(),
        );
        linker
            .root()
            .func_new_concurrent("exchange", move |_, _, params, results| {
                let (mut packet, mode) = host_expected.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[value(&packet), Val::U32(mode)]);
                host_starts.fetch_add(1, Ordering::SeqCst);
                // Own the operation before its first poll, including cancellation
                // that wins before polling. Mode2 can never produce a result frame.
                let operation = Operation(host_drops.clone());
                let returns = host_returns.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if mode == 2 {
                        std::future::pending::<()>().await;
                        unreachable!();
                    }
                    // Mode3 is already resolved when source calls cancel!: that
                    // cancellation is a no-op. A pending returned-receipt race
                    // needs its own separately controlled execution evidence.
                    if mode != 3 {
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
                    packet.wide += 1;
                    packet.label.push_str("|host");
                    results[0] = if mode == 1 {
                        Val::Result(Err(Some(Box::new(Val::String("host-error".into())))))
                    } else {
                        Val::Result(Ok(Some(Box::new(value(&packet)))))
                    };
                    returns.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let canonical = (artifact == "observed").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let ownership = (artifact == "observed").then(|| OwnershipStats::new(instance, &mut store));
        for index in 0..SCOPES {
            // Payload(3), outcome(4) and nested length(7) vary independently.
            let mut input = packet_call(index).input;
            input.signed = index as i64;
            input.points = (0..index % 7).map(|n| u64::MAX - n as u64).collect();
            input.maybe = (index % 3 != 0).then(|| (input.wide, format!("nested{index}𝄞")));
            let mode = (index % 4) as u32;
            *expected.lock().unwrap() = Some((input.clone(), mode));
            let want = match mode {
                0 | 3 => {
                    let mut reply = input.clone();
                    reply.wide += 1;
                    reply.label.push_str("|host");
                    Ok(reply)
                }
                1 => Err("host-error".into()),
                _ => Err("cancelled".into()),
            };
            store.set_fuel(10_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input, mode)).await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, want, "{artifact} retirement{index} mode{mode}");
            assert_eq!(starts.load(Ordering::SeqCst), index + 1);
            assert_eq!(
                drops.load(Ordering::SeqCst),
                index + 1,
                "host operation dropped before task.return"
            );
            store.gc(None).unwrap();
            if let Some(stats) = canonical {
                assert_eq!(
                    drive(stats.call_async(&mut store, ())).unwrap().0,
                    0,
                    "{artifact} canonical memory after retirement{index}"
                );
            }
            if let Some(stats) = &ownership {
                stats.assert_retired(&mut store);
            }
            if (index + 1) % 1000 == 0 {
                println!("retired={artifact} scopes={}", index + 1);
            }
        }
        assert_eq!(
            returns.load(Ordering::SeqCst),
            SCOPES * 3 / 4,
            "all normal/typed-error/immediate operations really returned; pending cancellations did not"
        );
        let mut probe = packet_call(0).input;
        probe.wide = SCOPES as u64;
        store.set_fuel(10_000_000).unwrap();
        let result = drive(store.run_concurrent(async |accessor| {
            run.call_concurrent(accessor, (probe.clone(), 4)).await
        }))
        .unwrap()
        .unwrap()
        .0;
        assert_eq!(
            result,
            Ok(probe),
            "source finally ran exactly once per scope"
        );
        if let Some(stats) = canonical {
            assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
        }
        if let Some(stats) = &ownership {
            stats.assert_retired(&mut store);
        }
    }
}

#[test]
fn simultaneous_data_operations_keep_independent_frames_across_gc_and_both_completion_orders() {
    let source = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defonce initialized 0)
    (def marker (do (def initialized (+ initialized 1)) initialized))
    (defn run [packet order]
      (future
        (if (and (== marker 1) (== initialized 1)) nil (throw "initializer replay"))
        (let [one (host/exchange packet false)
              two (host/exchange (assoc packet :wide (+' (:wide packet) 1)
                                              :label (str (:label packet) "|second")) true)
              second (await two)
              first (await one)]
          (if (= second (suss.result/err "second-error"))
            (suss.result/ok (assoc (suss.result/value first) :label (str (:label (suss.result/value first)) "|both")))
            (throw "typed error changed")))))"#;
    let (original, observed) = data_components(WIT, source, &["packet"], "multi-pending");
    for (artifact, bytes) in [("original", &original), ("observed", &observed)] {
        let component = Component::new(engine(), bytes).unwrap();
        let expected = Arc::new(Mutex::new(None::<(Packet, bool)>));
        let starts = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(Mutex::new(Vec::<bool>::new()));
        let preferred_finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wake = Arc::new(Mutex::new(None::<Waker>));
        let collections = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let (requests, started, completed, preferred_done, wake_other, gc_count) = (
            expected.clone(),
            starts.clone(),
            finished.clone(),
            preferred_finished.clone(),
            wake.clone(),
            collections.clone(),
        );
        linker
            .root()
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let [_, Val::Bool(fail)] = params else {
                    panic!("declared packet/bool arguments")
                };
                let fail = *fail;
                let (mut packet, first_finishes_first) = requests.lock().unwrap().clone().unwrap();
                if fail {
                    packet.wide += 1;
                    packet.label.push_str("|second");
                }
                assert_eq!(params, &[value(&packet), Val::Bool(fail)]);
                let starting = started.fetch_add(1, Ordering::SeqCst) + 1;
                assert!(starting <= 2, "exactly two host operations per call");
                let (started, completed, preferred_done, wake_other, gc_count) = (
                    started.clone(),
                    completed.clone(),
                    preferred_done.clone(),
                    wake_other.clone(),
                    gc_count.clone(),
                );
                Box::pin(async move {
                    let preferred = fail != first_finishes_first;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        if first {
                            first = false;
                            cx.waker().wake_by_ref();
                            return Poll::<()>::Pending;
                        }
                        if started.load(Ordering::SeqCst) != 2
                            || (!preferred && !preferred_done.load(Ordering::SeqCst))
                        {
                            *wake_other.lock().unwrap() = Some(cx.waker().clone());
                            return Poll::Pending;
                        }
                        Poll::Ready(())
                    })
                    .await;
                    // Both operations were created and neither has been projected
                    // into source yet; collect while their continuations are live.
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    gc_count.fetch_add(1, Ordering::SeqCst);
                    if fail {
                        results[0] =
                            Val::Result(Err(Some(Box::new(Val::String("second-error".into())))));
                    } else {
                        packet.wide += 2;
                        packet.label.push_str("|host");
                        results[0] = Val::Result(Ok(Some(Box::new(value(&packet)))));
                    }
                    completed.lock().unwrap().push(fail);
                    if preferred {
                        preferred_done.store(true, Ordering::SeqCst);
                        if let Some(waker) = wake_other.lock().unwrap().take() {
                            waker.wake();
                        }
                    }
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(Packet, bool), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let canonical = (artifact == "observed").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let ownership = (artifact == "observed").then(|| OwnershipStats::new(instance, &mut store));
        for round in 0..6 {
            let input = packet_call(round).input;
            let first_finishes_first = round % 2 == 1;
            *expected.lock().unwrap() = Some((input.clone(), first_finishes_first));
            starts.store(0, Ordering::SeqCst);
            preferred_finished.store(false, Ordering::SeqCst);
            finished.lock().unwrap().clear();
            store.set_fuel(100_000_000).unwrap();
            let actual = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input.clone(), first_finishes_first))
                    .await
            }))
            .unwrap()
            .unwrap()
            .0;
            let mut wanted = input;
            wanted.wide += 2;
            wanted.label.push_str("|host|both");
            assert_eq!(actual, Ok(wanted));
            assert_eq!(
                *finished.lock().unwrap(),
                if first_finishes_first {
                    vec![false, true]
                } else {
                    vec![true, false]
                }
            );
            assert_eq!(starts.load(Ordering::SeqCst), 2);
            assert_eq!(collections.load(Ordering::SeqCst), (round + 1) * 2);
            store.gc(None).unwrap();
            if let Some(stats) = canonical {
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
            }
            if let Some(stats) = &ownership {
                stats.assert_retired(&mut store);
            }
        }
    }
}

#[test]
fn invalid_data_arguments_and_initializer_calls_reject_before_import_frame_allocation() {
    let source = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defonce initialized 0)
    (def marker (do (def initialized (+ initialized 1)) initialized))
    (def startup-guard
      (try
        (host/exchange (suss.wit/->Packet 0 0 "startupλ𝄞" [1] nil) false)
        false
        (catch :default error true)))
    (def trace "")
    (defn rejected? [thunk] (try (thunk) false (catch :default error true)))
    (defn run [packet valid]
      (future
        (def trace "")
        (let [later (rejected? (fn [] (host/exchange
                        (do (def trace (str trace "a")) packet)
                        (do (def trace (str trace "b")) :bad))))
              earlier (rejected? (fn [] (host/exchange
                        (do (def trace (str trace "c")) (assoc packet :wide -1))
                        (do (def trace (str trace "d")) false))))
              arity (rejected? (fn [] (host/exchange packet)))
              nested (rejected? (fn [] (host/exchange
                        (do (def trace (str trace "e")) (assoc packet :maybe (list 0)))
                        (do (def trace (str trace "f")) false))))]
          (if (and startup-guard (== initialized 1) (== marker 1)
                   later earlier arity nested (= trace "abcdef"))
            (if valid (await (host/exchange packet false))
              (suss.result/ok (assoc packet :signed marker :label trace)))
            (throw "argument/startup guard or evaluation order changed")))))"#;
    let (original, observed) = data_components(WIT, source, &["packet"], "guards");
    let counted = async_allocation_attempts::instrument(&observed);
    {
        use sha2::{Digest, Sha256};
        println!(
            "artifact=guards-counted bytes={} sha256={:x}",
            counted.len(),
            Sha256::digest(&counted)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_DATA_ARTIFACT_DIR") {
            std::fs::write(
                std::path::PathBuf::from(path).join("guards-counted.wasm"),
                &counted,
            )
            .unwrap();
        }
    }
    for (artifact, bytes) in [
        ("original", &original),
        ("observed", &observed),
        ("counted", &counted),
    ] {
        let component = Component::new(engine(), bytes).unwrap();
        let expected = Arc::new(Mutex::new(None::<Packet>));
        let calls = Arc::new(AtomicUsize::new(0));
        let (requests, called) = (expected.clone(), calls.clone());
        let mut linker = Linker::new(engine());
        linker
            .root()
            .func_new_concurrent("exchange", move |_, _, params, results| {
                let packet = requests
                    .lock()
                    .unwrap()
                    .clone()
                    .expect("initializer and rejected calls must never reach provider");
                assert_eq!(params, &[value(&packet), Val::Bool(false)]);
                called.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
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
                    results[0] = Val::Result(Ok(Some(Box::new(value(&packet)))));
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(Packet, bool), (Result<Packet, String>,)>(&mut store, "run")
            .unwrap();
        let canonical = (artifact != "original").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        let ownership = (artifact != "original").then(|| OwnershipStats::new(instance, &mut store));
        let attempts = (artifact == "counted").then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "import-allocation-attempts")
                .unwrap()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        if let Some(attempts) = attempts {
            assert_eq!(
                drive(attempts.call_async(&mut store, ())).unwrap().0,
                0,
                "startup guard precedes import-frame allocation"
            );
        }
        for round in 0..6 {
            let input = packet_call(round).input;
            let valid = round % 2 == 1;
            *expected.lock().unwrap() = valid.then(|| input.clone());
            store.set_fuel(100_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input.clone(), valid)).await
            }))
            .unwrap()
            .unwrap()
            .0;
            let mut wanted = input;
            if !valid {
                wanted.signed = 1;
                wanted.label = "abcdef".into();
            }
            assert_eq!(result, Ok(wanted), "{artifact} round{round}");
            let completed = (round + 1) / 2;
            assert_eq!(calls.load(Ordering::SeqCst), completed);
            if let Some(attempts) = attempts {
                assert_eq!(
                    drive(attempts.call_async(&mut store, ())).unwrap().0,
                    completed as u64,
                    "rejected arguments allocate no import frame, even one later freed"
                );
            }
            store.gc(None).unwrap();
            if let Some(stats) = canonical {
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
            }
            if let Some(stats) = &ownership {
                stats.assert_retired(&mut store);
            }
        }
    }
}

const FAULT_SOURCE: &str = r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defn run [packet fail]
      (future
        (try (await (host/exchange packet fail))
          (catch :default error
            (await (host/exchange (assoc packet :label (str (:label packet) "|caught")) false)))
          (finally
            (await (host/exchange (assoc packet :label (str (:label packet) "|finally")) false))))))"#;

#[test]
fn unexpected_data_provider_faults_escape_source_handlers_and_retire_store_without_retry() {
    let source = FAULT_SOURCE;
    let (original, observed) = data_components(WIT, source, &["packet"], "fault-retirement");
    for (artifact, bytes) in [("original", &original), ("observed", &observed)] {
        let component = Component::new(engine(), bytes).unwrap();
        for payload in 0..3 {
            for native_fault in [false, true] {
                let packet = packet_call(payload).input;
                let events = Arc::new(Mutex::new(Vec::<String>::new()));
                struct Operation(String, Arc<Mutex<Vec<String>>>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.1.lock().unwrap().push(format!("drop:{}", self.0));
                    }
                }
                let (expected, trace) = (packet.clone(), events.clone());
                let mut linker = Linker::new(engine());
                linker
                    .root()
                    .func_new_concurrent("exchange", move |_, _, params, results| {
                        let [_, Val::Bool(primary)] = params else {
                            panic!("packet/bool declaration")
                        };
                        let primary = *primary;
                        let label = if primary {
                            "primary"
                        } else {
                            let Val::Record(fields) = &params[0] else {
                                panic!("packet")
                            };
                            let Val::String(label) =
                                &fields.iter().find(|(name, _)| name == "label").unwrap().1
                            else {
                                panic!("string label")
                            };
                            if label.ends_with("|caught") {
                                "caught"
                            } else {
                                assert!(label.ends_with("|finally"));
                                "finally"
                            }
                        };
                        let mut expected = expected.clone();
                        if !primary {
                            expected.label.push_str(&format!("|{label}"));
                        }
                        assert_eq!(params, &[value(&expected), Val::Bool(primary)]);
                        trace.lock().unwrap().push(format!("start:{label}"));
                        let operation = Operation(label.into(), trace.clone());
                        let trace = trace.clone();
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
                            if primary && native_fault {
                                trace.lock().unwrap().push("fault:primary".into());
                                wasmtime::bail!(
                                    "provider-fault-after-start: ownership is uncertain"
                                );
                            }
                            trace.lock().unwrap().push(format!("return:{label}"));
                            results[0] = if primary {
                                Val::Result(Err(Some(Box::new(Val::String("typed-error".into())))))
                            } else {
                                Val::Result(Ok(Some(Box::new(value(&expected)))))
                            };
                            Ok(())
                        })
                    })
                    .unwrap();
                let mut store = Store::new(engine(), ());
                store.set_fuel(100_000_000).unwrap();
                let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
                let run = instance
                    .get_typed_func::<(Packet, bool), (Result<Packet, String>,)>(&mut store, "run")
                    .unwrap();
                let result = drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (packet, true)).await
                }));
                if native_fault {
                    let error = match result {
                        Err(error) => error,
                        Ok(Err(error)) => error,
                        Ok(Ok(value)) => panic!("native fault recovered as {value:?}"),
                    };
                    let primary = format!("{error:#}");
                    // Never enter this failed component again, even to read an
                    // observer or attempt source cleanup. Consume its Store.
                    drop(store);
                    assert!(
                        primary.contains("provider-fault-after-start"),
                        "{artifact} payload{payload}: {primary}"
                    );
                    assert_eq!(
                        *events.lock().unwrap(),
                        ["start:primary", "fault:primary", "drop:primary"],
                        "no source catch/finally/provider replay after an uncertain canonical fault"
                    );
                } else {
                    assert_eq!(result.unwrap().unwrap().0, Err("typed-error".into()));
                    assert_eq!(
                        *events.lock().unwrap(),
                        [
                            "start:primary",
                            "return:primary",
                            "drop:primary",
                            "start:finally",
                            "return:finally",
                            "drop:finally"
                        ],
                        "typed errors remain ordinary values and source finally executes"
                    );
                    store.gc(None).unwrap();
                    if artifact == "observed" {
                        let stats = instance
                            .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                            .unwrap();
                        assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                        OwnershipStats::new(instance, &mut store).assert_retired(&mut store);
                    }
                }
            }
        }
    }
}

#[test]
fn partial_recursive_data_release_vm_trap_consumes_store_without_source_reentry() {
    let (original, observed) =
        data_components(WIT, FAULT_SOURCE, &["packet"], "release-interruption");
    let (faulted, release_function) =
        async_allocation_attempts::trap_after_returned_data_free(&observed);
    use sha2::{Digest, Sha256};
    println!(
        "artifact=release-interruption-faulted bytes={} sha256={:x}",
        faulted.len(),
        Sha256::digest(&faulted)
    );
    if let Some(path) = std::env::var_os("SUSS_ASYNC_DATA_ARTIFACT_DIR") {
        std::fs::write(
            std::path::PathBuf::from(path).join("release-interruption-faulted.wasm"),
            &faulted,
        )
        .unwrap();
    }
    for (artifact, bytes) in [
        ("original", &original),
        ("observed", &observed),
        ("faulted", &faulted),
    ] {
        let component = Component::new(engine(), bytes).unwrap();
        for payload in 0..3 {
            let packet = packet_call(payload).input;
            let events = Arc::new(Mutex::new(Vec::<(&str, bool)>::new()));
            struct Operation(bool, Arc<Mutex<Vec<(&'static str, bool)>>>);
            impl Drop for Operation {
                fn drop(&mut self) {
                    self.1.lock().unwrap().push(("drop", self.0));
                }
            }
            let mut linker = Linker::new(engine());
            let expected = packet.clone();
            let trace = events.clone();
            linker
                .root()
                .func_new_concurrent("exchange", move |_, _, params, results| {
                    let [_, Val::Bool(primary)] = params else {
                        panic!("packet and operation marker")
                    };
                    let primary = *primary;
                    let mut reply = expected.clone();
                    if !primary {
                        reply.label.push_str("|finally");
                    }
                    assert_eq!(params, &[value(&reply), Val::Bool(primary)]);
                    reply.label.push_str("|returned");
                    trace.lock().unwrap().push(("start", primary));
                    let operation = Operation(primary, trace.clone());
                    let trace = trace.clone();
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
                        results[0] = Val::Result(Ok(Some(Box::new(value(&reply)))));
                        trace.lock().unwrap().push(("returned", primary));
                        Ok(())
                    })
                })
                .unwrap();
            let mut store = Store::new(engine(), ());
            store.set_fuel(100_000_000).unwrap();
            let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
            let run = instance
                .get_typed_func::<(Packet, bool), (Result<Packet, String>,)>(&mut store, "run")
                .unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (packet.clone(), true)).await
            }));
            if artifact == "faulted" {
                let error = match result {
                    Err(error) => error,
                    Ok(Err(error)) => error,
                    Ok(Ok(value)) => panic!("partial release fault recovered as {value:?}"),
                };
                assert_eq!(
                    error.downcast_ref::<wasmtime::Trap>(),
                    Some(&wasmtime::Trap::UnreachableCodeReached)
                );
                let backtrace = error
                    .downcast_ref::<wasmtime::WasmBacktrace>()
                    .expect("real VM fault has a Wasm frame");
                let frame = &backtrace.frames()[0];
                assert_eq!(frame.func_index(), release_function);
                assert!(
                    frame
                        .module()
                        .exports()
                        .any(|export| export.name() == "allocate-arguments"),
                    "trap is in the actual generated data codec"
                );
                // Metadata inspection above executes no Wasm. No observer,
                // cleanup, retry or recovery enters the failed component.
                drop(store);
                assert_eq!(
                    *events.lock().unwrap(),
                    [("start", true), ("returned", true), ("drop", true)],
                    "native data returned; no source catch/finally or operation replay after partial retirement"
                );
            } else {
                let mut wanted = packet;
                wanted.label.push_str("|returned");
                assert_eq!(result.unwrap().unwrap().0, Ok(wanted));
                assert_eq!(
                    *events.lock().unwrap(),
                    [
                        ("start", true),
                        ("returned", true),
                        ("drop", true),
                        ("start", false),
                        ("returned", false),
                        ("drop", false)
                    ]
                );
                store.gc(None).unwrap();
                if artifact == "observed" {
                    let stats = instance
                        .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                        .unwrap();
                    assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                    OwnershipStats::new(instance, &mut store).assert_retired(&mut store);
                }
            }
        }
    }
}
