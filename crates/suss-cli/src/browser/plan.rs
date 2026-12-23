//! Read the flat link order from our own AOT output. Never guess module names
//! or indices from a fixture. Reject new component constructs until supported.
use super::Files;
use serde_json::{Value, json};
use wasmparser::{
    CanonicalFunction as Canon, CanonicalOption as Opt, ComponentAlias, ComponentExternalKind,
    ComponentTypeRef, ExternalKind, Instance, Parser, Payload,
};

fn options(opts: &[Opt]) -> Result<Value, String> {
    let mut out = json!({});
    for opt in opts {
        match opt {
            Opt::Memory(i) => out["memory"] = json!(i),
            Opt::Realloc(i) => out["realloc"] = json!(i),
            Opt::PostReturn(i) => out["post"] = json!(i),
            Opt::UTF16 => out["utf16"] = json!(true),
            Opt::Async => out["async"] = json!(true),
            Opt::Callback(i) => out["callback"] = json!(i),
            _ => return Err(format!("Unsupported browser ABI option {opt:?}")),
        }
    }
    Ok(out)
}

fn canonical(f: Canon) -> Result<Value, String> {
    let intrinsic = match f {
        Canon::Lift {
            core_func_index,
            options: opts,
            ..
        } => return Ok(json!(["lift", core_func_index, options(&opts)?])),
        Canon::Lower {
            func_index,
            options: opts,
        } => return Ok(json!(["lower", func_index, options(&opts)?])),
        Canon::ContextGet { slot: 0, .. } => "context",
        Canon::ContextSet { slot: 0, .. } => "setContext",
        Canon::WaitableJoin => "join",
        Canon::WaitableSetNew => "newSet",
        Canon::WaitableSetDrop => "dropSet",
        Canon::SubtaskDrop => "drop",
        Canon::SubtaskCancel { async_: true } => "cancel",
        Canon::TaskReturn { options: opts, .. } => return Ok(json!(["return", options(&opts)?])),
        Canon::TaskCancel => "cancelTask",
        // Only private unit wake signals. The world check rejects public
        // future types before constructing this plan.
        Canon::FutureNew { .. } => "wakePair",
        Canon::FutureRead { .. } => "wakeRead",
        Canon::FutureWrite { .. } => "wakeWrite",
        Canon::FutureCancelRead { .. } => "wakeCancel",
        Canon::FutureDropReadable { .. } | Canon::FutureDropWritable { .. } => "drop",
        _ => return Err(format!("Unsupported browser canonical operation {f:?}")),
    };
    Ok(json!(["intrinsic", intrinsic]))
}

pub(super) fn extract(bytes: &[u8], files: &mut Files) -> Result<(Value, Option<String>), String> {
    let mut optimization = None;
    let mut links = Vec::new();
    let mut modules = 0;
    let mut inside_core = false;
    let malformed = |e: wasmparser::BinaryReaderError| e.to_string();
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(malformed)?;
        if inside_core {
            inside_core = !matches!(payload, Payload::End(_));
            continue;
        }
        match payload {
            Payload::ModuleSection {
                unchecked_range, ..
            } => {
                let file = format!("core-{modules}.wasm");
                files.insert(
                    file.clone(),
                    bytes[unchecked_range.start as usize..unchecked_range.end as usize].to_vec(),
                );
                links.push(json!(["module", file]));
                modules += 1;
                inside_core = true;
            }
            Payload::InstanceSection(section) => {
                for item in section {
                    links.push(match item.map_err(malformed)? {
                        Instance::Instantiate { module_index, args } => {
                            let args: Vec<_> = args.iter().map(|a| (a.name, a.index)).collect();
                            json!(["instance", module_index, args])
                        }
                        Instance::FromExports(exports) => {
                            let mut args = Vec::new();
                            for e in exports.iter() {
                                if e.kind != ExternalKind::Func {
                                    return Err(format!("Unsupported browser core export {e:?}"));
                                }
                                args.push((e.name, e.index));
                            }
                            json!(["functions", args])
                        }
                    });
                }
            }
            Payload::ComponentImportSection(section) => {
                for item in section {
                    let import = item.map_err(malformed)?;
                    links.push(match import.ty {
                        ComponentTypeRef::Instance(_) => json!(["interface", import.name.name]),
                        ComponentTypeRef::Func(_) => json!(["host", import.name.name]),
                        ComponentTypeRef::Type(_) => continue,
                        _ => return Err(format!("Unsupported browser import {import:?}")),
                    });
                }
            }
            Payload::ComponentAliasSection(section) => {
                for item in section {
                    links.push(match item.map_err(malformed)? {
                        ComponentAlias::CoreInstanceExport {
                            kind,
                            instance_index,
                            name,
                        } => {
                            let space = match kind {
                                ExternalKind::Func => "function",
                                ExternalKind::Memory => "memory",
                                _ => return Err(format!("Unsupported browser alias {kind:?}")),
                            };
                            json!([space, instance_index, name])
                        }
                        ComponentAlias::InstanceExport {
                            kind: ComponentExternalKind::Func,
                            instance_index,
                            name,
                        } => json!(["method", instance_index, name]),
                        ComponentAlias::InstanceExport {
                            kind: ComponentExternalKind::Type,
                            ..
                        } => continue,
                        alias => return Err(format!("Unsupported browser alias {alias:?}")),
                    });
                }
            }
            Payload::ComponentCanonicalSection(section) => {
                for item in section {
                    links.push(canonical(item.map_err(malformed)?)?);
                }
            }
            Payload::ComponentExportSection(section) => {
                for item in section {
                    let e = item.map_err(malformed)?;
                    match e.kind {
                        ComponentExternalKind::Func => {
                            links.push(json!(["export", e.index, e.name.name]))
                        }
                        ComponentExternalKind::Type => (),
                        _ => return Err(format!("Unsupported browser export {e:?}")),
                    }
                }
            }
            Payload::ComponentInstanceSection(s) if s.count() == 0 => (),
            Payload::CustomSection(s) if s.name() == suss_compile::portable::aot::optimize::BROWSER_OPTIMIZATION => {
                optimization = Some(std::str::from_utf8(s.data()).map_err(|e| e.to_string())?.to_owned());
            }
            Payload::Version { .. }
            | Payload::End(_)
            | Payload::CustomSection(_)
            | Payload::ComponentTypeSection(_)
            | Payload::CoreTypeSection(_) => (),
            other => return Err(format!("Unsupported browser component structure {other:?}")),
        }
    }
    Ok((json!(links), optimization))
}
