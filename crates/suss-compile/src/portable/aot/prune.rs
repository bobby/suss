//! Link ordered sources first. Opaque modules (including adapter schemas)
//! retain every import. Only surviving imports root the verified bootstrap.
use super::{Diagnostic, Phase, PreparedFragment, error};
use crate::portable::{bootstrap, ir::world, resolve::Global};
use wasmparser::{Parser, Payload};

fn imports(bytes: &[u8], roots: &mut world::Roots) -> Result<(), Diagnostic> {
    for section in Parser::new(0).parse_all(bytes) {
        if let Payload::ImportSection(section) = section.map_err(|e| error(e.to_string()))? {
            for import in section.into_imports() {
                let import = import.map_err(|e| error(e.to_string()))?;
                if import.module == "suss.bindings.runtime" {
                    roots.cells.insert(import.name.to_owned());
                } else if let Some(slot) = import.module.strip_prefix("suss.slot.") {
                    roots
                        .slots
                        .insert(slot.parse().map_err(|_| error("Invalid slot import"))?);
                } else if let Some(link) = import.module.strip_prefix("suss.link.") {
                    roots
                        .links
                        .insert(link.parse().map_err(|_| error("Invalid link import"))?);
                }
            }
            break;
        }
    }
    Ok(())
}

pub(crate) fn specialize<'a>(
    fragments: &mut [PreparedFragment],
    schemas: &mut [PreparedFragment],
    mapped: impl Iterator<Item = &'a Global>,
    link: &super::LinkOptions,
) -> Result<(), Diagnostic> {
    let mut roots = world::Roots::default();
    link.add_roots(fragments, &mut roots)?;
    let exports = mapped
        .map(Global::import_name)
        .collect::<std::collections::BTreeSet<_>>();
    let mut trace = link.report.as_ref().map(|_| world::Trace {
        paths: fragments
            .iter()
            .skip(1)
            .map(|f| {
                f.pending
                    .as_ref()?
                    .origin
                    .as_ref()?
                    .path()
                    .map(|p| p.display().to_string())
            })
            .collect(),
        explicit: roots.cells.clone(),
        exports: exports.clone(),
        slots: fragments
            .iter()
            .flat_map(|f| {
                f.environment
                    .direct_links
                    .iter()
                    .map(|(g, (slot, _))| (*slot, g.import_name()))
            })
            .collect(),
        ..Default::default()
    });
    let (core, sources) = fragments
        .split_first_mut()
        .ok_or_else(|| error("No Runtime image"))?;
    if core.wasm != bootstrap::shipped(Phase::Runtime)?.wasm {
        return Err(error("Expected the verified Runtime image"));
    }
    roots.cells.extend(exports);
    for fragment in sources
        .iter()
        .chain(schemas.iter())
        .filter(|f| f.pending.is_none())
    {
        imports(&fragment.wasm, &mut roots)?;
    }
    if sources.iter().any(|fragment| fragment.pending.is_some()) {
        super::link::emit_sources(sources, &roots, trace.as_mut())?;
        for fragment in sources.iter() {
            imports(&fragment.wasm, &mut roots)?;
        }
    }
    let mut ir = bootstrap::runtime_ir()?;
    let mut bootstrap_trace = trace.as_ref().map(|source| world::Trace {
        paths: vec![Some("suss.core".into())],
        explicit: source.explicit.clone(),
        ..Default::default()
    });
    world::retain(&mut ir, &roots, bootstrap_trace.as_mut())?;
    let raw = crate::portable::compile_ir(&ir)?;
    // Direct calls within the image still need their functions and slots,
    // but only consumers in other modules need exports for them.
    let wasm = super::optimize::rewrite_exports(&raw, |name| {
        let mut parts = name.split('.');
        let family = parts.next()?;
        let keep = match (family, parts.next().and_then(|n| n.parse().ok())) {
            ("link", Some(n)) => roots.links.contains(&n),
            ("slot", Some(n)) => roots.slots.contains(&n),
            _ => true,
        };
        keep.then(|| name.to_owned())
    })?;
    core.wasm = bootstrap::identify_image(Phase::Runtime, &wasm)?;
    // Each fragment carries a snapshot of the entire environment. Recompute
    // the union from actual uses, including the image's own surviving writes.
    // The bindings module adds its intrinsic and scheduler cells separately.
    imports(&core.wasm, &mut roots)?;
    for fragment in fragments.iter_mut().chain(schemas) {
        fragment
            .cells
            .retain(|cell| roots.cells.contains(&cell.import_name()));
    }
    if let (Some(report), Some(mut source), Some(core)) = (&link.report, trace, bootstrap_trace) {
        source.definitions.extend(core.definitions);
        report.record(source, fragments);
    }
    Ok(())
}
