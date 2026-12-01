//! Append-only, read-only aliases of actual wake-channel and driver roots.
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};
pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let mut chosen = Vec::new();
    let mut targets = Vec::new();
    let (mut depth, mut module, mut instance) = (0, 0, 0);
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::Version { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ModuleSection {
                unchecked_range, ..
            } if depth == 1 => {
                for payload in Parser::new(0)
                    .parse_all(&bytes[unchecked_range.start as usize..unchecked_range.end as usize])
                {
                    if let Payload::ExportSection(exports) = payload.unwrap() {
                        for export in exports {
                            let export = export.unwrap();
                            if ["suss.async.wake-stats", "suss.async.retirement-stats"]
                                .contains(&export.name)
                            {
                                assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                                chosen.push((module, export.name.to_owned()));
                            }
                        }
                    }
                }
                module += 1;
            }
            Payload::InstanceSection(instances) if depth == 1 => {
                for entry in instances {
                    if let Instance::Instantiate { module_index, .. } = entry.unwrap() {
                        for (module, name) in &chosen {
                            if *module == module_index {
                                targets.push((instance, name.clone()));
                            }
                        }
                    }
                    instance += 1;
                }
            }
            _ => (),
        }
    }
    assert_eq!(
        targets.len(),
        2,
        "one shared wake registry and one async driver"
    );
    let mut result = bytes.to_vec();
    let mut aliases = ComponentAliasSection::new();
    let mut types = ComponentTypeSection::new();
    let mut canonical = CanonicalFunctionSection::new();
    let mut exports = ComponentExportSection::new();
    for (index, (instance, name)) in targets.iter().enumerate() {
        aliases.alias(Alias::CoreInstanceExport {
            instance: *instance,
            kind: ExportKind::Func,
            name,
        });
        types
            .function()
            .params([] as [(&str, ComponentValType); 0])
            .result(Some(PrimitiveValType::U32.into()));
        canonical.lift(
            counts.function_count() + index as u32,
            counts.component_type_count() + index as u32,
            [],
        );
        exports.export(
            if name == "suss.async.wake-stats" {
                "wake-stats"
            } else {
                "driver-stats"
            },
            ComponentExportKind::Func,
            counts.component_function_count() + index as u32,
            None,
        );
    }
    aliases.append_to_component(&mut result);
    types.append_to_component(&mut result);
    canonical.append_to_component(&mut result);
    exports.append_to_component(&mut result);
    assert!(result.starts_with(bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    result
}
