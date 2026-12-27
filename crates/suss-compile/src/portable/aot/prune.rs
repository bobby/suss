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
    let (core, sources) = fragments
        .split_first_mut()
        .ok_or_else(|| error("No Runtime image"))?;
    if core.wasm != bootstrap::shipped(Phase::Runtime)?.wasm {
        return Err(error("Expected the verified Runtime image"));
    }
    roots.cells.extend(mapped.map(Global::import_name));
    for fragment in sources
        .iter()
        .chain(schemas.iter())
        .filter(|f| f.pending.is_none())
    {
        imports(&fragment.wasm, &mut roots)?;
    }
    if sources.iter().any(|fragment| fragment.pending.is_some()) {
        super::link::emit_sources(sources, &roots)?;
        for fragment in sources.iter() {
            imports(&fragment.wasm, &mut roots)?;
        }
    }
    let mut ir = bootstrap::runtime_ir()?;
    world::retain(&mut ir, &roots)?;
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
    Ok(())
}
