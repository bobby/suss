//! Append-only aliases of private read-only async ownership observations.
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};

pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let names = ["suss.async.ownership-stats", "suss.async.retirement-stats"];
    let mut selected_modules = [Vec::new(), Vec::new()];
    let mut selected_instances = [Vec::new(), Vec::new()];
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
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
                            for (index, name) in names.iter().enumerate() {
                                if export.name == *name {
                                    assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                                    selected_modules[index].push(modules);
                                }
                            }
                        }
                    }
                }
                modules += 1;
            }
            Payload::InstanceSection(section) if depth == 1 => {
                for instance in section {
                    if let Instance::Instantiate { module_index, .. } = instance.unwrap() {
                        for (index, module) in selected_modules.iter().enumerate() {
                            if module.contains(&module_index) {
                                selected_instances[index].push(instances);
                            }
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
    assert_eq!(
        selected_instances[0].len(),
        1,
        "one shared ownership journal observation"
    );
    assert!(
        !selected_instances[1].is_empty(),
        "private driver observations"
    );
    for (index, name) in names.iter().enumerate() {
        for instance in &selected_instances[index] {
            aliases.alias(Alias::CoreInstanceExport {
                instance: *instance,
                kind: ExportKind::Func,
                name,
            });
        }
    }
    aliases.append_to_component(&mut result);
    let mut types = ComponentTypeSection::new();
    for ty in std::iter::once(PrimitiveValType::U64).chain(std::iter::repeat_n(
        PrimitiveValType::U32,
        selected_instances[1].len(),
    )) {
        types
            .function()
            .params([] as [(&str, ComponentValType); 0])
            .result(Some(ty.into()));
    }
    types.append_to_component(&mut result);
    let mut canonical = CanonicalFunctionSection::new();
    let mut exports = ComponentExportSection::new();
    let public_names = std::iter::once("async-ownership-stats".to_owned()).chain(
        (0..selected_instances[1].len()).map(|i| {
            if i == 0 {
                "async-retirement-stats".to_owned()
            } else {
                format!("async-retirement-stats-{i}")
            }
        }),
    );
    for (index, name) in public_names.enumerate() {
        canonical.lift(
            counts.function_count() + index as u32,
            counts.component_type_count() + index as u32,
            [],
        );
        exports.export(
            &name,
            ComponentExportKind::Func,
            counts.component_function_count() + index as u32,
            None,
        );
    }
    canonical.append_to_component(&mut result);
    exports.append_to_component(&mut result);
    assert!(result.starts_with(bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    result
}
