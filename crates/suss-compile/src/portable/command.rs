//! Official command world resolved from the pinned upstream release graph.
//! WIT source provenance and license: docs/roadmap/wasi-wit-lock.json and
//! vendor/wasi/LICENSE.md. Binding shapes come from wit-parser, not a signature table.
use super::Diagnostic;
use wit_parser::{Resolve, WorldId};

pub(super) mod memory;
pub(crate) mod shape;
mod adapter;
mod assembly;
pub mod async_bridge;
pub mod async_component;
mod exit;
mod stdio;
mod writer;
pub use assembly::{component, component_with_exit};
pub(crate) use assembly::REPORT;

/// Resolve the complete official command world and dependency packages without
/// reading files at runtime. The embedded bytes must match the recorded release.
/// This resolves types; it does not itself implement capability adapters.
pub fn official_profile() -> Result<(Resolve, WorldId), Diagnostic> {
    let mut resolve = Resolve::new();
    let package = super::wasi::Release::load()?.command(&mut resolve)?;
    let world = resolve
        .select_world(&[package], Some("command"))
        .map_err(|error| {
            diagnostic(format!(
                "Failed to select official command world: {error:#}"
            ))
        })?;
    Ok((resolve, world))
}

fn diagnostic(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..0,
        message: message.into(),
    }
}
