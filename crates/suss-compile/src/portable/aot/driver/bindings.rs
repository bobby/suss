//! Materialize a single set of source definitions for the selected world.
//! Each adapter (including endpoints) looks up the same resolved declaration.
use super::*;
use std::collections::BTreeMap;
use suss_reader::forms::Kind;
use wit_parser::{LiveTypes, Resolve, TypeDefKind, TypeOwner, WorldId};

const WIT: &str = "suss.wit";
const RESULT: &str = "suss.result";

fn invalid(message: String) -> SessionError {
    SessionError::Compile(portable::Diagnostic {
        message,
        span: 0..0,
    })
}

fn module(namespace: &str, source: String) -> Result<SourceInput, SessionError> {
    Ok(SourceInput {
        forms: read_script_forms(&source)?,
        source,
        namespace: Some(namespace.into()),
        path: None,
    })
}

fn class(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut part = part.to_owned();
            part[..1].make_ascii_uppercase();
            part
        })
        .collect()
}

// WIT identifiers contain no underscores. Encode package/version punctuation
// injectively so neither traversal order nor arena indices leak into names.
fn escaped(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b == b'-' {
                (b as char).to_string()
            } else {
                format!("_{b:02x}")
            }
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Bindings {
    pub modules: Vec<SourceInput>,
    pub records: BTreeMap<usize, String>,
}

pub(super) fn select(
    inputs: &[SourceInput],
    paths: &[PathBuf],
    imports: &[Symbol],
    resolve: &Resolve,
    world: WorldId,
) -> Result<Bindings, SessionError> {
    let mut bindings = Bindings::default();
    // Load only libraries needed by this world or explicitly used by the
    // program. Requires are ordinary library imports, never codec selectors.
    let mut types = LiveTypes::default();
    types.add_world(resolve, world);
    let mut needs_result = false;
    let mut needs_wit = false;
    for id in types.iter() {
        match resolve.types[id].kind {
            TypeDefKind::Result(_) => needs_result = true,
            TypeDefKind::Record(_) => needs_wit = true,
            TypeDefKind::Option(mut ty) => {
                while let wit_parser::Type::Id(child) = ty {
                    match resolve.types[child].kind {
                        TypeDefKind::Type(next) => ty = next,
                        TypeDefKind::Option(_) => {
                            needs_wit = true;
                            break;
                        }
                        _ => break,
                    }
                }
            }
            _ => {}
        }
    }
    for input in inputs {
        if let Ok(Some((_, _, deps))) =
            portable::source::input_header_with_macros(&input.forms, true)
        {
            needs_wit |= deps.iter().any(|(name, _)| name == WIT);
            needs_result |= deps.iter().any(|(name, _)| name == RESULT);
        }
    }
    if !needs_wit && !needs_result {
        return Ok(bindings);
    }
    for ns in [RESULT, WIT] {
        if imports.iter().any(|s| s.namespace.as_deref() == Some(ns))
            || portable::resolve::locate_source_if_present(ns, paths, 0..0)
                .map_err(SessionError::Compile)?
                .is_some()
            || inputs
                .iter()
                .any(|input| input.namespace.as_deref() == Some(ns))
        {
            return Err(invalid(format!(
                "Generated WIT namespace {ns} conflicts with a source or import"
            )));
        }
    }
    if needs_result {
        bindings
            .modules
            .push(module(RESULT, include_str!("result.sus").into())?);
    }
    if !needs_wit {
        return Ok(bindings);
    }
    let mut source = include_str!("wit.sus").to_owned();
    let mut by_name = BTreeMap::<String, Vec<_>>::new();
    for id in types.iter() {
        let ty = &resolve.types[id];
        if matches!(ty.kind, TypeDefKind::Record(_)) {
            let name = ty
                .name
                .as_deref()
                .ok_or_else(|| invalid("Unnamed WIT record".into()))?;
            by_name.entry(class(name)).or_default().push(id);
        }
    }
    for (short, ids) in by_name {
        for &id in &ids {
            let ty = &resolve.types[id];
            let TypeDefKind::Record(record) = &ty.kind else {
                unreachable!()
            };
            let name = if ids.len() == 1 && short != "Present" {
                short.clone()
            } else {
                let owner = match ty.owner {
                    TypeOwner::World(w) => format!("world-{}", resolve.worlds[w].name),
                    TypeOwner::Interface(i) => resolve
                        .id_of(i)
                        .or_else(|| {
                            let w = &resolve.worlds[world];
                            w.imports.iter().chain(&w.exports).find_map(|(key, item)| {
                                matches!(item,wit_parser::WorldItem::Interface{id,..} if *id==i)
                                    .then(|| format!("interface-{}", resolve.name_world_key(key)))
                            })
                        })
                        .ok_or_else(|| invalid(format!("Unnamed owner for {short}")))?,
                    TypeOwner::None => return Err(invalid(format!("No owner for {short}"))),
                };
                format!(
                    "{short}__{}__{}",
                    escaped(&owner),
                    ty.name.as_ref().unwrap()
                )
            };
            let fields = record
                .fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>();
            source.push_str(&format!("\n(defrecord {name} [{}])\n", fields.join(" ")));
            bindings.records.insert(id.index(), name);
        }
    }
    let mut library = module(WIT, source)?;
    // WIT field identifiers are symbols even when their spelling normally
    // reads as a Suss literal. Keep the original identifier and source span.
    for form in library.forms.iter_mut().rev().take(bindings.records.len()) {
        let Kind::List(items) = &mut form.kind else {
            unreachable!()
        };
        let Kind::Vector(fields) = &mut items[2].kind else {
            unreachable!()
        };
        for field in fields {
            field.kind = Kind::Symbol(Symbol::new(&library.source[field.span.clone()]));
        }
    }
    bindings.modules.push(library);
    Ok(bindings)
}
