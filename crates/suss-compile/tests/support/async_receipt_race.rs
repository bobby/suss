//! Force actual compiled source cancellation before an actual Returned callback.
//! Canonical operations and all original generated core modules are unchanged.
use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};

pub fn cancel_before_returned_callback(bytes: &[u8]) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
    let (mut runtime_module, mut bindings_module) = (None, None);
    let (mut runtime_instance, mut bindings_instance) = (None, None);
    let mut sections = Vec::new();
    let mut lifted = None;
    let mut binding_type = None;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                sections.push((id, range));
            }
            match &payload {
                Payload::ModuleSection {
                    unchecked_range, ..
                } => {
                    let mut exports = Vec::new();
                    let mut globals = Vec::new();
                    for payload in Parser::new(0).parse_all(
                        &bytes[unchecked_range.start as usize..unchecked_range.end as usize],
                    ) {
                        match payload.unwrap() {
                            Payload::ImportSection(section) => {
                                for import in section.into_imports() {
                                    if let wasmparser::TypeRef::Global(global) = import.unwrap().ty
                                    {
                                        globals.push(global.content_type);
                                    }
                                }
                            }
                            Payload::GlobalSection(section) => {
                                for global in section {
                                    globals.push(global.unwrap().ty.content_type);
                                }
                            }
                            Payload::ExportSection(section) => {
                                for export in section {
                                    let export = export.unwrap();
                                    exports.push((
                                        export.name.to_owned(),
                                        export.kind,
                                        export.index,
                                    ));
                                }
                            }
                            _ => (),
                        }
                    }
                    if ["invoke", "binding-get", "args-new"].iter().all(|name| {
                        exports
                            .iter()
                            .any(|(n, k, _)| n == name && *k == wasmparser::ExternalKind::Func)
                    }) {
                        assert!(runtime_module.replace(modules).is_none());
                    }
                    if let Some((_, _, index)) = exports.iter().find(|(n, k, _)| {
                        n == "app/cancel-saved" && *k == wasmparser::ExternalKind::Global
                    }) {
                        assert!(bindings_module.replace(modules).is_none());
                        binding_type = Some(
                            RoundtripReencoder
                                .val_type(globals[*index as usize])
                                .unwrap(),
                        );
                    }
                    modules += 1;
                }
                Payload::InstanceSection(section) => {
                    for instance in section.clone() {
                        if let Instance::Instantiate { module_index, .. } = instance.unwrap() {
                            if Some(module_index) == runtime_module {
                                assert!(runtime_instance.replace(instances).is_none());
                            }
                            if Some(module_index) == bindings_module {
                                assert!(bindings_instance.replace(instances).is_none());
                            }
                        }
                        instances += 1;
                    }
                }
                Payload::ComponentCanonicalSection(section) => {
                    for function in section.clone() {
                        if let wasmparser::CanonicalFunction::Lift {
                            core_func_index,
                            type_index,
                            options,
                        } = function.unwrap()
                        {
                            assert!(
                                lifted
                                    .replace((core_func_index, type_index, options))
                                    .is_none(),
                                "unobserved production component has one lift"
                            );
                        }
                    }
                }
                _ => (),
            }
        }
        match payload {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(modules, counts.module_count());
    assert_eq!(instances, counts.core_instance_count());
    let (entry, ty, options) = lifted.unwrap();
    let callback = options
        .iter()
        .find_map(|option| {
            if let wasmparser::CanonicalOption::Callback(index) = option {
                Some(*index)
            } else {
                None
            }
        })
        .unwrap();
    let last_lift = sections
        .iter()
        .rposition(|(id, _)| *id == u8::from(ComponentSectionId::CanonicalFunction))
        .unwrap();
    let mut component = Component::new();
    for (index, (id, range)) in sections.into_iter().enumerate() {
        if index == last_lift {
            let module = wrapper(binding_type.unwrap());
            component.section(&RawSection {
                id: ComponentSectionId::CoreModule.into(),
                data: &module,
            });
            let mut instances = InstanceSection::new();
            instances.export_items([("callback", ExportKind::Func, callback)]);
            instances.instantiate(
                modules,
                [
                    ("runtime", ModuleArg::Instance(runtime_instance.unwrap())),
                    ("bindings", ModuleArg::Instance(bindings_instance.unwrap())),
                    (
                        "original",
                        ModuleArg::Instance(counts.core_instance_count()),
                    ),
                ],
            );
            component.section(&instances);
            let mut aliases = ComponentAliasSection::new();
            aliases.alias(Alias::CoreInstanceExport {
                instance: counts.core_instance_count() + 1,
                kind: ExportKind::Func,
                name: "callback",
            });
            component.section(&aliases);
            let options = options
                .iter()
                .map(|option| match option {
                    wasmparser::CanonicalOption::UTF8 => CanonicalOption::UTF8,
                    wasmparser::CanonicalOption::UTF16 => CanonicalOption::UTF16,
                    wasmparser::CanonicalOption::CompactUTF16 => CanonicalOption::CompactUTF16,
                    wasmparser::CanonicalOption::Memory(i) => CanonicalOption::Memory(*i),
                    wasmparser::CanonicalOption::Realloc(i) => CanonicalOption::Realloc(*i),
                    wasmparser::CanonicalOption::PostReturn(i) => CanonicalOption::PostReturn(*i),
                    wasmparser::CanonicalOption::Async => CanonicalOption::Async,
                    wasmparser::CanonicalOption::Callback(_) => {
                        CanonicalOption::Callback(counts.function_count())
                    }
                    other => panic!("unhandled option {other:?}"),
                })
                .collect::<Vec<_>>();
            let mut canonical = CanonicalFunctionSection::new();
            canonical.lift(entry, ty, options);
            component.section(&canonical);
        } else {
            component.section(&RawSection {
                id,
                data: &bytes[range.start as usize..range.end as usize],
            });
        }
    }
    let result = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    // Only the new final module supplies ordering; never patch source/runtime.
    fn core_modules(bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut depth = 0;
        let mut modules = Vec::new();
        for payload in Parser::new(0).parse_all(bytes) {
            match payload.unwrap() {
                Payload::Version { .. } => depth += 1,
                Payload::End(_) => depth -= 1,
                Payload::ModuleSection {
                    unchecked_range, ..
                } if depth == 1 => modules.push(
                    bytes[unchecked_range.start as usize..unchecked_range.end as usize].to_vec(),
                ),
                _ => (),
            }
        }
        modules
    }
    let original = core_modules(bytes);
    let wrapped = core_modules(&result);
    assert_eq!(wrapped.len(), original.len() + 1);
    assert_eq!(&wrapped[..original.len()], original);
    result
}

