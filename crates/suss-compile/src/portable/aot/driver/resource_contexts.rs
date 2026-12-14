//! Materialize per-instance resource identities with pinned upstream resolution.
use crate::{CompileError, CompileResult};
use std::collections::{BTreeMap, BTreeSet};
use wit_parser::{
    InterfaceId, LiveTypes, Resolve, TypeDefKind, TypeOwner, WorldId, WorldItem, WorldKey,
};

/// Give repeated local definitions independent nominal graphs while retaining
/// imported resource identities and the canonical owners of `use` dependencies.
pub(super) fn select_export_identities(resolve: &mut Resolve, world: WorldId) {
    let mut imported = LiveTypes::default();
    for item in resolve.worlds[world].imports.values() {
        imported.add_world_item(resolve, item);
    }
    let imported_resources = imported
        .iter()
        .filter(|id| matches!(resolve.types[*id].kind, TypeDefKind::Resource))
        .collect::<BTreeSet<_>>();
    let mut definitions = BTreeMap::<InterfaceId, usize>::new();
    let mut selected = Vec::new();
    for (key, item) in &resolve.worlds[world].exports {
        let WorldItem::Interface { id, .. } = item else {
            continue;
        };
        let mut live = LiveTypes::default();
        live.add_interface(resolve, *id);
        let local = live
            .iter()
            .filter(|ty| {
                matches!(resolve.types[*ty].kind, TypeDefKind::Resource)
                    && !imported_resources.contains(ty)
            })
            .collect::<Vec<_>>();
        if !local.is_empty() {
            selected.push(key.clone());
        }
        if local
            .iter()
            .any(|ty| resolve.types[*ty].owner == TypeOwner::Interface(*id))
        {
            *definitions.entry(*id).or_default() += 1;
        }
    }
    if !definitions.values().any(|count| *count > 1) {
        return;
    }

    // A binding-generator view makes the selected definitions independent
    // provider instances. Retain canonical interfaces as dependency providers,
    // including imported resources which must never become local definitions.
    // Named actual imports stay out of this view: their contexts were selected
    // already and normalizing them again would invalidate existing reexports.
    let mut view = resolve.clone();
    let mut providers = resolve.worlds[world].clone();
    providers.package = None;
    providers.name = "suss-local-resource-export-contexts".into();
    providers.imports.clear();
    providers.exports.clear();
    for (key, item) in resolve.worlds[world]
        .imports
        .iter()
        .chain(&resolve.worlds[world].exports)
    {
        if matches!(key, WorldKey::Interface(_)) && matches!(item, WorldItem::Interface { .. }) {
            providers.imports.insert(key.clone(), item.clone());
        }
    }
    for key in &selected {
        providers
            .imports
            .insert(key.clone(), resolve.worlds[world].exports[key].clone());
    }
    let provider_world = view.worlds.alloc(providers);
    // Public wit-parser 0.258.0 API (Apache-2.0 WITH LLVM-exception OR MIT).
    // It clones complete interface/type graphs and resolves canonical `use`
    // dependencies; Suss does not reimplement that upstream graph traversal.
    view.generate_nominal_type_ids(provider_world);
    for key in selected {
        resolve.worlds[world].exports.insert(
            key.clone(),
            view.worlds[provider_world].imports[&key].clone(),
        );
    }
    // Only interface/type arenas and the selected export items are materialized.
    // Actual worlds, imports, package membership and export names stay intact;
    // no types in this view are owned by its temporary world.
    resolve.types = view.types;
    resolve.interfaces = view.interfaces;
    resolve.assert_valid();
}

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
