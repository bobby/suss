//! Link-time specialization of the verified Runtime bootstrap. The rest of
//! the world, including generated WIT schemas, is opaque executable code.
//! Retain every import it could call, even from a dormant callback.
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
    schemas: &[PreparedFragment],
    mapped: impl Iterator<Item = &'a Global>,
) -> Result<(), Diagnostic> {
    let (core, sources) = fragments
        .split_first_mut()
        .ok_or_else(|| error("No Runtime image"))?;
    if core.wasm != bootstrap::shipped(Phase::Runtime)?.wasm {
        return Err(error("Expected the verified Runtime image"));
    }
    let mut roots = world::Roots::default();
    roots.cells.extend(mapped.map(Global::import_name));
    for fragment in sources.iter().chain(schemas) {
        imports(&fragment.wasm, &mut roots)?;
    }
    let mut ir = bootstrap::runtime_ir()?;
    world::retain(&mut ir, &roots)?;
    core.wasm = bootstrap::emit_image(Phase::Runtime, &ir)?;
    Ok(())
}
