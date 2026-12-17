//! Test-only alias of the Runtime's read-only imported-result lease observation.
//! No original bytes or public imports change; the exact input is a prefix.
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};

pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    alias(bytes, "suss.async.owned-result-stats", "owned-result-stats")
}

pub fn with_scopes(bytes: &[u8]) -> Vec<u8> {
    alias(
        &instrument(bytes),
        "suss.async.task-scope-stats",
        "task-scope-stats",
    )
}

fn alias(bytes: &[u8], name: &str, export: &str) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
    let (mut runtime, mut instance) = (None, None);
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
                            if export.name == name {
                                assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                                assert!(
                                    runtime.replace(modules).is_none(),
                                    "unique Runtime observation"
                                );
                            }
                        }
                    }
                }
                modules += 1;
            }
            Payload::InstanceSection(section) if depth == 1 => {
                for item in section {
                    if let Instance::Instantiate { module_index, .. } = item.unwrap() {
                        if Some(module_index) == runtime {
                            assert!(instance.replace(instances).is_none(), "one shared Runtime");
                        }
                    }
                    instances += 1;
                }
            }
            _ => (),
        }
    }
    assert_eq!(modules, counts.module_count());
    assert_eq!(instances, counts.core_instance_count());
    let mut result = bytes.to_vec();
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::CoreInstanceExport {
        instance: instance.expect("private imported-result lease observation"),
        kind: ExportKind::Func,
        name,
    });
    aliases.append_to_component(&mut result);
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::U64.into()));
    types.append_to_component(&mut result);
    let mut canonical = CanonicalFunctionSection::new();
    canonical.lift(counts.function_count(), counts.component_type_count(), []);
    canonical.append_to_component(&mut result);
    let mut exports = ComponentExportSection::new();
    exports.export(
        export,
        ComponentExportKind::Func,
        counts.component_function_count(),
        None,
    );
    exports.append_to_component(&mut result);
    assert!(result.starts_with(bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    result
}
