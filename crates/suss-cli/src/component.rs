//! Load and run components with the native reference host.
use crate::args::{Grants, HttpRequest};
pub mod doctor;
mod web;
use suss_compile::build_cache;

/// Run a compiled WASM component with WASI support
pub fn run(
    graph: Option<crate::project::Composition>,
    path: &str,
    invoke: &str,
    command_mode: bool,
    args: &[String],
    grants: &Grants,
    http: Option<&HttpRequest>,
    optimize: Option<suss_compile::portable::aot::optimize::OptimizeConfig>,
) {
    let result = if let Some(request) = http {
        if optimize.is_some() {
            Err("--optimize is unavailable with --http. Run the original HTTP component without -O.".into())
        } else {
            engine().and_then(|engine| web::run(&engine, path, request, grants))
        }
    } else {
        std::fs::read(path)
            .map_err(|e| format!("Failed to load component '{path}': {e:#}"))
            .and_then(|bytes| match graph {
                Some(graph) => graph.link(bytes),
                None => Ok(bytes),
            })
            .and_then(|bytes| match optimize {
                Some(cfg) => optimize_cached(path, &bytes, cfg),
                None => Ok(bytes),
            })
            .and_then(|bytes| run_bytes(path, &bytes, invoke, command_mode, args, grants))
    };
    finish(result);
}

fn optimize_cached(
    path: &str,
    bytes: &[u8],
    cfg: suss_compile::portable::aot::optimize::OptimizeConfig,
) -> Result<Vec<u8>, String> {
    use std::collections::BTreeMap;
    let opt_key = cfg.cache_key()?;
    let mut key = build_cache::Key::new(build_cache::Layer::BuildOutput);
    key.field(bytes);
    let digest = build_cache::hex(&key.finish());
    let request = [
        ("mode", "run-optimize".into()),
        ("component-sha256", digest),
        ("optimize", opt_key),
    ];
    let (mut outputs, _) = build_cache::builds::reuse_or_build(&request, || {
        build_cache::inputs::file(std::path::Path::new(path), bytes);
        let optimized = suss_compile::portable::aot::optimize::optimize_component(bytes, cfg)?;
        Ok::<_, String>(BTreeMap::from([("component".to_owned(), optimized)]))
    })?;
    outputs
        .remove("component")
        .ok_or_else(|| "Cached optimized component missing output".to_owned())
}

pub fn run_main(namespace: &str, bytes: &[u8], args: &[String]) {
    finish(run_bytes(
        namespace,
        bytes,
        "run",
        true,
        args,
        &Grants::default(),
    ));
}

