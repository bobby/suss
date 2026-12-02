//! Execute selected asynchronous interface instances through public file AOT.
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
    AsContextMut, Config, Engine, Store,
    component::{Component, Linker, Val},
};
#[path = "support/async_ownership_stats.rs"]
mod async_ownership_stats;
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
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
            .wasm_component_model_implements(true)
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
// Structural schema exports carry declared value identities. Runtime exports
// must be exactly the selected callable/instance plus the explicit test observers.
fn assert_public_exports(
    component: &Component,
    name: &str,
    members: Option<&[&str]>,
    observed: bool,
    schema_names: &[&str],
) {
    use wasmtime::component::types::ComponentItem;
    let ty = component.component_type();
    let mut runtime = Vec::new();
    for (export, item) in ty.exports(engine()) {
        if matches!(item.ty, ComponentItem::Type(_)) {
            assert!(
                schema_names.contains(&export),
                "undeclared schema export {export}"
            );
        } else {
            runtime.push(export.to_owned());
        }
    }
    runtime.sort();
    let mut wanted = vec![name.to_owned()];
    if observed {
        wanted.extend(
            [
                "canonical-stats",
                "async-ownership-stats",
                "async-retirement-stats",
            ]
            .map(str::to_owned),
        );
    }
    wanted.sort();
    assert_eq!(runtime, wanted, "exact selected Runtime exports");
    match (
        members,
        ty.exports(engine())
            .find(|(export, _)| *export == name)
            .unwrap()
            .1
            .ty,
    ) {
        (None, ComponentItem::ComponentFunc(_)) => (),
        (Some(wanted), ComponentItem::ComponentInstance(instance)) => {
            let mut actual = instance
                .exports(engine())
                .map(|(name, _)| name.to_owned())
                .collect::<Vec<_>>();
            actual.sort();
            let mut wanted = wanted
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>();
            wanted.sort();
            assert_eq!(
                actual, wanted,
                "exact selected interface types and functions"
            );
        }
        _ => panic!("wrong selected export kind"),
    }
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

const DATA: &str = "record packet { wide:u64, signed:s64, label:string, points:list<u64>, maybe:option<tuple<u64,string>> }";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0)
(def marker (do (set! initialized (+ initialized 1)) initialized))
(defn run [packet mode]
 (future
  (if (and (== initialized 1) (== marker 1)) nil (throw "initializer replay"))
  (let [request (assoc packet :wide (+' (:wide packet) 1) :label (str (:label packet) "|source"))
        completion (host/exchange request mode)]
    (if (== mode 2) (suss.async/cancel! completion) nil)
    (try
      (let [reply (await completion)]
        (if (= (nth reply 0) :ok)
          [:ok (assoc (nth reply 1) :points (conj (:points (nth reply 1)) 9007199254740993))]
          reply))
      (catch :default error [:err "cancelled"])))))"#;

fn fixture(import_interface: bool, export_interface: bool, canonical: bool, label: &str) {
    let import = if canonical {
        "import operations;"
    } else if import_interface {
        "import wire: operations;"
    } else {
        "use data.{packet}; import exchange: async func(value:packet, mode:u32)->result<packet,string>;"
    };
    let export = if canonical {
        "export public;"
    } else if export_interface {
        "export service: public;"
    } else {
        "use data.{packet as output-packet}; export run: async func(value:output-packet, mode:u32)->result<output-packet,string>;"
    };
    let wit = format!(
        "package test:async-interfaces@1.0.0; interface data {{ {DATA} }} interface operations {{ use data.{{packet}}; exchange: async func(value:packet, mode:u32)->result<packet,string>; }} interface public {{ use data.{{packet}}; run: async func(value:packet, mode:u32)->result<packet,string>; }} world api {{ {import} {export} }}"
    );
    let import_name = if canonical {
        "test:async-interfaces/operations@1.0.0"
    } else {
        "wire"
    };
    let export_name = if canonical {
        "test:async-interfaces/public@1.0.0"
    } else {
        "service"
    };
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit_file = temp.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit_file, wit).unwrap();
    let options = AotOptions {
        exports: vec![(
            if export_interface {
                format!("{export_name}#run")
            } else {
                "run".into()
            },
            Symbol::namespaced("app", "run"),
        )],
        async_imports: vec![AsyncImportMapping {
            wit_name: if import_interface {
                format!("{import_name}#exchange")
            } else {
                "exchange".into()
            },
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    let original =
        compile_file_with_options(&source, &wit_file, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("{label}-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let component_type = component.component_type();
        if import_interface {
            let metadata = component_type
                .imports(engine())
                .find(|(name, _)| *name == import_name)
                .unwrap()
                .1;
            assert_eq!(
                metadata.implements,
                (!canonical).then_some("test:async-interfaces/operations@1.0.0")
            );
        }
        if export_interface {
            let metadata = component_type
                .exports(engine())
                .find(|(name, _)| *name == export_name)
                .unwrap()
                .1;
            assert_eq!(
                metadata.implements,
                (!canonical).then_some("test:async-interfaces/public@1.0.0")
            );
        }
        let mut imports = component_type
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        let mut wanted = vec![
            "test:async-interfaces/data@1.0.0",
            if import_interface {
                import_name
            } else {
                "exchange"
            },
        ];
        wanted.sort();
        assert_eq!(imports, wanted);
        assert_public_exports(
            &component,
            if export_interface { export_name } else { "run" },
            export_interface.then_some(["packet", "run"].as_slice()),
            kind == "observed",
            if export_interface {
                &[]
            } else {
                &["output-packet"]
            },
        );
        let starts = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let returns = Arc::new(AtomicUsize::new(0));
        let collections = Arc::new(AtomicUsize::new(0));
        let expected = Arc::new(Mutex::new(None::<(Packet, u32)>));
        let mut linker = Linker::new(engine());
        linker.instance("test:async-interfaces/data@1.0.0").unwrap();
        let mut provider = if import_interface {
            linker.instance(import_name).unwrap()
        } else {
            linker.root()
        };
        let (host_expected, host_starts, host_drops, host_returns, host_collections) = (
            expected.clone(),
            starts.clone(),
            drops.clone(),
            returns.clone(),
            collections.clone(),
        );
        provider
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let (mut request, mode) = host_expected.lock().unwrap().clone().unwrap();
                request.wide += 1;
                request.label.push_str("|source");
                assert_eq!(params, &[value(&request), Val::U32(mode)]);
                host_starts.fetch_add(1, Ordering::SeqCst);
                struct Operation(Arc<AtomicUsize>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.0.fetch_add(1, Ordering::SeqCst);
                    }
                }
                let operation = Operation(host_drops.clone());
                let returned = host_returns.clone();
                let collections = host_collections.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if mode == 2 {
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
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
                        accessor
                            .with(|mut access| access.as_context_mut().gc(None))
                            .unwrap();
                        collections.fetch_add(1, Ordering::SeqCst);
                    }
                    request.label.push_str("|host");
                    results[0] = if mode == 1 {
                        Val::Result(Err(Some(Box::new(Val::String("typed-𝄞".into())))))
                    } else {
                        Val::Result(Ok(Some(Box::new(value(&request)))))
                    };
                    returned.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = if export_interface {
            let (_, interface) = instance.get_export(&mut store, None, export_name).unwrap();
            let (_, function) = instance
                .get_export(&mut store, Some(&interface), "run")
                .unwrap();
            instance
                .get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, function)
                .unwrap()
        } else {
            instance
                .get_typed_func::<(Packet, u32), (Result<Packet, String>,)>(&mut store, "run")
                .unwrap()
        };
        for i in 0..12 {
            let mode = (i % 4) as u32;
            let packet = Packet {
                wide: [9007199254740993, u64::MAX - 1, 1][i % 3],
                signed: [i64::MIN, i64::MAX, -9007199254740993][i % 3],
                label: format!("payload{i}𝄞"),
                points: (0..i % 5).map(|n| u64::MAX - n as u64).collect(),
                maybe: (i % 3 != 0).then(|| (u64::MAX, format!("nested{i}λ"))),
            };
            *expected.lock().unwrap() = Some((packet.clone(), mode));
            let mut want = packet.clone();
            want.wide += 1;
            want.label.push_str("|source|host");
            want.points.push(9007199254740993);
            let want = match mode {
                1 => Err("typed-𝄞".into()),
                2 => Err("cancelled".into()),
                _ => Ok(want),
            };
            store.set_fuel(10_000_000).unwrap();
            assert_eq!(
                drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (packet.clone(), mode)).await
                }))
                .unwrap()
                .unwrap()
                .0,
                want
            );
            assert_eq!(starts.load(Ordering::SeqCst), i + 1);
            assert_eq!(drops.load(Ordering::SeqCst), i + 1);
            store.gc(None).unwrap();
            if kind == "observed" {
                let stats = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    64u64 << 32
                );
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(returns.load(Ordering::SeqCst), 9);
        assert_eq!(collections.load(Ordering::SeqCst), 6);
    }
}
#[test]
fn named_async_import_interface_and_world_export() {
    fixture(true, false, false, "interface-import");
}
#[test]
fn async_world_import_and_named_export_interface() {
    fixture(false, true, false, "interface-export");
}
#[test]
fn named_async_import_and_export_interfaces_with_data_dependencies() {
    fixture(true, true, false, "interface-both");
}

