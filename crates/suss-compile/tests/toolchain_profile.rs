//! M0-02 probes use upstream Rust APIs as well as the separately pinned CLI tools.
//! Resolving WIT does not claim that the Suss compiler generates these bindings.

use std::path::Path;
use wit_parser::Resolve;

#[test]
fn official_wasi_package_graphs_resolve_with_published_versions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wasi/wasi-wit-0.3.1");
    let lock: serde_json::Value =
        serde_json::from_str(include_str!("../../../docs/roadmap/wasi-wit-lock.json"))
            .expect("reviewed official WIT lock");
    for (name, package) in lock["packages"].as_object().expect("package graph") {
        let mut resolve = Resolve::default();
        let path = package["path"].as_str().expect("package path");
        let (id, _) = resolve
            .push_dir(root.join(path))
            .unwrap_or_else(|error| panic!("{name}: official WIT resolution failed: {error:#}"));
        assert_eq!(resolve.packages[id].name.to_string(), *name);
        let mut actual: Vec<_> = resolve
            .packages
            .iter()
            .map(|(_, p)| p.name.to_string())
            .collect();
        actual.sort();
        let mut expected: Vec<_> = lock["files"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(file, _)| file.starts_with(&format!("{path}/")))
            .map(|(_, entry)| entry["package"].as_str().unwrap().to_owned())
            .collect();
        expected.sort();
        expected.dedup();
        assert_eq!(actual, expected, "{name}: package versions/closure changed");
    }
}

#[test]
fn extended_profile_resolves_maps_async_future_stream_and_external_id() {
    let mut resolve = Resolve::default();
    let id = resolve
        .push_str(
            "profile.wit",
            include_str!("../../../tests/toolchain/profile.wit"),
        )
        .expect("candidate compiler tools must resolve the declared WASI 0.3.1 profile");
    let world = resolve
        .select_world(&[id], Some("profile"))
        .expect("selected profile world");
    assert_eq!(resolve.worlds[world].name, "profile");
    let kinds: Vec<_> = resolve
        .types
        .iter()
        .map(|(_, ty)| ty.kind.as_str())
        .collect();
    for required in ["map", "future", "stream"] {
        assert!(kinds.contains(&required), "missing profile type {required}");
    }
}

#[test]
fn prototype_reports_unsupported_boundary_shapes_instead_of_unknown_types() {
    // Parser support is distinct from implemented language adapters. These
    // diagnostics can be retired one shape at a time with executing fixtures.
    for (shape, diagnostic) in [
        ("map<string, stream<u32>>", "stream"),
        ("stream<u8>", "stream"),
        ("list<stream<map<string, u32>>>", "stream"),
    ] {
        let wit = format!(
            "package test:unsupported; world boundary {{ export echo: func(x: {shape}) -> {shape}; }}"
        );
        let error = suss_compile::Compiler::new()
            .compile("(defn ^:export echo [x] x)", &wit)
            .expect_err("prototype must not silently invent an adapter for unsupported WIT");
        assert!(
            matches!(error, suss_compile::CompileError::Unsupported(_)),
            "{shape}: {error}"
        );
        assert!(error.to_string().contains(diagnostic), "{shape}: {error}");
    }
}

#[test]
fn convenience_compiler_validates_typed_future_reader_carriers() {
    use sha2::{Digest, Sha256};
    const SOURCE: &str = "(defn ^:export echo [x] x)";
    for (index, shape) in ["future<u8>", "future<u64>", "map<string, future<u32>>", "list<future<map<string, u32>>>"].into_iter().enumerate() {
        let wit = format!("package test:future-readers; world boundary {{ export echo: func(x: {shape}) -> {shape}; }}");
        let bytes = suss_compile::Compiler::new().compile(SOURCE, &wit).unwrap();
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all()).validate_all(&bytes).unwrap();
        let label = format!("future-convenience-{index}");
        if let Some(out) = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR") {
            let out = std::path::PathBuf::from(out);
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join(format!("{label}.sus")), SOURCE).unwrap();
            std::fs::write(out.join(format!("{label}.wit")), &wit).unwrap();
            std::fs::write(out.join(format!("{label}.wasm")), &bytes).unwrap();
        }
        println!("future-convenience profile={label} Source-sha256={:x} WIT-sha256={:x} component-sha256={:x} validated=true program-runtime-cases=0", Sha256::digest(SOURCE), Sha256::digest(wit), Sha256::digest(&bytes));
    }
}

