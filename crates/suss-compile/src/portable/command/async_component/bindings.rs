//! Check runtime binding authority before preparing any adapter schema.
use super::*;

pub(super) fn prepare(
    fragments: &mut [PreparedFragment],
    prune: Option<&crate::portable::aot::LinkOptions>,
    imports: &[ImportMapping<'_>],
    exports: &[ExportMapping<'_>],
    sync: Option<&sync_imports::Plan<'_>>,
    data: &[async_data::Plan<'_>],
    transfers: &[Global],
) -> Result<(Vec<PreparedFragment>, core_bindings::CoreBindings), Diagnostic> {
    let environment = &fragments.last().expect("nonempty fragments").environment;
    let mut mapped = std::collections::BTreeSet::new();
    for global in imports
        .iter()
        .map(|import| import.global)
        .chain(transfers)
        .chain(sync.into_iter().flat_map(|plan| plan.resource_bindings()))
    {
        if global.phase() != Phase::Runtime || !mapped.insert(global) {
            return Err(diagnostic("Async mappings require distinct Runtime cells"));
        }
        let symbol = suss_reader::Symbol::namespaced(global.namespace(), global.name());
        let binding = environment.resolve(Phase::Runtime, &symbol, 0..0)?;
        if binding.global() != global {
            return Err(diagnostic(
                "Async mapping does not resolve to its source cell",
            ));
        }
    }
    for export in exports {
        if export.global.phase() != Phase::Runtime || mapped.contains(export.global) {
            return Err(diagnostic(
                "Async export must use a Runtime cell distinct from imports",
            ));
        }
        let symbol =
            suss_reader::Symbol::namespaced(export.global.namespace(), export.global.name());
        if environment.resolve(Phase::Runtime, &symbol, 0..0)?.global() != export.global {
            return Err(diagnostic(
                "Async export does not resolve to its source cell",
            ));
        }
    }
    for global in imports
        .iter()
        .map(|import| import.global)
        .chain(transfers)
        .chain(sync.into_iter().flat_map(|plan| plan.resource_bindings()))
    {
        if fragments
            .iter()
            .any(|fragment| fragment.environment.definition_info(global).is_some())
        {
            return Err(diagnostic(
                "Async import cell must not have a source definition",
            ));
        }
    }
    for export in exports {
        let definition = environment
            .definition_info(export.global)
            .ok_or_else(|| diagnostic("Async export requires a source definition"))?;
        if !definition.analysis_completed || definition.initializer.is_none() {
            return Err(diagnostic(
                "Async export requires a completed source initializer",
            ));
        }
    }
    let mut cells = Vec::new();
    // Deferred units have verified IR only. Check their sealed bytes below
    // before binding allocation, after the linker has emitted them.
    for fragment in fragments.iter().filter(|fragment| fragment.pending.is_none()) {
        artifact_identity::verify(
            &fragment.wasm,
            artifact_identity::Expected {
                phase: Some(Phase::Runtime),
                ..Default::default()
            },
        )
        .map_err(diagnostic)?;
    }
    cells.extend(imports.iter().map(|import| import.global.clone()));
    cells.extend(transfers.iter().cloned());
    cells.extend(
        sync.into_iter()
            .flat_map(|plan| plan.resource_bindings())
            .cloned(),
    );
    cells.extend(exports.iter().map(|export| export.global.clone()));
    let (catalog, records) = crate::portable::aot::schema_environment(fragments);
    let mut schemas = data
        .iter()
        .map(|plan| {
            crate::portable::prepare_privileged_fragment(
                &plan.schema_source(records)?,
                catalog,
                Phase::Runtime,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(source) = sync.map(|plan| plan.schema_source(records)).transpose()?.flatten() {
        schemas.push(crate::portable::prepare_privileged_fragment(
            &source,
            catalog,
            Phase::Runtime,
        )?);
    }
    if let Some(link) = prune {
        crate::portable::aot::prune::specialize(fragments, &mut schemas, cells.iter(), link)?;
        for fragment in fragments.iter().chain(&schemas) {
            artifact_identity::verify(&fragment.wasm, artifact_identity::Expected {
                phase: Some(Phase::Runtime), ..Default::default()
            }).map_err(diagnostic)?;
        }
    }
    for fragment in fragments.iter().chain(&schemas) {
        cells.extend(fragment.cells.iter().cloned());
    }
    cells.sort();
    cells.dedup();
    let bindings = core_bindings::compile_with_cells(Phase::Runtime, &cells)?;
    Ok((schemas, bindings))
}

pub(super) struct Mappings<'a> {
    pub async_indices: Vec<usize>,
    pub sync_indices: Vec<usize>,
    pub async_exports: Vec<(usize, &'a ExportMapping<'a>)>,
    pub sync_exports: Vec<(usize, &'a ExportMapping<'a>)>,
}

pub(super) fn classify<'a>(
    selected: Option<&async_world::Group<'_>>,
    imports: &[ImportMapping<'_>],
    exports: &'a [ExportMapping<'a>],
) -> Result<Mappings<'a>, Diagnostic> {
    if let Some(selected) = selected {
        if selected.imports.len() != imports.len()
            || selected
                .imports
                .iter()
                .zip(imports)
                .any(|(selected, mapped)| !std::ptr::eq(selected.wit, mapped.function))
            || selected.exports.len() != exports.len()
            || selected
                .exports
                .iter()
                .zip(exports)
                .any(|(selected, mapped)| !std::ptr::eq(selected.wit, mapped.function))
        {
            return Err(diagnostic(
                "Async mappings must retain their selected resolved function identities",
            ));
        }
    }
    let async_indices = imports
        .iter()
        .enumerate()
        .filter(|(_, import)| async_data::import_kind(&import.function.kind))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let sync_indices = imports
        .iter()
        .enumerate()
        .filter(|(_, import)| !import.function.kind.is_async())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if async_indices.len() + sync_indices.len() != imports.len() {
        return Err(diagnostic(
            "Serial async assembly requires async imports and ordinary freestanding functions",
        ));
    }
    let async_exports = exports
        .iter()
        .enumerate()
        .filter(|(_, export)| {
            matches!(
                export.function.kind,
                FunctionKind::AsyncFreestanding
                    | FunctionKind::AsyncStatic(_)
                    | FunctionKind::AsyncMethod(_)
            )
        })
        .collect::<Vec<_>>();
    let sync_exports = exports
        .iter()
        .enumerate()
        .filter(|(_, export)| !export.function.kind.is_async())
        .collect::<Vec<_>>();
    if exports.is_empty() || async_exports.len() + sync_exports.len() != exports.len() {
        return Err(diagnostic(
            "Pending import worlds require ordinary callable exports",
        ));
    }

    Ok(Mappings {
        async_indices,
        sync_indices,
        async_exports,
        sync_exports,
    })
}