#[test]
fn canonical_async_import_and_export_interface_paths() {
    fixture(true, true, true, "interface-canonical");
}

#[test]
fn async_interfaces_keep_zero_argument_void_import_and_distinct_export_signature() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&wit, "package test:async-interface-signatures@1.0.0; interface operations { tick: async func(); } interface public { run: async func(value:string)->string; } world api { import operations; export public; }").unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defonce initialized 0)
    (def marker (do (set! initialized (+ initialized 1)) initialized))
    (defn run [value]
      (future
        (if (and (== marker 1) (== initialized 1)) nil (throw "initializer replay"))
        (if (nil? (await (host/tick))) (str value "|done") (throw "void result changed"))))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![(
            "test:async-interface-signatures/public@1.0.0#run".into(),
            Symbol::namespaced("app", "run"),
        )],
        async_imports: vec![AsyncImportMapping {
            wit_name: "test:async-interface-signatures/operations@1.0.0#tick".into(),
            source: Symbol::namespaced("host", "tick"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("interface-signatures-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        assert_public_exports(
            &component,
            "test:async-interface-signatures/public@1.0.0",
            Some(["run"].as_slice()),
            kind == "observed",
            &[],
        );
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["test:async-interface-signatures/operations@1.0.0"]
        );
        let immediate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let drops = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(AtomicUsize::new(0));
        let collections = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let (host_immediate, host_drops, host_starts, host_gc) = (
            immediate.clone(),
            drops.clone(),
            starts.clone(),
            collections.clone(),
        );
        linker
            .instance("test:async-interface-signatures/operations@1.0.0")
            .unwrap()
            .func_new_concurrent("tick", move |accessor, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                host_starts.fetch_add(1, Ordering::SeqCst);
                struct Operation(Arc<AtomicUsize>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.0.fetch_add(1, Ordering::SeqCst);
                    }
                }
                let operation = Operation(host_drops.clone());
                let immediate = host_immediate.load(Ordering::SeqCst);
                let gc = host_gc.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if !immediate {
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
                        gc.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let (_, public) = instance
            .get_export(
                &mut store,
                None,
                "test:async-interface-signatures/public@1.0.0",
            )
            .unwrap();
        let (_, index) = instance
            .get_export(&mut store, Some(&public), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(String,), (String,)>(&mut store, index)
            .unwrap();
        for (index, input) in ["", "λ\0𝄞", "a second exact value"]
            .into_iter()
            .flat_map(|input| [input, input])
            .enumerate()
        {
            immediate.store(index % 2 == 1, Ordering::SeqCst);
            store.set_fuel(10_000_000).unwrap();
            let result = drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, (input.to_owned(),)).await
            }))
            .unwrap()
            .unwrap()
            .0;
            assert_eq!(result, format!("{input}|done"));
            assert_eq!(starts.load(Ordering::SeqCst), index + 1);
            assert_eq!(drops.load(Ordering::SeqCst), index + 1);
            store.gc(None).unwrap();
            if kind == "observed" {
                let stats = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    64u64 << 32
                );
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(collections.load(Ordering::SeqCst), 3);
    }
}

