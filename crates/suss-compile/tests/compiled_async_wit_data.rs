//! Actual pending canonical data calls through public source-file compilation.
#![cfg(not(target_family = "wasm"))]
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
    Config, Engine, Store,
    component::{Component, Linker, Val},
};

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
      (if (= (nth result 0) :ok)
        (let [reply (nth result 1)]
          [:ok (assoc reply :label (str (:label reply) "|source")
                            :points (conj (:points reply) 9007199254740993))])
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
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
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
    let observed = canonical_stats::instrument(&original);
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
                    let payload = exception.field(&mut store, 0).unwrap();
                    if let Some(value) = payload.anyref().flatten() {
                        if let Ok(Some(object)) = value.as_struct(&store) {
                            let fields = object.fields(&mut store).unwrap().collect::<Vec<_>>();
                            for field in &fields {
                                if let Some(value) = field.anyref().flatten() {
                                    if let Ok(Some(array)) = value.as_array(&store) {
                                        let values =
                                            array.elems(&mut store).unwrap().collect::<Vec<_>>();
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
          (if (= (nth result 0) :ok)
            (let [returned (nth result 1) reply (:head returned)]
              [:ok (assoc returned :head
                (assoc reply :label (str (:label reply) "|source")
                             :points (conj (:points reply) 9007199254740993)))])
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
