//! Check complete import signatures without running guest initializers or
//! granting capabilities. Actual calls are covered by the WASI examples.
use super::web;
use std::collections::BTreeSet;
use suss_compile::portable::wasi::official_graph;
use wasmtime::{
    Engine,
    component::{Component, Linker},
    error::Context,
};
use wit_component::{ComponentEncoder, StringEncoding};
use wit_parser::{LiftLowerAbi, ManglingAndAbi, Resolve, WorldId};

pub fn check() -> wasmtime::Result<()> {
    let engine = super::engine().map_err(wasmtime::Error::msg)?;
    let graph = official_graph(false)?;
    let mut wasi = Linker::<web::Host>::new(&engine);
    wasmtime_wasi::p3::add_to_linker(&mut wasi)?;
    for (package_id, package) in &graph.packages {
        for (name, id) in &package.worlds {
            let world = &graph.worlds[*id];
            let identity = graph.id_of_name(package_id, name);
            let component =
                probe(&engine, &graph, *id).with_context(|| format!("Generating {identity}"))?;
            let imports = component
                .component_type()
                .imports(&engine)
                .map(|(name, _)| name.to_owned())
                .collect::<BTreeSet<_>>();
            let expected = world
                .imports
                .keys()
                .map(|key| graph.name_world_key(key))
                .collect::<BTreeSet<_>>();
            wasmtime::ensure!(
                imports == expected,
                "{identity}: generated imports {imports:?}, expected {expected:?}"
            );
            let pre = if package.name.name == "http" {
                web::linker(&engine, name == "middleware")?.instantiate_pre(&component)
            } else {
                wasi.instantiate_pre(&component)
            }
            .with_context(|| format!("Unsupported import in {identity}"))?;
            if package.name.name == "http" {
                wasmtime_wasi_http::p3::bindings::ServicePre::new(pre)?;
            }
            println!("Linked {identity} ({} imports)", imports.len());
        }
    }

    // This is the only unstable interface in the locked graph. Only an
    // actual missing timezone provider is an optional host limitation.
    let graph = official_graph(true)?;
    let clocks = graph
        .packages
        .iter()
        .find(|(_, p)| p.name.name == "clocks")
        .ok_or_else(|| wasmtime::Error::msg("Missing official clocks package"))?
        .1;
    let component = probe(&engine, &graph, clocks.worlds["imports"])?;
    let timezone = "wasi:clocks/timezone@0.3.1";
    wasmtime::ensure!(
        component
            .component_type()
            .imports(&engine)
            .any(|(name, _)| name == timezone),
        "Probe lacks {timezone}"
    );
    match wasi.instantiate_pre(&component) {
        Ok(_) => println!("Linked optional {timezone}"),
        Err(e) if format!("{e:#}").contains(timezone) => {
            println!("Unsupported optional {timezone}: {e:#}")
        }
        Err(e) => return Err(e),
    }
    match suss_compile::portable::aot::check_binaryen() {
        Ok(()) => println!("Optional Binaryen ready for --optimize (wasm-opt and wasm-merge)"),
        Err(error) => {
            println!("Optional Binaryen unavailable: {}", error.message);
            println!("Download the archive for your platform from https://github.com/WebAssembly/binaryen/releases/tag/version_133");
            println!("Extract it and run: export SUSS_WASM_OPT=/path/to/binaryen-version_133/bin/wasm-opt");
            println!("Keep wasm-merge beside wasm-opt. Run suss doctor again to verify both tools.");
        }
    }
    Ok(())
}

fn probe(engine: &Engine, graph: &Resolve, world: WorldId) -> wasmtime::Result<Component> {
    let mut core = wit_component::dummy_module(
        graph,
        world,
        ManglingAndAbi::Legacy(LiftLowerAbi::AsyncCallback),
    );
    wit_component::embed_component_metadata(&mut core, graph, world, StringEncoding::UTF8)
        .map_err(wasmtime::Error::from_anyhow)?;
    let bytes = ComponentEncoder::default()
        .module(&core)
        .map_err(wasmtime::Error::from_anyhow)?
        .validate(true)
        .encode()
        .map_err(wasmtime::Error::from_anyhow)?;
    Component::new(engine, bytes)
}