fn wrapper(binding_type: ValType) -> Vec<u8> {
    use Instruction::*;
    let value = ValType::Ref(RefType::EQREF);
    let mut types = suss_compile::runtime_abi::prelude();
    let base = suss_compile::runtime_abi::TYPE_COUNT;
    types.ty().function([value], [value]);
    types.ty().function([ValType::I32], [value]);
    types.ty().function([value, value], [value]);
    types.ty().function([ValType::I32; 3], [ValType::I32]);
    let mut imports = ImportSection::new();
    imports.import("runtime", "binding-get", EntityType::Function(base + 0));
    imports.import("runtime", "args-new", EntityType::Function(base + 1));
    imports.import("runtime", "invoke", EntityType::Function(base + 2));
    imports.import("original", "callback", EntityType::Function(base + 3));
    // Component core-module arguments require the exact global type. Read its
    // index from the generated bindings and use the public shared GC prelude;
    // no private field layout or hardcoded binding index is duplicated.
    imports.import(
        "bindings",
        "app/cancel-saved",
        EntityType::Global(GlobalType {
            val_type: binding_type,
            mutable: false,
            shared: false,
        }),
    );
    let mut functions = FunctionSection::new();
    functions.function(base + 3);
    let mut body = Function::new([]);
    for op in [
        LocalGet(0),
        I32Const(1),
        I32Eq,
        LocalGet(2),
        I32Const(2),
        I32Eq,
        I32And,
        If(BlockType::Empty),
        GlobalGet(0),
        Call(0),
        I32Const(0),
        Call(1),
        Call(2),
        Drop,
        End,
        LocalGet(0),
        LocalGet(1),
        LocalGet(2),
        Call(3),
        End,
    ] {
        body.instruction(&op);
    }
    let mut code = CodeSection::new();
    code.function(&body);
    let mut exports = ExportSection::new();
    exports.export("callback", ExportKind::Func, 4);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&exports)
        .section(&code);
    module.finish()
}
