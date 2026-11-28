//! Initial supported resource domain. Keep untracked alias/lifetime paths gated.
use super::super::{Diagnostic, error};
use std::collections::BTreeSet;
use wit_parser::{
    FunctionKind, InterfaceId, Resolve, Type, TypeDefKind, TypeId, TypeOwner, WorldId, WorldItem,
};

pub(crate) struct Resource {
    pub id: TypeId,
    pub name: String,
}
pub(crate) struct Plan {
    pub resources: Vec<Resource>,
}
fn resource_id(resolve: &Resolve, mut id: TypeId) -> Option<TypeId> {
    for _ in 0..64 {
        match resolve.types[id].kind {
            TypeDefKind::Resource => return Some(id),
            TypeDefKind::Type(Type::Id(next)) => id = next,
            _ => return None,
        }
    }
    None
}
fn has_handle(resolve: &Resolve, ty: Type, own: Option<bool>) -> bool {
    let Type::Id(id) = ty else { return false };
    let mut live = wit_parser::LiveTypes::default();
    live.add_type_id(resolve, id);
    live.iter().any(|id| match resolve.types[id].kind {
        TypeDefKind::Handle(wit_parser::Handle::Own(_)) => own != Some(false),
        TypeDefKind::Handle(wit_parser::Handle::Borrow(_)) => own != Some(true),
        _ => false,
    })
}
impl Plan {
    pub fn selected(resolve: &Resolve, world: WorldId) -> Result<Option<Self>, Diagnostic> {
        let mut resources = Vec::new();
        let mut owners = BTreeSet::<InterfaceId>::new();
        let mut ids = BTreeSet::<TypeId>::new();
        let providers = resolve.worlds[world]
            .imports
            .values()
            .enumerate()
            .filter_map(|(position, item)| match item {
                WorldItem::Interface { id, .. } => Some((*id, position)),
                _ => None,
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        for (position, (key, item)) in resolve.worlds[world].imports.iter().enumerate() {
            let WorldItem::Interface { id, .. } = item else {
                continue;
            };
            let mut live = wit_parser::LiveTypes::default();
            live.add_interface(resolve, *id);
            let live_resources = live
                .iter()
                .filter(|id| matches!(resolve.types[*id].kind, TypeDefKind::Resource))
                .collect::<Vec<_>>();
            if live_resources.is_empty() {
                continue;
            }
            let declares_resource = live_resources
                .iter()
                .any(|resource| resolve.types[*resource].owner == TypeOwner::Interface(*id));
            if declares_resource && !owners.insert(*id) {
                return Err(error(
                    "Distinct aliases of a resource provider require contextual resource identities",
                ));
            }
            for resource in live_resources {
                if resolve.types[resource].owner != TypeOwner::Interface(*id) {
                    // A `use` reference has the identity and destructor of its
                    // actual owner. The consumer does not declare a resource.
                    let TypeOwner::Interface(owner) = resolve.types[resource].owner else {
                        return Err(error(
                            "Resource dependency needs its declared interface provider",
                        ));
                    };
                    if !providers.get(&owner).is_some_and(|owner| *owner < position) {
                        return Err(error("Resource dependency provider must precede its user"));
                    }
                    continue;
                }
                if ids.insert(resource) {
                    resources.push(Resource {
                        id: resource,
                        name: format!(
                            "{}#{}",
                            resolve.name_world_key(key),
                            resolve.types[resource]
                                .name
                                .as_deref()
                                .unwrap_or("resource")
                        ),
                    });
                }
            }
        }
        // Resource declarations in exported instances may alias a selected
        // imported type. Do not mistake a genuinely new resource definition
        // for an ordinary data schema (its standalone size is not meaningful).
        let mut exported = wit_parser::LiveTypes::default();
        for item in resolve.worlds[world].exports.values() {
            exported.add_world_item(resolve, item);
        }
        if exported
            .iter()
            .any(|id| matches!(resolve.types[id].kind, TypeDefKind::Resource) && !ids.contains(&id))
        {
            return Err(error(
                "Exported WIT resource requires a selected imported interface provider; guest-defined resources remain unimplemented",
            ));
        }
        if resources.is_empty() {
            return Ok(None);
        }
        let plan = Self { resources };
        for item in resolve.worlds[world].imports.values() {
            let funcs = match item {
                WorldItem::Function(function) => vec![function],
                WorldItem::Interface { id, .. } => {
                    resolve.interfaces[*id].functions.values().collect()
                }
                _ => continue,
            };
            for function in funcs {
                match function.kind {
                    FunctionKind::Freestanding => {}
                    FunctionKind::Constructor(id)
                    | FunctionKind::Method(id)
                    | FunctionKind::Static(id)
                        if plan.ordinal(resolve, id).is_some() => {}
                    _ => {
                        return Err(error(
                            "Asynchronous resource function lifetimes remain unimplemented",
                        ));
                    }
                }
                if function
                    .result
                    .is_some_and(|ty| has_handle(resolve, ty, Some(false)))
                {
                    return Err(error(
                        "Borrowed resource results require a scoped borrow adapter",
                    ));
                }
            }
        }
        for item in resolve.worlds[world].exports.values() {
            let funcs = match item {
                WorldItem::Function(function) => vec![function],
                WorldItem::Interface { id, .. } => {
                    resolve.interfaces[*id].functions.values().collect()
                }
                _ => continue,
            };
            for function in funcs {
                let owns = function
                    .params
                    .iter()
                    .any(|p| has_handle(resolve, p.ty, Some(true)));
                let borrows = plan.borrowed_parameters(resolve, function);
                let returns_owned = plan.owned_result(resolve, function);
                if function
                    .result
                    .is_some_and(|ty| has_handle(resolve, ty, Some(false)))
                    || (owns || borrows || returns_owned)
                        && !matches!(function.kind, FunctionKind::Freestanding)
                        && !plan.synchronous_member(resolve, function)
                {
                    return Err(error(
                        "Exported resource handles require call-scope ownership adapters",
                    ));
                }
            }
        }
        Ok(Some(plan))
    }
    pub fn owned_result(&self, resolve: &Resolve, function: &wit_parser::Function) -> bool {
        function
            .result
            .is_some_and(|ty| has_handle(resolve, ty, Some(true)))
    }
    pub fn synchronous_member(&self, resolve: &Resolve, function: &wit_parser::Function) -> bool {
        match function.kind {
            FunctionKind::Constructor(id) | FunctionKind::Method(id) | FunctionKind::Static(id) => {
                self.ordinal(resolve, id).is_some()
            }
            _ => false,
        }
    }
    pub fn borrowed_parameters(&self, resolve: &Resolve, function: &wit_parser::Function) -> bool {
        function
            .params
            .iter()
            .any(|p| has_handle(resolve, p.ty, Some(false)))
    }
    pub fn ordinal(&self, resolve: &Resolve, id: TypeId) -> Option<u32> {
        let id = resource_id(resolve, id)?;
        self.resources
            .iter()
            .position(|r| r.id == id)
            .map(|i| i as u32)
    }
    pub fn declaration(&self, resolve: &Resolve, id: TypeId) -> bool {
        self.ordinal(resolve, id).is_some()
    }
}
