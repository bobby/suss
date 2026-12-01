//! Test-only, exact-prefix observation of the local resource backing pool.
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};

pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(bytes)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut modules, mut instances) = (0, 0, 0);
    let (mut pool_module, mut pool_instance) = (None, None);
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::Version { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ModuleSection {
                unchecked_range, ..
            } if depth == 1 => {
                let mut names = Vec::new();
                let mut globals = 0;
                let mut imports = 0;
                let mut memories = 0;
                for payload in Parser::new(0)
                    .parse_all(&bytes[unchecked_range.start as usize..unchecked_range.end as usize])
                {
                    match payload.unwrap() {
                        Payload::ExportSection(exports) => {
                            for e in exports {
                                names.push(e.unwrap().name.to_owned());
                            }
                        }
                        Payload::GlobalSection(s) => globals += s.count(),
                        Payload::ImportSection(s) => imports += s.count(),
                        Payload::MemorySection(s) => memories += s.count(),
                        _ => {}
                    }
                }
                if names.iter().any(|n| n == "suss.resource.backing.live") {
                    assert!(
                        pool_module.replace(modules).is_none(),
                        "ambiguous backing pool"
                    );
                    assert_eq!((globals, imports, memories), (4, 1, 0));
                    assert!(names.iter().any(|n| n == "suss.resource.backing.slots"));
                    assert!(names.iter().any(|n| n == "add"));
                    assert!(names.iter().any(|n| n == "get"));
                    assert!(names.iter().any(|n| n == "drop"));
                }
                modules += 1;
            }
            Payload::InstanceSection(section) if depth == 1 => {
                for instance in section {
                    if let Instance::Instantiate { module_index, .. } = instance.unwrap() {
                        if Some(module_index) == pool_module {
                            assert!(pool_instance.replace(instances).is_none());
                        }
                    }
                    instances += 1;
                }
            }
            _ => {}
        }
    }
    assert_eq!(modules, counts.module_count());
    assert_eq!(instances, counts.core_instance_count());
    let mut result = bytes.to_vec();
    ModuleSection(&observer()).append_to_component(&mut result);
    let mut section = InstanceSection::new();
    section.instantiate(
        modules,
        [(
            "pool",
            ModuleArg::Instance(pool_instance.expect("backing pool instance")),
        )],
    );
    section.append_to_component(&mut result);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::CoreInstanceExport {
        instance: instances,
        kind: ExportKind::Func,
        name: "stats",
    });
    aliases.append_to_component(&mut result);
    let mut definitions = ComponentTypeSection::new();
    definitions
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::U64.into()));
    definitions.append_to_component(&mut result);
    let mut canonical = CanonicalFunctionSection::new();
    canonical.lift(counts.function_count(), counts.component_type_count(), []);
    canonical.append_to_component(&mut result);
    let mut exports = ComponentExportSection::new();
    exports.export(
        "resource-stats",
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
fn observer() -> Module {
    use Instruction::*;
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I64]);
    let mut imports = ImportSection::new();
    for name in ["suss.resource.backing.live", "suss.resource.backing.slots"] {
        imports.import(
            "pool",
            name,
            EntityType::Global(GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            }),
        );
    }
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut public = ExportSection::new();
    public.export("stats", ExportKind::Func, 0);
    let mut body = Function::new([]);
    for op in [
        GlobalGet(0),
        I64ExtendI32U,
        I64Const(32),
        I64Shl,
        GlobalGet(1),
        I64ExtendI32U,
        I64Or,
        End,
    ] {
        body.instruction(&op);
    }
    let mut code = CodeSection::new();
    code.function(&body);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&public)
        .section(&code);
    module
}
