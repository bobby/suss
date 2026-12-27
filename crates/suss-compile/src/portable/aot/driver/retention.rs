//! Extra retention roots use ordinary Runtime namespace discovery, under
//! the same macro session and compilation budget as the selected inputs.
use super::*;
use crate::portable::{aot::LinkOptions, modules::prepare_modules_with_expander};

pub(super) fn load(
    options: &LinkOptions,
    snapshot: &mut CompilationSnapshot,
    macros: &mut CompiledMacros,
    fragments: &mut Vec<PreparedFragment>,
) -> Result<(), SessionError> {
    // Keep the entry catalog for WIT export inference. Adding a library
    // solely for retention must not introduce an implicit public export.
    let entry = snapshot.environment.clone();
    for ns in options.requested_namespaces() {
        let identity = ModuleIdentity::new(Phase::Runtime, ns).map_err(SessionError::Compile)?;
        if snapshot.provided.contains(&identity)
            || fragments
                .iter()
                .skip(1)
                .any(|f| f.environment.current_namespace(Phase::Runtime) == ns)
        {
            continue;
        }
        let plan = prepare_modules_with_expander(
            ns,
            &snapshot.source_paths,
            &snapshot.environment,
            Phase::Runtime,
            &snapshot.provided,
            macros,
        )
        .map_err(SessionError::Module)?;
        snapshot.environment = plan.environment;
        for module in plan.modules {
            snapshot.provided.insert(module.identity);
            fragments.push(PreparedFragment {
                wasm: module.wasm,
                pending: module.pending,
                environment: entry.clone(),
                cells: plan.cells.clone(),
                namespace_directive: None,
                definition: None,
            });
        }
    }
    Ok(())
}
