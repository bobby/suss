//! Materialize per-instance resource identities with pinned upstream resolution.
use crate::{CompileError, CompileResult};
use std::collections::{BTreeMap, BTreeSet};
use wit_parser::{InterfaceId, Resolve, TypeDefKind, WorldId, WorldItem, WorldKey};

pub(super) fn select_import_identities(resolve: &mut Resolve, world: WorldId) -> CompileResult<()> {
    let mut providers = BTreeMap::<InterfaceId, (usize, bool)>::new();
    for (key, item) in &resolve.worlds[world].imports {
        let WorldItem::Interface { id, .. } = item else {
            continue;
        };
        if !resolve.interfaces[*id]
            .types
            .values()
            .any(|id| matches!(resolve.types[*id].kind, TypeDefKind::Resource))
        {
            continue;
        }
        let entry = providers.entry(*id).or_default();
        entry.0 += 1;
        entry.1 |= matches!(key, WorldKey::Interface(_));
    }
    if !providers.values().any(|(count, _)| *count > 1) {
        return Ok(());
    }
    // WIT `use` dependencies refer to the canonical interface import, never a
    // named alias. Without that canonical import, reexporting a repeated
    // resource schema cannot select one of its independent imported instances.
    let ambiguous = providers
        .iter()
        .filter_map(|(id, (count, canonical))| (*count > 1 && !canonical).then_some(*id))
        .collect::<BTreeSet<_>>();
    let mut exported = wit_parser::LiveTypes::default();
    for item in resolve.worlds[world].exports.values() {
        exported.add_world_item(resolve, item);
    }
    for id in exported.iter() {
        if matches!(resolve.types[id].kind, TypeDefKind::Resource)
            && matches!(resolve.types[id].owner, wit_parser::TypeOwner::Interface(owner) if ambiguous.contains(&owner))
        {
            return Err(CompileError::Unsupported(format!(
                "Exported WIT resource identity is ambiguous across named imported providers: {}",
                resolve.types[id].name.as_deref().unwrap_or("resource"),
            )));
        }
    }
    // Upstream nominalization deep-clones repeated interface/type graphs and
    // resolves their canonical dependencies. Apply it only to imports here:
    // exported members can deliberately reexport a selected imported identity
    // and must keep the identities validated by the export lifetime adapter.
    // This uses wit-parser 0.258.0's public binding-generator API, not a guessed
    // clone of its graph traversal (Apache-2.0 WITH LLVM-exception OR MIT).
    let exports = std::mem::take(&mut resolve.worlds[world].exports);
    resolve.generate_nominal_type_ids(world);
    resolve.worlds[world].exports = exports;
    Ok(())
}
