//! Count entries to the real import-frame allocator, independently of net memory.
//! Test-only: append a private global/getter and four instructions at function
//! entry. All original instructions and all other modules stay unchanged.
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};

fn read_u32(bytes: &[u8], offset: &mut usize) -> u32 {
    let mut value = 0;
    let mut shift = 0;
    loop {
        let byte = bytes[*offset];
        *offset += 1;
        value |= u32::from(byte & 127) << shift;
        if byte < 128 {
            return value;
        }
        shift += 7;
        assert!(shift < 35);
    }
}
fn write_u32(mut value: u32, bytes: &mut Vec<u8>) {
    loop {
        let byte = (value & 127) as u8;
        value >>= 7;
        bytes.push(byte | if value > 0 { 128 } else { 0 });
        if value == 0 {
            return;
        }
    }
}
fn append_entry(original: &[u8], entry: &[u8]) -> Vec<u8> {
    let mut offset = 0;
    let count = read_u32(original, &mut offset);
    let mut result = Vec::new();
    write_u32(count + 1, &mut result);
    result.extend_from_slice(&original[offset..]);
    result.extend_from_slice(entry);
    result
}

fn counted_module(bytes: &[u8], entry: &str) -> Vec<u8> {
    let (mut type_count, mut imports, mut imported_globals, mut functions, mut globals) =
        (0, 0, 0, 0, 0);
    let mut allocate = None;
    let mut bodies = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::TypeSection(section) => {
                for group in section {
                    type_count += group.unwrap().types().len() as u32;
                }
            }
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    match import.unwrap().ty {
                        wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_) => {
                            imports += 1
                        }
                        wasmparser::TypeRef::Global(_) => imported_globals += 1,
                        _ => (),
                    }
                }
            }
            Payload::FunctionSection(section) => functions = section.count(),
            Payload::GlobalSection(section) => globals = section.count(),
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.unwrap();
                    if export.name == entry {
                        assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                        assert!(allocate.replace(export.index).is_none());
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                let operators = usize::try_from(
                    body.get_operators_reader().unwrap().original_position() - range.start,
                )
                .unwrap();
                bodies.push((
                    bytes[usize::try_from(range.start).unwrap()
                        ..usize::try_from(range.end).unwrap()]
                        .to_vec(),
                    operators,
                ));
            }
            _ => (),
        }
    }
    assert_eq!(bodies.len(), functions as usize);
    let target = (allocate.unwrap() - imports) as usize;
    let counter = imported_globals + globals;
    let mut prefix = Vec::new();
    for op in [
        Instruction::GlobalGet(counter),
        Instruction::I64Const(1),
        Instruction::I64Add,
        Instruction::GlobalSet(counter),
    ] {
        op.encode(&mut prefix);
    }
    let (body, operators) = &bodies[target];
    let mut counted = body[..*operators].to_vec();
    counted.extend_from_slice(&prefix);
    counted.extend_from_slice(&body[*operators..]);
    assert_eq!(&counted[*operators + prefix.len()..], &body[*operators..]);
    let mut code = Vec::new();
    write_u32(functions + 1, &mut code);
    for (index, (body, _)) in bodies.iter().enumerate() {
        let body = if index == target { &counted } else { body };
        write_u32(body.len() as u32, &mut code);
        code.extend_from_slice(body);
    }
    let mut getter = vec![0];
    Instruction::GlobalGet(counter).encode(&mut getter);
    getter.push(0x0b);
    write_u32(getter.len() as u32, &mut code);
    code.extend_from_slice(&getter);
    let mut function_type = Vec::new();
    write_u32(type_count, &mut function_type);
    let mut export = Vec::new();
    let name = b"test.import-allocation-attempts";
    write_u32(name.len() as u32, &mut export);
    export.extend_from_slice(name);
    export.push(0);
    write_u32(imports + functions, &mut export);
    let mut result = Module::new();
    let mut offset = 8;
    while offset < bytes.len() {
        let id = bytes[offset];
        offset += 1;
        let length = read_u32(bytes, &mut offset) as usize;
        let original = &bytes[offset..offset + length];
        offset += length;
        let replacement = match id {
            1 => Some(append_entry(original, &[0x60, 0, 1, 0x7e])),
            3 => Some(append_entry(original, &function_type)),
            6 => Some(append_entry(original, &[0x7e, 1, 0x42, 0, 0x0b])),
            7 => Some(append_entry(original, &export)),
            10 => Some(code.clone()),
            _ => None,
        };
        result.section(&RawSection {
            id,
            data: replacement.as_deref().unwrap_or(original),
        });
    }
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}

pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    instrument_impl(
        bytes,
        None,
        "import-allocation-attempts",
        "allocate-arguments",
    )
}
/// Select one actual codec module by its WIT callable ordinal. Separate named
/// getters distinguish per-provider allocation attempts from aggregate memory.
pub fn instrument_import(bytes: &[u8], ordinal: usize, export: &str) -> Vec<u8> {
    instrument_impl(bytes, Some(ordinal), export, "allocate-arguments")
}
/// Count actual calls to the shared canonical allocator, including synchronous
/// transfer allocations. This is not an invoker-entry or net-memory counter.
pub fn instrument_canonical_allocator(bytes: &[u8]) -> Vec<u8> {
    instrument_impl(bytes, None, "canonical-allocation-attempts", "cabi_realloc")
}
fn instrument_impl(bytes: &[u8], ordinal: Option<usize>, export: &str, entry: &str) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
    let (mut target_module, mut target_instance) = (None, None);
    let mut matching_modules = 0;
    let mut component = Component::new();
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            let mut replacement = None;
            if let Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                let module = &bytes[unchecked_range.start as usize..unchecked_range.end as usize];
                let mut selected = false;
                for payload in Parser::new(0).parse_all(module) {
                    if let Payload::ExportSection(section) = payload.unwrap() {
                        for export in section {
                            if export.unwrap().name == entry {
                                selected = true;
                            }
                        }
                    }
                }
                if selected {
                    if matching_modules == ordinal.unwrap_or(0) {
                        assert!(target_module.replace(modules).is_none());
                        replacement = Some(counted_module(module, entry));
                    }
                    matching_modules += 1;
                }
                modules += 1;
            }
            if let Payload::InstanceSection(section) = &payload {
                for instance in section.clone() {
                    if let Instance::Instantiate { module_index, .. } = instance.unwrap() {
                        if Some(module_index) == target_module {
                            assert!(target_instance.replace(instances).is_none());
                        }
                    }
                    instances += 1;
                }
            }
            if let Some((id, range)) = payload.as_section() {
                component.section(&RawSection {
                    id,
                    data: replacement
                        .as_deref()
                        .unwrap_or(&bytes[range.start as usize..range.end as usize]),
                });
            }
        }
        match payload {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    if ordinal.is_none() {
        assert_eq!(
            matching_modules, 1,
            "allocator observer requires exactly one selected module"
        );
    }
    assert_eq!(modules, counts.module_count());
    assert_eq!(instances, counts.core_instance_count());
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::CoreInstanceExport {
        instance: target_instance.unwrap(),
        kind: ExportKind::Func,
        name: "test.import-allocation-attempts",
    });
    component.section(&aliases);
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::U64.into()));
    component.section(&types);
    let mut canonical = CanonicalFunctionSection::new();
    canonical.lift(counts.function_count(), counts.component_type_count(), []);
    component.section(&canonical);
    let mut exports = ComponentExportSection::new();
    exports.export(
        export,
        ComponentExportKind::Func,
        counts.component_function_count(),
        None,
    );
    component.section(&exports);
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}