#[test]
fn convenience_compiler_executes_the_selected_error_context_api() {
    use sha2::{Digest, Sha256};
    use wasmtime::{Config, Engine, Store, component::{Component, Linker}};
    let source = "(ns app (:require [suss.error-context])) (defn ^:export message [text] (let [value (suss.error-context/new text) copied (suss.error-context/debug-message value)] (suss.error-context/close! value) copied))";
    let wit = "package test:convenience-context; world api { type context = error-context; export message:func(text:string)->string; }";
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR").map(std::path::PathBuf::from);
    if let Some(output) = &output {
        std::fs::create_dir_all(output).unwrap();
        std::fs::write(output.join("error-context-convenience.sus"), source).unwrap();
        std::fs::write(output.join("error-context-convenience.wit"), wit).unwrap();
    }
    let bytes = suss_compile::Compiler::new().compile(source, wit).unwrap();
    if let Some(output) = output { std::fs::write(output.join("error-context-convenience.wasm"), &bytes).unwrap(); }
    println!("error-context-convenience compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x} bytes={} sha256={:x}",suss_compile::compiler_source_sha256(),Sha256::digest(source),Sha256::digest(wit),bytes.len(),Sha256::digest(&bytes));
    let mut config = Config::new();
    config.wasm_gc(true).wasm_function_references(true).wasm_tail_call(true)
        .wasm_exceptions(true).wasm_component_model_async(true)
        .wasm_component_model_error_context(true).wasm_component_model_more_async_builtins(true)
        .wasm_component_model_implements(true).wasm_component_model_async_stackful(false)
        .consume_fuel(true).cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, &bytes).unwrap();
    let mut store = Store::new(&engine, ());
    store.set_fuel(100_000_000).unwrap();
    macro_rules! healthy { ($value:expr) => {match $value { Ok(value)=>value,Err(error)=>{drop(store);panic!("convenience error-context entire failed Store consumed before Native-only error: {error:#}")}}}; }
    let instance = healthy!(Linker::<()>::new(&engine).instantiate(&mut store, &component));
    let message = healthy!(instance.get_typed_func::<(String,), (String,)>(&mut store, "message"));
    for text in ["", "λ🦀\0雪é"] {
        assert_eq!(healthy!(message.call(&mut store, (text.into(),))).0, text);
        healthy!(store.gc(None));
    }
    println!("error-context-convenience actual-runtime-messages=2 Unicode-NUL-empty=true unused-selected-alias-enables-API=true");
}

