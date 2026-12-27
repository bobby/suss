//! Only the AOT driver can request deferred Runtime emission. Session and
//! public preparation APIs always deliver complete, sealed Wasm artifacts.
use super::{Diagnostic, Phase, PreparedFragment, artifact_identity, error};
use crate::portable::{SourceOrigin, compile_ir, initialization, ir, memory};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emission {
    Immediate,
    Deferred,
}

#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub function: ir::Function,
    pub origin: Option<SourceOrigin>,
    pub dependencies: Option<Vec<(String, String)>>,
}

pub(super) fn emit_sources(
    sources: &mut [PreparedFragment],
    roots: &ir::world::Roots,
) -> Result<(), Diagnostic> {
    let mut functions = sources
        .iter_mut()
        .filter_map(|source| source.pending.as_mut().map(|unit| &mut unit.function))
        .collect::<Vec<_>>();
    if functions.is_empty() {
        return Ok(());
    }
    ir::world::retain_sources(&mut functions, roots)?;
    for source in sources {
        let Some(unit) = source.pending.take() else {
            continue;
        };
        // Verify the rewritten SSA, then seal the actual load requirement
        // together with the original immutable source and macro graph.
        let bytes = initialization::mark(compile_ir(&unit.function)?);
        source.wasm = artifact_identity::annotate_source(
            &bytes,
            Phase::Runtime,
            unit.origin.as_ref(),
            unit.dependencies.as_deref(),
        )
        .map_err(error)?;
        memory::charge(
            memory::Stage::Artifacts,
            source.wasm.len(),
            unit.function.span.clone(),
        )?;
    }
    Ok(())
}