/// Test-only real VM trap after recursive returned-data FREE completes, while
/// argument buffers/frame remain owned. All original instructions are retained.
pub fn trap_after_returned_data_free(bytes: &[u8]) -> (Vec<u8>, u32) {
    trap_impl(bytes, None)
}
/// Inject into one actual import codec while leaving its siblings untouched.
pub fn trap_import_returned_data_free(bytes: &[u8], ordinal: usize) -> (Vec<u8>, u32) {
    trap_impl(bytes, Some(ordinal))
}
fn trap_impl(bytes: &[u8], ordinal: Option<usize>) -> (Vec<u8>, u32) {
    fn patch(module: &[u8]) -> (Vec<u8>, u32) {
        let (mut imports, mut release) = (0, None);
        let mut bodies = Vec::new();
        for payload in Parser::new(0).parse_all(module) {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        if matches!(
                            import.unwrap().ty,
                            wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                        ) {
                            imports += 1;
                        }
                    }
                }
                Payload::ExportSection(section) => {
                    for export in section {
                        let export = export.unwrap();
                        if export.name == "release" {
                            assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                            release = Some(export.index);
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let range = body.range();
                    let mut operators = body.get_operators_reader().unwrap();
                    let mut first_call_end = None;
                    let mut old_traps = 0;
                    while !operators.eof() {
                        match operators.read().unwrap() {
                            wasmparser::Operator::Call { function_index }
                                if first_call_end.is_none() =>
                            {
                                first_call_end = Some((
                                    usize::try_from(operators.original_position() - range.start)
                                        .unwrap(),
                                    function_index,
                                ));
                            }
                            wasmparser::Operator::Unreachable => old_traps += 1,
                            _ => (),
                        }
                    }
                    bodies.push((
                        module[range.start as usize..range.end as usize].to_vec(),
                        first_call_end,
                        old_traps,
                    ));
                }
                _ => (),
            }
        }
        let release = release.unwrap();
        let target = (release - imports) as usize;
        assert_eq!(
            bodies[target].2, 0,
            "unmodified data release has no direct VM trap"
        );
        let (after_free, free_function) = bodies[target].1.unwrap();
        assert!(
            free_function >= imports,
            "first call recursively frees the returned value, not an imported builtin"
        );
        let mut code = Vec::new();
        write_u32(bodies.len() as u32, &mut code);
        for (index, (body, _, _)) in bodies.iter().enumerate() {
            if index == target {
                write_u32(body.len() as u32 + 1, &mut code);
                code.extend_from_slice(&body[..after_free]);
                code.push(0x00);
                code.extend_from_slice(&body[after_free..]);
            } else {
                write_u32(body.len() as u32, &mut code);
                code.extend_from_slice(body);
            }
        }
        let mut result = Module::new();
        let mut offset = 8;
        while offset < module.len() {
            let id = module[offset];
            offset += 1;
            let length = read_u32(module, &mut offset) as usize;
            let payload = &module[offset..offset + length];
            offset += length;
            result.section(&RawSection {
                id,
                data: if id == 10 { &code } else { payload },
            });
        }
        let bytes = result.finish();
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        (bytes, release)
    }
    let mut depth = 0;
    let mut selected = None;
    let mut matching_modules = 0;
    let mut component = Component::new();
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            let mut replacement = None;
            if let Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                let module = &bytes[unchecked_range.start as usize..unchecked_range.end as usize];
                let mut codec = false;
                for payload in Parser::new(0).parse_all(module) {
                    if let Payload::ExportSection(exports) = payload.unwrap() {
                        for export in exports {
                            if export.unwrap().name == "allocate-arguments" {
                                codec = true;
                            }
                        }
                    }
                }
                if codec {
                    if matching_modules == ordinal.unwrap_or(0) {
                        let (patched, function) = patch(module);
                        assert!(selected.replace(function).is_none());
                        replacement = Some(patched);
                    }
                    matching_modules += 1;
                }
            }
            if let Some((id, range)) = payload.as_section() {
                component.section(&RawSection {
                    id,
                    data: replacement
                        .as_deref()
                        .unwrap_or(&bytes[range.start as usize..range.end as usize]),
                });
            }
        }
        match payload {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    if ordinal.is_none() {
        assert_eq!(
            matching_modules, 1,
            "legacy fault injection requires one import"
        );
    }
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    (bytes, selected.unwrap())
}