#[test]
fn public_compiler_executes_declared_async_scalar_export() {
    use std::{
        future::Future,
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
    };
    use wasmtime::component::{Component, Linker};
    use wasmtime::{Config, Engine, Store};

    let bytes = suss_compile::Compiler::new()
        .compile(
            "(defn ^:export echo [x] x)",
            "package test:async-export; world boundary { export echo: async func(x: u32) -> u32; }",
        )
        .expect("compiled scalar canonical async adapter");
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model(true)
        .wasm_component_model_async(true)
        .consume_fuel(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, bytes).unwrap();
    assert_eq!(component.component_type().imports(&engine).count(), 0);
    let mut store = Store::new(&engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let echo = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "echo")
        .unwrap();
    assert!(echo.func().ty(&store).async_());
    struct WakeCurrent(std::thread::Thread);
    impl Wake for WakeCurrent {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(WakeCurrent(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    for value in [0, 42, u32::MAX] {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let result = {
            let mut call = pin!(echo.call_async(&mut store, (value,)));
            loop {
                match call.as_mut().poll(&mut context) {
                    Poll::Ready(result) => break result.unwrap().0,
                    Poll::Pending => {
                        assert!(std::time::Instant::now() < deadline, "async call timed out");
                        std::thread::park_timeout(std::time::Duration::from_millis(100));
                    }
                }
            }
        };
        assert_eq!(result, value);
        store.gc(None).unwrap();
    }
}

#[test]
fn canonical_map_values_cross_guest_memory_in_both_directions() {
    use std::collections::BTreeMap;
    use wasmtime::component::{Component, Linker, Val};
    use wasmtime::{Config, Engine, Store};
    let mut config = Config::new();
    config.wasm_component_model_map(true);
    let engine = Engine::new(&config).expect("candidate map feature");
    let component = Component::new(&engine, include_str!("fixtures/map-roundtrip.wat"))
        .expect("validated canonical map component");
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let echo = instance.get_func(&mut store, "echo").expect("map export");
    for input in [
        BTreeMap::new(),
        BTreeMap::from([
            ("".to_owned(), 0),
            ("雪🦀".to_owned(), u32::MAX),
            ("alpha".to_owned(), 42),
        ]),
    ] {
        let value = Val::Map(
            input
                .iter()
                .map(|(key, value)| (Val::String(key.clone()), Val::U32(*value)))
                .collect(),
        );
        let mut results = [Val::Bool(false)];
        echo.call(&mut store, &[value], &mut results)
            .expect("host map lowered and guest result lifted");
        let Val::Map(entries) = &results[0] else {
            panic!("expected lifted map, got {:?}", results[0]);
        };
        let actual: BTreeMap<_, _> = entries
            .iter()
            .map(|(key, value)| {
                let (Val::String(key), Val::U32(value)) = (key, value) else {
                    panic!("wrong map entry type");
                };
                (key.clone(), *value)
            })
            .collect();
        assert_eq!(actual, input);
        echo.post_return(&mut store).expect("finish canonical call");
    }
}

#[test]
fn rust_engine_executes_required_core_features() {
    use wasmtime::{Config, Engine, Instance, Module, Store};
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .consume_fuel(true);
    let engine = Engine::new(&config).unwrap();
    for (feature, wat) in [
        ("GC", include_str!("../../../tests/toolchain/gc.wat")),
        (
            "typed function references",
            include_str!("../../../tests/toolchain/function-references.wat"),
        ),
        (
            "tail calls",
            include_str!("../../../tests/toolchain/tail-call.wat"),
        ),
        (
            "exceptions",
            include_str!("../../../tests/toolchain/exceptions.wat"),
        ),
    ] {
        let module = Module::new(&engine, wat).unwrap_or_else(|e| panic!("{feature}: {e:#}"));
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000).unwrap();
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        let answer = instance
            .get_typed_func::<(), i32>(&mut store, "answer")
            .unwrap();
        assert_eq!(answer.call(&mut store, ()).unwrap(), 42, "{feature}");
    }
}

#[test]
fn implements_import_binds_and_calls_the_named_instance() {
    use wasmtime::component::{Component, Linker};
    use wasmtime::{Config, Engine, Store};
    let mut config = Config::new();
    config.wasm_component_model_implements(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(
        &engine,
        r#"
        (component
          (type $logger (instance (export "log" (func (param "value" u32)))))
          (import "primary" (implements "probe:runtime/logger") (instance $primary (type $logger)))
          (alias export $primary "log" (func $log))
          (core func $lower-log (canon lower (func $log)))
          (core module $guest
            (import "host" "log" (func $log (param i32)))
            (func (export "run") (param i32) (call $log (local.get 0))))
          (core instance $host (export "log" (func $lower-log)))
          (core instance $guest (instantiate $guest (with "host" (instance $host))))
          (type $run-type (func (param "value" u32)))
          (func $run (type $run-type) (canon lift (core func $guest "run")))
          (export "run" (func $run)))
    "#,
    )
    .expect("validated implements import");
    let mut linker = Linker::<Vec<String>>::new(&engine);
    linker
        .instance("primary")
        .unwrap()
        .func_wrap("log", |mut context, (value,): (u32,)| {
            context.data_mut().push(value.to_string());
            Ok(())
        })
        .unwrap();
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker
        .instantiate(&mut store, &component)
        .expect("resolve named implements instance");
    let run = instance
        .get_typed_func::<(u32,), ()>(&mut store, "run")
        .unwrap();
    run.call(&mut store, (42,)).unwrap();
    run.post_return(&mut store).unwrap();
    assert_eq!(store.data(), &["42".to_owned()]);
}

#[test]
fn wit_external_id_survives_encoding_and_selects_an_executing_export() {
    use wasm_encoder::{
        CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
        TypeSection, ValType,
    };
    use wasmtime::component::{Component, Linker};
    use wasmtime::{Config, Engine, Store};
    use wit_component::{ComponentEncoder, StringEncoding};
    let mut resolve = Resolve::default();
    let package = resolve
        .push_str(
            "external-id.wit",
            r#"
        package test:identity;
        world identity {
            @external-id("urn:suss:probe:increment-v1")
            export logical: func(value: u32) -> u32;
        }
    "#,
        )
        .unwrap();
    let world = resolve.select_world(&[package], Some("identity")).unwrap();
    let mut module = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    module.section(&types);
    let mut functions = FunctionSection::new();
    functions.function(0);
    module.section(&functions);
    let mut exports = ExportSection::new();
    exports.export("logical", ExportKind::Func, 0);
    module.section(&exports);
    let mut code = CodeSection::new();
    let mut function = Function::new([]);
    function.instruction(&Instruction::LocalGet(0));
    function.instruction(&Instruction::I32Const(1));
    function.instruction(&Instruction::I32Add);
    function.instruction(&Instruction::End);
    code.function(&function);
    module.section(&code);
    let mut core = module.finish();
    wit_component::embed_component_metadata(&mut core, &resolve, world, StringEncoding::UTF8)
        .unwrap();
    let bytes = ComponentEncoder::default()
        .validate(true)
        .module(&core)
        .unwrap()
        .encode()
        .unwrap();
    let mut config = Config::new();
    config.wasm_component_model_implements(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, bytes).unwrap();
    // external-id is host-defined metadata, not an implicit renaming rule. The
    // host selects its intended export by that identifier and then invokes it.
    let ty = component.component_type();
    let name = ty
        .exports(&engine)
        .find_map(|(name, item)| {
            (item.external_id == Some("urn:suss:probe:increment-v1")).then_some(name.to_owned())
        })
        .expect("generated external-id must survive into runtime export metadata");
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let increment = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, &name)
        .unwrap();
    assert_eq!(increment.call(&mut store, (41,)).unwrap(), (42,));
    increment.post_return(&mut store).unwrap();
}

#[test]
fn public_compiler_executes_declared_map_with_native_conj_and_count() {
    use wasmtime::{
        Config, Engine, Store,
        component::{Component, Linker, Val},
    };
    let bytes = suss_compile::Compiler::new().compile(
        "(def ^:export echo (fn [m] (conj m [\"added\" (count m)])))",
        "package test:map-profile; world api { export echo: func(x: map<string, u32>) -> map<string, u32>; }",
    ).unwrap();
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model(true)
        .wasm_component_model_map(true)
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, bytes).unwrap();
    assert_eq!(component.component_type().imports(&engine).count(), 0);
    let mut store = Store::new(&engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let echo = instance.get_func(&mut store, "echo").unwrap();
    let input = Val::Map(vec![
        (Val::String("left".into()), Val::U32(0)),
        (Val::String("left".into()), Val::U32(7)),
        (Val::String("right".into()), Val::U32(u32::MAX)),
    ]);
    for _ in 0..5 {
        let mut output = [Val::Bool(false)];
        echo.call(&mut store, &[input.clone()], &mut output)
            .unwrap();
        let Val::Map(entries) = &output[0] else {
            panic!("expected map: {output:?}")
        };
        assert_eq!(entries.len(), 3);
        for expected in [("left", 7), ("right", u32::MAX), ("added", 2)] {
            assert!(
                entries.contains(&(Val::String(expected.0.into()), Val::U32(expected.1))),
                "{entries:?}"
            );
        }
        store.gc(None).unwrap();
    }
}