const GUARD_WIT: &str = "package test:async-interface-guards; interface operations { step: async func() -> u32; } interface public { run: async func() -> u32; } world api { import wire: operations; export service: public; }";
const GUARD_SOURCE: &str = "(ns app) (defmacro explode [] (throw \"macro-must-not-run\")) (explode) (defn run [] (suss.async/future* 1))";

fn rejected_interface_source(
    wit_text: &str,
    import_path: &str,
    export_path: &str,
    source_var: &str,
    owned_namespace: bool,
    source_text: &str,
) -> String {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, wit_text).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    resolve.select_world(&[package], Some("api")).unwrap();
    if owned_namespace {
        std::fs::write(
            directory.path().join("host.sus"),
            "(ns host) (def step (fn [] 1))",
        )
        .unwrap();
    }
    let options = AotOptions {
        exports: vec![(export_path.into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: import_path.into(),
            source: Symbol::parse(source_var),
        }],
        ..Default::default()
    };
    compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[directory.path().to_owned()],
        &options,
    )
    .unwrap_err()
}

#[test]
fn interface_authority_checks_schema_and_mappings_before_source_macros() {
    // Positive control: with valid selection, the same throwing Macro executes.
    let error = rejected_interface_source(
        GUARD_WIT,
        "wire#step",
        "service#run",
        "host/step",
        false,
        GUARD_SOURCE,
    );
    assert!(error.contains("Compiled macro expansion failed"), "{error}");
    let borrowed = GUARD_WIT.replace("interface operations {", "interface operations { resource item;")
        .replace("step: async func()", "step: async func(value: borrow<item>)");
    let witness = rejected_interface_source(&borrowed, "wire#step", "service#run", "host/step", false, GUARD_SOURCE);
    assert!(witness.contains("Compiled macro expansion failed"),
        "selected borrowed interface import must reach the Macro witness: {witness}");
    println!("interface-authority borrowed-import-positive-Macro-witness=true runtime-execution=false");
    let contexts = GUARD_WIT.replace("interface public {", "interface public {type unused = error-context;");
    let witness = rejected_interface_source(&contexts, "wire#step", "service#run", "host/step", false, GUARD_SOURCE);
    assert!(witness.contains("Compiled macro expansion failed"),
        "supported unused error-context declaration must reach Macro: {witness}");
    println!("interface-authority unused-error-context-positive-Macro-witness=true runtime-execution=false");
    for (label, wit, import, export, source, owned, expected) in [
        (
            "unqualified import path",
            GUARD_WIT.to_owned(),
            "step",
            "service#run",
            "host/step",
            false,
            "import mapping does not name the selected callable path",
        ),
        (
            "absent member",
            GUARD_WIT.to_owned(),
            "wire#missing",
            "service#run",
            "host/step",
            false,
            "import mapping does not name the selected callable path",
        ),
        (
            "unqualified export path",
            GUARD_WIT.to_owned(),
            "wire#step",
            "run",
            "host/step",
            false,
            "export mapping does not name the selected callable path",
        ),
        (
            "unmapped import",
            GUARD_WIT.replace(
                "step: async func() -> u32;",
                "step: async func() -> u32; extra: async func();",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "every selected callable path exactly once",
        ),
        (
            "unmapped export",
            GUARD_WIT.replace(
                "run: async func() -> u32;",
                "run: async func() -> u32; extra: async func();",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "export mappings must name every selected callable exactly once",
        ),
        (
            "unmapped selected provider alias",
            GUARD_WIT.replace(
                "import wire: operations;",
                "import wire: operations; import other: operations;",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "every selected callable path exactly once",
        ),
        (
            "unused future",
            GUARD_WIT.replace(
                "interface operations {",
                "interface operations { type unused = future<string>;",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "Portable AOT future boundary adapters remain unimplemented",
        ),
        (
            "unused stream",
            GUARD_WIT.replace(
                "interface public {",
                "interface public { type unused = stream<string>;",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "Portable AOT stream boundary adapters remain unimplemented",
        ),
        (
            "unused future of error context",
            GUARD_WIT.replace(
                "interface public {",
                "interface public { type unused = future<error-context>;",
            ),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "Portable AOT future boundary adapters remain unimplemented",
        ),
        (
            "synchronous function",
            GUARD_WIT.replace("step: async func()", "step: func()"),
            "wire#step",
            "service#run",
            "host/step",
            false,
            "requires an asynchronous freestanding function",
        ),
        (
            "Suss core",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "suss.core/step",
            false,
            "outside core imports",
        ),
        (
            "CLJS core",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "cljs.core/step",
            false,
            "outside core imports",
        ),
        (
            "Clojure core",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "clojure.core/step",
            false,
            "outside core imports",
        ),
        (
            "unqualified source",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "step",
            false,
            "namespace-qualified",
        ),
        (
            "same source var",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "app/run",
            false,
            "distinct qualified source vars",
        ),
        (
            "source-owned provider",
            GUARD_WIT.to_owned(),
            "wire#step",
            "service#run",
            "host/step",
            true,
            "owned by a source module",
        ),
    ] {
        let error = rejected_interface_source(&wit, import, export, source, owned, GUARD_SOURCE);
        assert!(
            error.contains(expected),
            "{label}: expected {expected}: {error}"
        );
        assert!(
            !error.contains("Compiled macro expansion failed"),
            "{label}: user Macro ran: {error}"
        );
        println!("rejected valid selected WIT {label}: {error}");
    }
}

#[test]
fn interface_authority_keeps_runtime_phase_out_of_macro_expansion() {
    let error = rejected_interface_source(
        GUARD_WIT,
        "wire#step",
        "service#run",
        "host/step",
        false,
        "(ns app) (defmacro bad [] (host/step)) (bad) (defn run [] (suss.async/future* 1))",
    );
    assert!(
        error.contains("Macro") && error.contains("host/step"),
        "{error}"
    );
}

#[test]
fn interface_authority_rejects_source_overwrite() {
    let error = rejected_interface_source(
        GUARD_WIT,
        "wire#step",
        "service#run",
        "host/step",
        false,
        "(ns host) (def step (fn [] 1)) (ns app) (defn run [] (suss.async/future* 1))",
    );
    assert!(
        error.contains("import cell must not have a source definition"),
        "{error}"
    );
}

#[test]
fn named_async_interface_variant_preserves_cases_and_exact_nested_data() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&wit, "package test:async-variants@1.0.0; interface data { variant message { empty, payload(tuple<u64,string>) } } interface operations { use data.{message}; exchange: async func(value:message)->message; } interface public { use data.{message}; run: async func(value:message)->message; } world api { import wire: operations; export service: public; }").unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defn run [value]
      (future
        (let [reply (await (host/exchange value))]
          (if (= (nth reply 0) :payload)
            [:payload [(nth (nth reply 1) 0) (str (nth (nth reply 1) 1) "|source")]]
            reply))))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![("service#run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "wire#exchange".into(),
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    fn decorate(value: &mut Val, suffix: &str) {
        if let Val::Variant(tag, Some(payload)) = value {
            assert_eq!(tag, "payload");
            let Val::Tuple(fields) = payload.as_mut() else {
                panic!("native tuple")
            };
            let Val::String(label) = &mut fields[1] else {
                panic!("native label")
            };
            label.push_str(suffix);
        }
    }
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("interface-variant-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        assert_public_exports(
            &component,
            "service",
            Some(["message", "run"].as_slice()),
            kind == "observed",
            &[],
        );
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(imports, ["test:async-variants/data@1.0.0", "wire"]);
        let expected = Arc::new(Mutex::new(None::<(Val, bool)>));
        let drops = Arc::new(AtomicUsize::new(0));
        let collections = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        linker.instance("test:async-variants/data@1.0.0").unwrap();
        let (host_expected, host_drops, host_collections) =
            (expected.clone(), drops.clone(), collections.clone());
        linker
            .instance("wire")
            .unwrap()
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let (mut reply, pending) = host_expected.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[reply.clone()]);
                decorate(&mut reply, "|host");
                struct Operation(Arc<AtomicUsize>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.0.fetch_add(1, Ordering::SeqCst);
                    }
                }
                let operation = Operation(host_drops.clone());
                let collections = host_collections.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if pending {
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
                        collections.fetch_add(1, Ordering::SeqCst);
                    }
                    results[0] = reply;
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let (_, public) = instance.get_export(&mut store, None, "service").unwrap();
        let (_, index) = instance
            .get_export(&mut store, Some(&public), "run")
            .unwrap();
        let run = instance.get_func(&mut store, index).unwrap();
        let values = [
            Val::Variant("empty".into(), None),
            Val::Variant(
                "payload".into(),
                Some(Box::new(Val::Tuple(vec![
                    Val::U64(u64::MAX),
                    Val::String("λ\0𝄞".into()),
                ]))),
            ),
            Val::Variant(
                "payload".into(),
                Some(Box::new(Val::Tuple(vec![
                    Val::U64(9007199254740993),
                    Val::String("second".into()),
                ]))),
            ),
        ];
        for (index, input) in values
            .into_iter()
            .flat_map(|value| [value.clone(), value])
            .enumerate()
        {
            *expected.lock().unwrap() = Some((input.clone(), index % 2 == 0));
            let mut want = input.clone();
            decorate(&mut want, "|host|source");
            let arguments = [input];
            let mut output = [Val::Bool(false)];
            store.set_fuel(10_000_000).unwrap();
            drive(store.run_concurrent(async |accessor| {
                run.call_concurrent(accessor, &arguments, &mut output).await
            }))
            .unwrap()
            .unwrap();
            assert_eq!(output, [want]);
            assert_eq!(drops.load(Ordering::SeqCst), index + 1);
            store.gc(None).unwrap();
            if kind == "observed" {
                let stats = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    64u64 << 32
                );
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(collections.load(Ordering::SeqCst), 3);
    }
}

fn external_ids(import_interface: bool, export_interface: bool, label: &str) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    let import = if import_interface {
        r#"@external-id("urn:suss:async:host:interface") import wire: interface { @external-id("urn:suss:async:host:exchange") exchange: async func(value:string)->string; }"#
    } else {
        r#"@external-id("urn:suss:async:host:exchange") import exchange: async func(value:string)->string;"#
    };
    let export = if export_interface {
        r#"@external-id("urn:suss:async:guest:interface") export service: interface { @external-id("urn:suss:async:guest:run") run: async func(value:string)->string; }"#
    } else {
        r#"@external-id("urn:suss:async:guest:run") export run: async func(value:string)->string;"#
    };
    std::fs::write(
        &wit,
        format!("package test:async-external-ids; world api {{ {import} {export} }}"),
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
    (defn run [value] (future (str (await (host/exchange value)) "|source")))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![(
            if export_interface {
                "service#run"
            } else {
                "run"
            }
            .into(),
            Symbol::namespaced("app", "run"),
        )],
        async_imports: vec![AsyncImportMapping {
            wit_name: if import_interface {
                "wire#exchange"
            } else {
                "exchange"
            }
            .into(),
            source: Symbol::namespaced("host", "exchange"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("{label}-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        assert_public_exports(
            &component,
            if export_interface { "service" } else { "run" },
            export_interface.then_some(["run"].as_slice()),
            kind == "observed",
            &[],
        );
        let component_type = component.component_type();
        let imported = component_type.imports(engine()).collect::<Vec<_>>();
        assert_eq!(imported.len(), 1);
        assert_eq!(
            imported[0].0,
            if import_interface { "wire" } else { "exchange" }
        );
        assert_eq!(
            imported[0].1.external_id,
            Some(if import_interface {
                "urn:suss:async:host:interface"
            } else {
                "urn:suss:async:host:exchange"
            })
        );
        if import_interface {
            let wasmtime::component::types::ComponentItem::ComponentInstance(provider) =
                &imported[0].1.ty
            else {
                panic!("actual imported interface")
            };
            let ids = provider
                .exports(engine())
                .map(|(name, item)| (name.to_owned(), item.external_id.map(str::to_owned)))
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                [(
                    "exchange".into(),
                    Some("urn:suss:async:host:exchange".into())
                )]
            );
        }
        let exported = component_type
            .exports(engine())
            .find(|(name, _)| *name == if export_interface { "service" } else { "run" })
            .unwrap()
            .1;
        assert_eq!(
            exported.external_id,
            Some(if export_interface {
                "urn:suss:async:guest:interface"
            } else {
                "urn:suss:async:guest:run"
            })
        );
        if export_interface {
            let wasmtime::component::types::ComponentItem::ComponentInstance(public) = exported.ty
            else {
                panic!("actual exported interface")
            };
            let ids = public
                .exports(engine())
                .map(|(name, item)| (name.to_owned(), item.external_id.map(str::to_owned)))
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                [("run".into(), Some("urn:suss:async:guest:run".into()))]
            );
        }
        let expected = Arc::new(Mutex::new(None::<(String, bool)>));
        let drops = Arc::new(AtomicUsize::new(0));
        let collections = Arc::new(AtomicUsize::new(0));
        let mut linker = Linker::new(engine());
        let mut provider = if import_interface {
            linker.instance("wire").unwrap()
        } else {
            linker.root()
        };
        let (host_expected, host_drops, host_gc) =
            (expected.clone(), drops.clone(), collections.clone());
        provider
            .func_new_concurrent("exchange", move |accessor, _, params, results| {
                let (input, pending) = host_expected.lock().unwrap().clone().unwrap();
                assert_eq!(params, &[Val::String(input.clone())]);
                struct Operation(Arc<AtomicUsize>);
                impl Drop for Operation {
                    fn drop(&mut self) {
                        self.0.fetch_add(1, Ordering::SeqCst);
                    }
                }
                let operation = Operation(host_drops.clone());
                let gc = host_gc.clone();
                Box::pin(async move {
                    let _operation = operation;
                    if pending {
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
                        gc.fetch_add(1, Ordering::SeqCst);
                    }
                    results[0] = Val::String(format!("{input}|host"));
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run = if export_interface {
            let (_, public) = instance.get_export(&mut store, None, "service").unwrap();
            let (_, member) = instance
                .get_export(&mut store, Some(&public), "run")
                .unwrap();
            instance
                .get_typed_func::<(String,), (String,)>(&mut store, member)
                .unwrap()
        } else {
            instance
                .get_typed_func::<(String,), (String,)>(&mut store, "run")
                .unwrap()
        };
        for (index, input) in ["", "λ\0𝄞", "different payload"]
            .into_iter()
            .flat_map(|value| [value, value])
            .enumerate()
        {
            *expected.lock().unwrap() = Some((input.into(), index % 2 == 0));
            store.set_fuel(10_000_000).unwrap();
            assert_eq!(
                drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (input.to_owned(),)).await
                }))
                .unwrap()
                .unwrap()
                .0,
                format!("{input}|host|source")
            );
            assert_eq!(drops.load(Ordering::SeqCst), index + 1);
            store.gc(None).unwrap();
            if kind == "observed" {
                let stats = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                    .unwrap();
                assert_eq!(drive(stats.call_async(&mut store, ())).unwrap().0, 0);
                let roots = instance
                    .get_typed_func::<(), (u64,)>(&mut store, "async-ownership-stats")
                    .unwrap();
                assert_eq!(
                    drive(roots.call_async(&mut store, ())).unwrap().0,
                    64u64 << 32
                );
                let driver = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(driver.call_async(&mut store, ())).unwrap().0, 0);
            }
        }
        assert_eq!(collections.load(Ordering::SeqCst), 3);
    }
}
#[test]
fn async_external_ids_on_both_interfaces_and_members() {
    external_ids(true, true, "external-both");
}
#[test]
fn async_external_ids_on_world_import_and_interface_export() {
    external_ids(false, true, "external-world-import");
}
#[test]
fn async_external_ids_on_interface_import_and_world_export() {
    external_ids(true, false, "external-world-export");
}
#[test]
fn async_external_ids_on_world_import_and_export() {
    external_ids(false, false, "external-world-both");
}

#[test]
fn binding_initialization_rejects_root_replacement_through_direct_and_indirect_writes() {
    let mut violations = Vec::new();
    for (label, declarations, write) in [
        ("set", "", "(set! host/step (fn [] (future 41)))"),
        (
            "function",
            "(defn replace-host [] (set! host/step (fn [] (future 41))))",
            "(replace-host)",
        ),
        (
            "alter-var-root",
            "",
            "(alter-var-root #'host/step (fn [_] (fn [] (future 41))))",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("app.sus");
        let wit = directory.path().join("api.wit");
        std::fs::write(&wit, GUARD_WIT.replace("run: async func() -> u32;", "run: async func() -> tuple<u32,string>;" )).unwrap();
        std::fs::write(&source, format!(r#"(ns host)
          (ns app (:require [host] [suss.async])
          (:require-macros [suss.async :refer [future await]]))
          {declarations}
          (def guarded-message (try (do {write} "setter returned")
            (catch :default error (ex-message error))))
          (def guarded (= guarded-message "Mapped host import cannot be replaced during initialization"))
          (defn run [] (future (let [result (await (host/step))] [(if guarded result (+ result 1000)) guarded-message])))"#)).unwrap();
        let options = AotOptions {
            exports: vec![("service#run".into(), Symbol::namespaced("app", "run"))],
            async_imports: vec![AsyncImportMapping {
                wit_name: "wire#step".into(),
                source: Symbol::namespaced("host", "step"),
            }],
            ..Default::default()
        };
        let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
        use sha2::{Digest, Sha256};
        let name = format!("initializer-binding-{label}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let invoked = calls.clone();
        let mut linker = Linker::new(engine());
        linker
            .instance("wire")
            .unwrap()
            .func_new_concurrent("step", move |_, _, params, results| {
                assert!(params.is_empty());
                invoked.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    results[0] = Val::U32(7);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let (_, public) = instance.get_export(&mut store, None, "service").unwrap();
        let (_, function) = instance
            .get_export(&mut store, Some(&public), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(), ((u32, String),)>(&mut store, function)
            .unwrap();
        let (result, diagnostic) =
            drive(store.run_concurrent(async |accessor| run.call_concurrent(accessor, ()).await))
                .unwrap()
                .unwrap()
                .0;
        let calls = calls.load(Ordering::SeqCst);
        println!("initializer={label} result={result} native_provider_calls={calls} diagnostic={diagnostic:?}");
        if result != 7 || calls != 1 {
            violations.push((label, result, calls, diagnostic));
        }
    }
    assert!(
        violations.is_empty(),
        "initializer write did not report expected authority guard: {violations:?}"
    );
}

#[test]
fn binding_initialization_rejects_literal_definition_before_later_user_macros() {
    let error = rejected_interface_source(
        GUARD_WIT,
        "wire#step",
        "service#run",
        "host/step",
        false,
        "(ns host) (def step (fn [] (suss.async/future* 1))) (ns app) (defmacro explode [] (throw \"macro-must-not-run\")) (explode) (defn run [] (suss.async/future* 1))",
    );
    assert!(
        error.contains("import cell must not have a source definition"),
        "{error}"
    );
    assert!(
        !error.contains("Compiled macro expansion failed"),
        "premature Macro effects: {error}"
    );
}

#[test]
fn binding_initialization_releases_seal_for_ordinary_invocation_rebinding() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(
        &wit,
        GUARD_WIT.replace(
            "run: async func() -> u32;",
            "run: async func(mode:u32) -> u32;",
        ),
    )
    .unwrap();
    std::fs::write(
        &source,
        r#"(ns host)
      (ns app (:require [host] [suss.async])
      (:require-macros [suss.async :refer [future await]]))
      (def counter 0)
      (def marker (do (set! counter 1) counter))
      (def saved host/step)
      (defn run [mode]
        (future
          (if (== marker 1) nil (throw "ordinary initializer assignment blocked"))
          (if (== mode 1)
            (with-redefs [host/step (fn [] (future 41))] (await (host/step)))
            (if (== mode 2)
              (do (set! host/step (fn [] (future 43))) (await (host/step)))
              (if (== mode 4)
                (do (alter-var-root #'host/step (fn [_] (fn [] (future 47)))) (await (host/step)))
                (do (if (== mode 3) (alter-var-root #'host/step (fn [_] saved)) nil) (await (host/step))))))))"#,
    )
    .unwrap();
    let options = AotOptions {
        exports: vec![("service#run".into(), Symbol::namespaced("app", "run"))],
        async_imports: vec![AsyncImportMapping {
            wit_name: "wire#step".into(),
            source: Symbol::namespaced("host", "step"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (kind, bytes) in [("original", original), ("observed", observed)] {
        use sha2::{Digest, Sha256};
        let name = format!("invocation-rebinding-{kind}");
        println!(
            "artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        if let Some(path) = std::env::var_os("SUSS_ASYNC_INTERFACE_ARTIFACT_DIR") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                &bytes,
            )
            .unwrap();
        }
        let component = Component::new(engine(), bytes).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let invoked = calls.clone();
        let mut linker = Linker::new(engine());
        linker
            .instance("wire")
            .unwrap()
            .func_new_concurrent("step", move |accessor, _, params, results| {
                assert!(params.is_empty());
                invoked.fetch_add(1, Ordering::SeqCst);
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
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::U32(7);
                    Ok(())
                })
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let (_, public) = instance.get_export(&mut store, None, "service").unwrap();
        let (_, function) = instance
            .get_export(&mut store, Some(&public), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(u32,), (u32,)>(&mut store, function)
            .unwrap();
        for (mode, expected, count) in [
            (0, 7, 1),
            (1, 41, 1),
            (0, 7, 2),
            (2, 43, 2),
            (0, 43, 2),
            (3, 7, 3),
            (0, 7, 4),
            (4, 47, 4),
            (0, 47, 4),
            (3, 7, 5),
            (0, 7, 6),
        ] {
            store.set_fuel(10_000_000).unwrap();
            assert_eq!(
                drive(
                    store.run_concurrent(async |accessor| run
                        .call_concurrent(accessor, (mode,))
                        .await)
                )
                .unwrap()
                .unwrap()
                .0,
                expected
            );
            assert_eq!(calls.load(Ordering::SeqCst), count);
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
    }
}
