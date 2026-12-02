//! Selected typed-future declarations and their canonical payload restrictions.
//!
//! A future can retain its payload beyond the call that transfers the endpoint.
//! A borrowed resource view cannot acquire that lifetime. Check the complete
//! selected graph, including unused declarations, before Source Macro effects.
use super::{Diagnostic, error};
use wit_parser::{Handle, LiveTypes, Resolve, Type, TypeDefKind, WorldId};

pub(crate) fn validate_selected(resolve: &Resolve, world: WorldId) -> Result<(), Diagnostic> {
    let mut selected = LiveTypes::default();
    selected.add_world(resolve, world);
    for id in selected.iter() {
        let TypeDefKind::Future(Some(Type::Id(payload))) = resolve.types[id].kind else {
            continue;
        };
        let mut reachable = LiveTypes::default();
        reachable.add_type_id(resolve, payload);
        if reachable.iter().any(|id| {
            matches!(
                resolve.types[id].kind,
                TypeDefKind::Handle(Handle::Borrow(_))
            )
        }) {
            return Err(error(
                "WIT future payloads cannot retain borrowed resource views",
            ));
        }
    }
    Ok(())
}
