//! Test infrastructure shared by semantic suites (not production runtime code).
use suss_compile::portable_session::gc::*;
pub mod portable_decode;
pub mod portable_compare;
pub mod compilation_fuel;

use std::sync::OnceLock;
use wasmtime::{Config, Engine};

pub fn engine() -> Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&config).expect("test engine")
        })
        .clone()
}

pub fn async_component_engine() -> &'static Engine {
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

pub fn resource_engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .gc_heap_initial_size(8 * 1024 * 1024)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_function_references(true)
            .wasm_component_model(true)
            .wasm_component_model_implements(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}

/// Immutable compiled code for the shared test engine. Instantiate separately
/// in every store so bindings, heap roots and mutable globals remain isolated.
pub fn runtime_module() -> &'static wasmtime::Module {
    static MODULE: OnceLock<wasmtime::Module> = OnceLock::new();
    MODULE.get_or_init(|| {
        wasmtime::Module::new(&engine(), suss_compile::runtime_abi::module()).unwrap()
    })
}

/// Link a source cell using the runtime's concrete binding type.
pub fn link_cell(
    store: &mut wasmtime::Store<()>,
    linker: &mut wasmtime::Linker<()>,
    identity: &suss_compile::portable::resolve::Global,
    cell: wasmtime::Val,
) -> wasmtime::Result<()> {
    use wasmtime::{Global, GlobalType, Mutability, RefType, ValType};
    let ty = cell.unwrap_anyref().unwrap().rooted_struct(&mut *store)?.unwrap().ty(&*store)?;
    let global = Global::new(
        &mut *store,
        GlobalType::new(ValType::Ref(RefType::new(false, ty.into())), Mutability::Const),
        cell,
    )?;
    linker.define(&*store, identity.import_module(), &identity.import_name(), global)?;
    Ok(())
}
