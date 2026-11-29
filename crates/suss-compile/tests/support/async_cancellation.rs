//! Shared canonical cancellation caller and production-callback witness.
pub fn event6_witness_component(generated: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(generated)
        .unwrap();
    let counts = validated.as_ref();
    let mut lifted = None;
    let mut run_function = None;
    let mut sections = Vec::new();
    let mut depth = 0;
    for payload in wasmparser::Parser::new(0).parse_all(generated) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let wasmparser::Payload::ComponentExportSection(section) = &payload {
                for export in section.clone() {
                    let export = export.unwrap();
                    if export.name.name == "run" {
                        assert_eq!(export.kind, wasmparser::ComponentExternalKind::Func);
                        assert!(run_function.replace(export.index).is_none());
                    }
                }
            }
            if let wasmparser::Payload::ComponentCanonicalSection(section) = &payload {
                for function in section.clone() {
                    if let wasmparser::CanonicalFunction::Lift {
                        core_func_index,
                        type_index,
                        options,
                    } = function.unwrap()
                    {
                        lifted = Some((core_func_index, type_index, options));
                    }
                }
            }
            if let Some((id, range)) = payload.as_section() {
                sections.push((id, range));
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    let (entry, function_type, options) = lifted.expect("generated async lift");
    // Export declarations add function aliases to the validator's final count.
    // At the replaced lift, the witness instead occupies the original run slot;
    // the replacement run follows it. Read that slot from the actual export.
    let run_function = run_function.expect("generated run export");
    let callback = options
        .iter()
        .find_map(|option| match option {
            wasmparser::CanonicalOption::Callback(index) => Some(*index),
            _ => None,
        })
        .expect("generated callback");
    let lift = sections
        .iter()
        .rposition(|(id, _)| *id == u8::from(ComponentSectionId::CanonicalFunction))
        .unwrap();
    let mut component = wasm_encoder::Component::new();
    for (index, (id, range)) in sections.into_iter().enumerate() {
        if index == lift {
            let mut types = ComponentTypeSection::new();
            types
                .function()
                .params([] as [(&str, PrimitiveValType); 0])
                .result(None);
            component.section(&types);
            let mut imports = ComponentImportSection::new();
            imports.import(
                "event6-witness",
                ComponentTypeRef::Func(counts.component_type_count()),
            );
            component.section(&imports);
            let mut canonical = CanonicalFunctionSection::new();
            canonical.lower(run_function, []);
            component.section(&canonical);
            let mut wrapper = Module::new();
            let mut types = TypeSection::new();
            types.ty().function([ValType::I32; 3], [ValType::I32]);
            types.ty().function([], []);
            let mut imports = ImportSection::new();
            imports.import("host", "callback", EntityType::Function(0));
            imports.import("host", "witness", EntityType::Function(1));
            let mut functions = FunctionSection::new();
            functions.function(0);
            let mut exports = ExportSection::new();
            exports.export("callback", ExportKind::Func, 2);
            let mut body = Function::new([(1, ValType::I32)]);
            for instruction in [
                Instruction::LocalGet(0),
                Instruction::LocalGet(1),
                Instruction::LocalGet(2),
                Instruction::Call(0),
                Instruction::LocalSet(3),
                Instruction::LocalGet(0),
                Instruction::I32Const(6),
                Instruction::I32Eq,
                Instruction::If(BlockType::Empty),
                Instruction::Call(1),
                Instruction::End,
                Instruction::LocalGet(3),
                Instruction::End,
            ] {
                body.instruction(&instruction);
            }
            let mut code = CodeSection::new();
            code.function(&body);
            wrapper
                .section(&types)
                .section(&imports)
                .section(&functions)
                .section(&exports)
                .section(&code);
            let wrapper = wrapper.finish();
            component.section(&RawSection {
                id: ComponentSectionId::CoreModule.into(),
                data: &wrapper,
            });
            let mut instances = InstanceSection::new();
            instances.export_items([
                ("callback", ExportKind::Func, callback),
                ("witness", ExportKind::Func, counts.function_count()),
            ]);
            instances.instantiate(
                counts.module_count(),
                [("host", ModuleArg::Instance(counts.core_instance_count()))],
            );
            component.section(&instances);
            let mut aliases = ComponentAliasSection::new();
            aliases.alias(Alias::CoreInstanceExport {
                instance: counts.core_instance_count() + 1,
                kind: ExportKind::Func,
                name: "callback",
            });
            component.section(&aliases);
            let mut canonical = CanonicalFunctionSection::new();
            let options = options
                .iter()
                .map(|option| match option {
                    wasmparser::CanonicalOption::UTF8 => CanonicalOption::UTF8,
                    wasmparser::CanonicalOption::UTF16 => CanonicalOption::UTF16,
                    wasmparser::CanonicalOption::CompactUTF16 => CanonicalOption::CompactUTF16,
                    wasmparser::CanonicalOption::Memory(index) => CanonicalOption::Memory(*index),
                    wasmparser::CanonicalOption::Realloc(index) => CanonicalOption::Realloc(*index),
                    wasmparser::CanonicalOption::PostReturn(index) => {
                        CanonicalOption::PostReturn(*index)
                    }
                    wasmparser::CanonicalOption::Async => CanonicalOption::Async,
                    wasmparser::CanonicalOption::Callback(_) => {
                        CanonicalOption::Callback(counts.function_count() + 1)
                    }
                    other => panic!("unhandled canonical option {other:?}"),
                })
                .collect::<Vec<_>>();
            canonical.lift(entry, function_type, options);
            component.section(&canonical);
        } else if id == u8::from(ComponentSectionId::Export) {
            let mut exports = ComponentExportSection::new();
            exports.export("run", ComponentExportKind::Func, run_function + 1, None);
            component.section(&exports);
        } else {
            component.section(&RawSection {
                id,
                data: &generated
                    [usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()],
            });
        }
    }
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}

pub fn cancellation_caller(callee: &[u8]) -> Vec<u8> {
    cancellation_caller_impl(callee, false, false, false)
}
pub fn dynamic_cancellation_caller(callee: &[u8]) -> Vec<u8> {
    cancellation_caller_impl(callee, true, false, false)
}
pub fn dynamic_group_cancellation_caller(callee: &[u8]) -> Vec<u8> {
    cancellation_caller_impl(callee, true, true, false)
}
pub fn dynamic_mixed_cancellation_caller(callee: &[u8]) -> Vec<u8> {
    cancellation_caller_impl(callee, true, true, true)
}
fn cancellation_caller_impl(callee: &[u8], dynamic: bool, grouped: bool, mixed: bool) -> Vec<u8> {
    use wasm_encoder::*;
    // Parsed from the adjacent WAT source with wasm-tools; an empty component
    // occupies the callee index without embedding binary bytes in text syntax.
    let outer: &[u8] = if mixed {
        include_bytes!("../fixtures/canonical_event6_mixed_caller.wasm")
    } else if grouped {
        include_bytes!("../fixtures/canonical_event6_group_caller.wasm")
    } else {
        include_bytes!("../fixtures/canonical_event6_caller.wasm")
    };
    let mut component = wasm_encoder::Component::new();
    let mut depth = 0;
    let mut injected = false;
    let mut retyped = false;
    for payload in wasmparser::Parser::new(0).parse_all(outer) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if dynamic && !grouped && !retyped && id == u8::from(ComponentSectionId::Type) {
                    // The checked WAT fixture's first and sole type in this
                    // section is its forwarded increment provider signature.
                    // Keep every index and the actual u32 cancellation caller;
                    // only forward u32+string -> string to the generated callee.
                    let wasmparser::Payload::ComponentTypeSection(section) = &payload else {
                        unreachable!()
                    };
                    assert_eq!(section.count(), 1);
                    let wasmparser::ComponentType::Func(function) =
                        section.clone().into_iter().next().unwrap().unwrap()
                    else {
                        panic!("provider function type")
                    };
                    assert!(function.async_);
                    assert_eq!(
                        function.params.as_ref(),
                        &[(
                            "value",
                            wasmparser::ComponentValType::Primitive(
                                wasmparser::PrimitiveValType::U32
                            )
                        )]
                    );
                    assert_eq!(
                        function.result,
                        Some(wasmparser::ComponentValType::Primitive(
                            wasmparser::PrimitiveValType::U32
                        ))
                    );
                    let mut types = ComponentTypeSection::new();
                    types
                        .function()
                        .async_(true)
                        .params([
                            ("value", PrimitiveValType::U32),
                            ("label", PrimitiveValType::String),
                        ])
                        .result(Some(PrimitiveValType::String.into()));
                    component.section(&types);
                    retyped = true;
                    continue;
                }
                let data = if id == u8::from(ComponentSectionId::Component) {
                    assert!(
                        !injected,
                        "caller fixture must have exactly one callee placeholder"
                    );
                    injected = true;
                    callee
                } else {
                    &outer
                        [usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()]
                };
                component.section(&RawSection { id, data });
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert!(injected, "caller fixture must contain a callee placeholder");
    assert_eq!(retyped, dynamic && !grouped);
    let mut bytes = component.finish();
    if dynamic {
        let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        let counts = validated.as_ref();
        assert_eq!(
            counts.component_instance_count(),
            1,
            "checked fixture has one callee instance"
        );
        let mut aliases = ComponentAliasSection::new();
        let mut exports = ComponentExportSection::new();
        for (index, name) in [
            "canonical-stats",
            "async-ownership-stats",
            "async-retirement-stats",
        ]
        .into_iter()
        .enumerate()
        {
            aliases.alias(Alias::InstanceExport {
                instance: 0,
                kind: ComponentExportKind::Func,
                name,
            });
            exports.export(
                name,
                ComponentExportKind::Func,
                counts.component_function_count() + index as u32,
                None,
            );
        }
        aliases.append_to_component(&mut bytes);
        exports.append_to_component(&mut bytes);
    }
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