fn finish(result: Result<(), String>) {
    match result {
        Ok(()) => {}
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

/// Implementation of component runner with wasmtime
fn run_bytes(
    path: &str,
    bytes: &[u8],
    invoke: &str,
    command_mode: bool,
    args: &[String],
    grants: &Grants,
) -> Result<(), String> {
    use wasmtime::Store;
    use wasmtime::component::{Component, Linker, ResourceTable, Val};
    use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

    // State for the component store - implements WasiView
    struct ComponentState {
        wasi: WasiCtx,
        table: ResourceTable,
    }

    impl WasiView for ComponentState {
        fn ctx(&mut self) -> WasiCtxView<'_> {
            WasiCtxView {
                ctx: &mut self.wasi,
                table: &mut self.table,
            }
        }
    }

    let engine = engine()?;
    // The component's large core modules (the runtime and core image) are
    // compiled once and supplied by name (#403).
    let (component, lifted_modules) = build_cache::linked_component(&engine, bytes)
        .map_err(|e| format!("Failed to load component '{path}': {e:#}"))?;

    let official_command = component
        .get_export_index(None, "wasi:cli/run@0.3.1")
        .is_some()
        && (command_mode
            || invoke == "wasi:cli/run@0.3.1#run"
            || (invoke == "run" && component.get_export_index(None, "run").is_none()));
    if command_mode
        && !official_command
        && component.get_export_index(None, "run").is_none()
        && component.get_export_index(None, web::HANDLER).is_some()
    {
        return Err(
            "HTTP component requires suss run --http /path [--next SERVICE] COMPONENT".into(),
        );
    }
    let invoke = if official_command {
        "wasi:cli/run@0.3.1#run"
    } else {
        invoke
    };

    // Reject invalid selection and typed inputs before any guest initializer
    // can run. Component export types are available without a Store/instance.
    // Resolve the exact public path, including versioned interface instances.
    let (item, export) = if let Some((interface, function)) = invoke.split_once('#') {
        let interface = component
            .get_export_index(None, interface)
            .ok_or_else(|| format!("Interface in {invoke:?} not found in component"))?;
        component.get_export(Some(&interface), function)
    } else {
        component.get_export(None, invoke)
    }
    .ok_or_else(|| format!("Function {invoke:?} not found in component"))?;
    let wasmtime::component::types::ComponentItem::ComponentFunc(func_ty) = item else {
        return Err(format!("Export {invoke:?} is not a function"));
    };
    let asynchronous = func_ty.async_();
    let parameters = func_ty.params().collect::<Vec<_>>();
    if official_command {
        let results = func_ty.results().collect::<Vec<_>>();
        let valid_result = matches!(results.as_slice(), [wasmtime::component::Type::Result(result)]
            if result.ok().is_none() && result.err().is_none());
        if !asynchronous || !parameters.is_empty() || !valid_result {
            return Err("Official command requires async func() -> result".into());
        }
    }
    let supplied = if command_mode || official_command {
        &[][..]
    } else {
        args
    };
    if parameters.len() != supplied.len() {
        return Err(format!(
            "Function {invoke:?} expects {} arguments, got {}",
            parameters.len(),
            supplied.len()
        ));
    }
    let func_args = parameters
        .iter()
        .zip(supplied)
        .map(|((name, ty), value)| {
            parse_component_argument(ty, value)
                .map_err(|error| format!("Parameter {name:?}: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Create WASI context
    // Default command invocation supplies WASI argv. Explicit invocation
    // parses parameters against the selected component function type.
    let mut wasi_builder = WasiCtxBuilder::new();
    wasi_builder.inherit_stdio();
    configure_grants(&mut wasi_builder, grants)?;
    if command_mode || official_command {
        // Prepend the component path as argv[0], then the user args
        let mut argv: Vec<String> = vec![path.to_string()];
        argv.extend(args.iter().cloned());
        wasi_builder.args(&argv);
    }

    let state = ComponentState {
        wasi: wasi_builder.build(),
        table: ResourceTable::new(),
    };

    // Create store with WASI state
    let mut store = Store::new(&engine, state);

    // Create linker and add WASI
    let mut linker: Linker<ComponentState> = Linker::new(&engine);
    for (name, module) in &lifted_modules {
        linker
            .root()
            .module(name, module)
            .map_err(|e| format!("Failed to link core module {name}: {e}"))?;
    }
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker)
        .map_err(|e| format!("Failed to add WASI to linker: {}", e))?;
    wasmtime_wasi::p3::add_to_linker(&mut linker)
        .map_err(|e| format!("Failed to add asynchronous WASI to linker: {e}"))?;

    // Instantiate component: use async instantiation/call whenever either the
    // selected export or any component import (e.g. WASI 0.3.1 clocks) is async (#802).
    let needs_async = component_needs_async(&engine, &component, asynchronous);
    let runtime = if needs_async {
        Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("Failed to create asynchronous component runtime: {e}"))?,
        )
    } else {
        None
    };
    // A command with a standard error stream has already said what failed.
    let reports_errors = official_command
        && component.component_type().imports(component.engine())
            .any(|(name, _)| name.starts_with("wasi:cli/stderr@"));
    let instance = if let Some(runtime) = &runtime {
        runtime.block_on(linker.instantiate_async(&mut store, &component))
    } else {
        linker.instantiate(&mut store, &component)
    }
    .map_err(|e| {
        if official_command {
            if let Some(exit) = e.downcast_ref::<wasmtime_wasi::I32Exit>() {
                std::process::exit(exit.0);
            }
        }
        let message = format!("Failed to instantiate component: {e:#}");
        if reports_errors && message.contains("uncaught exception propagated out of component") {
            std::process::exit(1);
        }
        message
    })?;

    let func = instance
        .get_func(&mut store, &export)
        .ok_or_else(|| format!("Export {invoke:?} is not a function"))?;

    // Prepare results buffer based on function type
    let results_len = func_ty.results().len();
    let mut results = vec![Val::S32(0); results_len];

    // Call the function
    if let Some(runtime) = &runtime {
        runtime.block_on(func.call_async(&mut store, &func_args, &mut results))
    } else {
        func.call(&mut store, &func_args, &mut results)
    }
    .map_err(|e| {
        if official_command {
            if let Some(exit) = e.downcast_ref::<wasmtime_wasi::I32Exit>() {
                std::process::exit(exit.0);
            }
        }
        format!("Failed to call '{invoke}': {e:#}")
    })?;

    if official_command {
        return match results.as_slice() {
            [Val::Result(Ok(None))] => Ok(()),
            [Val::Result(Err(None))] if reports_errors => std::process::exit(1),
            [Val::Result(Err(None))] => Err("Command completed with failure".into()),
            _ => Err("Official command returned an incompatible completion result".into()),
        };
    }

    // Print result
    if results.is_empty() {
        // No return value
    } else if results.len() == 1 {
        match &results[0] {
            Val::S8(v) => println!("{}", v),
            Val::U8(v) => println!("{}", v),
            Val::S16(v) => println!("{}", v),
            Val::U16(v) => println!("{}", v),
            Val::S32(v) => println!("{}", v),
            Val::S64(v) => println!("{}", v),
            Val::U32(v) => println!("{}", v),
            Val::U64(v) => println!("{}", v),
            Val::Float32(v) => println!("{}", v),
            Val::Float64(v) => println!("{}", v),
            Val::Bool(v) => println!("{}", v),
            Val::Char(v) => println!("{}", v),
            Val::String(v) => println!("{}", v),
            _ => println!("{:?}", results[0]),
        }
    } else {
        // Multiple results - print as tuple
        let parts: Vec<String> = results.iter().map(|v| format!("{:?}", v)).collect();
        println!("({})", parts.join(", "));
    }

    Ok(())
}

/// Returns true when the selected export is async or the component imports a
/// WASI 0.3 interface (linked via `wasmtime_wasi::p3::add_to_linker`), which
/// requires Wasmtime's `*_async` instantiation and call APIs (#802).
fn component_needs_async(
    engine: &wasmtime::Engine,
    component: &wasmtime::component::Component,
    export_async: bool,
) -> bool {
    export_async
        || component
            .component_type()
            .imports(engine)
            .any(|(name, _)| name.starts_with("wasi:") && name.contains("@0.3."))
}

/// Parse against the component's declared parameter type, with no fallback value.
fn parse_component_argument(
    ty: &wasmtime::component::Type,
    value: &str,
) -> Result<wasmtime::component::Val, String> {
    use wasmtime::component::{Type, Val};
    macro_rules! parsed {
        ($ty:ty, $variant:ident, $name:literal) => {
            value
                .parse::<$ty>()
                .map(Val::$variant)
                .map_err(|_| format!("Invalid {} argument {value:?}", $name))
        };
    }
    match ty {
        Type::Bool => parsed!(bool, Bool, "bool"),
        Type::S8 => parsed!(i8, S8, "s8"),
        Type::U8 => parsed!(u8, U8, "u8"),
        Type::S16 => parsed!(i16, S16, "s16"),
        Type::U16 => parsed!(u16, U16, "u16"),
        Type::S32 => parsed!(i32, S32, "s32"),
        Type::U32 => parsed!(u32, U32, "u32"),
        Type::S64 => parsed!(i64, S64, "s64"),
        Type::U64 => parsed!(u64, U64, "u64"),
        Type::Float32 => parsed!(f32, Float32, "f32"),
        Type::Float64 => parsed!(f64, Float64, "f64"),
        Type::String => Ok(Val::String(value.to_owned())),
        Type::Char => {
            let mut chars = value.chars();
            match (chars.next(), chars.next()) {
                (Some(character), None) => Ok(Val::Char(character)),
                _ => Err(format!(
                    "Invalid char argument {value:?}; expected one Unicode scalar"
                )),
            }
        }
        _ => {
            Err("This component parameter type is not supported by command-line invocation".into())
        }
    }
}

fn configure_grants(
    builder: &mut wasmtime_wasi::WasiCtxBuilder,
    grants: &Grants,
) -> Result<(), String> {
    for grant in &grants.directories {
        let host = &grant.host;
        let guest = &grant.guest;
        let permissions = if grant.writable {
            wasmtime_wasi::FsPerms::ReadWrite
        } else {
            wasmtime_wasi::FsPerms::ReadOnly
        };
        builder
            .preopened_dir(host, guest, permissions)
            .map_err(|e| format!("Cannot preopen --dir {host:?} as {guest:?}: {e:#}"))?;
    }
    for name in &grants.environment {
        let value = std::env::var(name).map_err(|e| format!("Cannot pass --env {name:?}: {e}"))?;
        builder.env(name, &value);
    }
    if grants.loopback {
        builder.allow_tcp(true).allow_udp(true);
        builder.socket_addr_check(|addr, _| Box::pin(async move { addr.ip().is_loopback() }));
    }
    Ok(())
}

pub(super) fn engine() -> Result<wasmtime::Engine, String> {
    use wasmtime::{Config, Engine};
    // Enable component model and GC
    let mut config = Config::new();
    suss_compile::portable_session::configure_collector(&mut config)?;
    config.wasm_component_model(true);
    config.wasm_component_model_implements(true);
    config.wasm_component_model_map(true);
    config.wasm_component_model_fixed_length_lists(true);
    config.wasm_component_model_async(true);
    config.wasm_component_model_more_async_builtins(true);
    config.wasm_gc(true);
    config.wasm_function_references(true);
    config.wasm_tail_call(true);
    config.wasm_exceptions(true);
    // `SUSS_PROFILE=perfmap` writes /tmp/perf-<pid>.map, so `perf` can name
    // compiled functions (#347). It is set here rather than in the compiler,
    // whose source is part of the bootstrap identity.
    match std::env::var("SUSS_PROFILE").as_deref() {
        Err(std::env::VarError::NotPresent) => {}
        Ok("perfmap") => {
            config.profiler(wasmtime::ProfilingStrategy::PerfMap);
        }
        _ => return Err("SUSS_PROFILE must be perfmap".into()),
    }
    Engine::new(&config).map_err(|e| format!("Failed to create engine: {}", e))
}
