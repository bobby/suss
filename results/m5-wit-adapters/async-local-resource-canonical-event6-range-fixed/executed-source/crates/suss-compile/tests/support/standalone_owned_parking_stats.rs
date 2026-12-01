//! Test-qualified read-only parking observer. This rewrites one private module,
//! retaining every original instruction; it is NOT an original-component prefix.
use suss_compile::runtime_abi;
use wasm_encoder::*;
use wasmparser::{Instance, Parser, Payload};
fn leb(bytes: &[u8], at: &mut usize) -> u32 {
    let (mut value, mut shift) = (0, 0);
    loop {
        let byte = bytes[*at];
        *at += 1;
        value |= u32::from(byte & 127) << shift;
        if byte < 128 {
            return value;
        }
        shift += 7;
        assert!(shift < 35);
    }
}
fn extend_module(bytes: &[u8]) -> Vec<u8> {
    let (mut imports, mut functions, mut exports, mut bodies) =
        (0u32, Vec::new(), Vec::new(), Vec::new());
    let mut array_type = None;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::ImportSection(s) => {
                for import in s.into_imports() {
                    if matches!(
                        import.unwrap().ty,
                        wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                    ) {
                        imports += 1;
                    }
                }
            }
            Payload::GlobalSection(s) => {
                for global in s {
                    let global = global.unwrap();
                    let mut ops = global.init_expr.get_operators_reader();
                    while !ops.eof() {
                        if let wasmparser::Operator::ArrayNewDefault { array_type_index } =
                            ops.read().unwrap()
                        {
                            assert!(array_type.replace(array_type_index).is_none());
                        }
                    }
                }
            }
            Payload::FunctionSection(s) => functions.extend(s.into_iter().map(Result::unwrap)),
            Payload::ExportSection(s) => {
                for export in s {
                    let export = export.unwrap();
                    assert_eq!(export.kind, wasmparser::ExternalKind::Func);
                    exports.push((export.name.to_owned(), export.index));
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                bodies.push(bytes[range.start as usize..range.end as usize].to_vec());
            }
            _ => (),
        }
    }
    assert_eq!(functions.len(), bodies.len());
    let mut fs = FunctionSection::new();
    for ty in &functions {
        fs.function(*ty);
    }
    fs.function(*functions.last().unwrap());
    let mut es = ExportSection::new();
    for (name, index) in &exports {
        es.export(name, ExportKind::Func, *index);
    }
    es.export(
        "suss.async.wake-written-stats",
        ExportKind::Func,
        imports + functions.len() as u32,
    );
    let mut cs = CodeSection::new();
    for body in &bodies {
        cs.raw(body);
    }
    let args = array_type.expect("private wake rows initializer");
    let mut f = Function::new([
        (1, ValType::I32),
        (1, ValType::Ref(RefType::EQREF)),
        (1, ValType::I32),
    ]);
    use Instruction::*;
    for op in [
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(0),
        I32Const(64),
        I32GeU,
        BrIf(1),
        GlobalGet(0),
        RefCastNonNull(HeapType::Concrete(args)),
        LocalGet(0),
        ArrayGet(args),
        LocalTee(1),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
        LocalGet(2),
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(runtime_abi::TYPE_COUNT)),
        StructGet {
            struct_type_index: runtime_abi::TYPE_COUNT,
            field_index: 3,
        },
        I32Add,
        LocalSet(2),
        End,
        LocalGet(0),
        I32Const(1),
        I32Add,
        LocalSet(0),
        Br(0),
        End,
        End,
        LocalGet(2),
        End,
    ] {
        f.instruction(&op);
    }
    cs.function(&f);
    let (mut result, mut at) = (Module::new(), 8);
    while at < bytes.len() {
        let id = bytes[at];
        at += 1;
        let len = leb(bytes, &mut at) as usize;
        let data = &bytes[at..at + len];
        at += len;
        match id {
            3 => {
                result.section(&fs);
            }
            7 => {
                result.section(&es);
            }
            10 => {
                result.section(&cs);
            }
            _ => {
                result.section(&RawSection { id, data });
            }
        }
    }
    let result = result.finish();
    let after = Parser::new(0)
        .parse_all(&result)
        .filter_map(|p| {
            if let Payload::CodeSectionEntry(body) = p.unwrap() {
                let r = body.range();
                Some(result[r.start as usize..r.end as usize].to_vec())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(&after[..bodies.len()], &bodies);
    assert_eq!(after.len(), bodies.len() + 1);
    result
}
pub fn instrument(bytes: &[u8]) -> Vec<u8> {
    let (mut component, mut depth, mut changed) = (wasm_encoder::Component::new(), 0, 0);
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        let mut replacement = None;
        if depth == 0 {
            if let Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                let module = &bytes[unchecked_range.start as usize..unchecked_range.end as usize];
                let wake = Parser::new(0).parse_all(module).any(|p| {
                    if let Payload::ExportSection(s) = p.unwrap() {
                        s.into_iter()
                            .any(|e| e.unwrap().name == "suss.async.wake-stats")
                    } else {
                        false
                    }
                });
                if wake {
                    replacement = Some(extend_module(module));
                    changed += 1;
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
    assert_eq!(changed, 1);
    let mut result = component.finish();
    let validated = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    let counts = validated.as_ref();
    let (mut depth, mut module, mut instance) = (0, 0, 0);
    let (mut selected, mut targets) = (Vec::new(), Vec::new());
    for payload in Parser::new(0).parse_all(&result) {
        match payload.unwrap() {
            Payload::Version { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ModuleSection {
                unchecked_range, ..
            } if depth == 1 => {
                for p in Parser::new(0).parse_all(
                    &result[unchecked_range.start as usize..unchecked_range.end as usize],
                ) {
                    if let Payload::ExportSection(s) = p.unwrap() {
                        for e in s {
                            let e = e.unwrap();
                            if [
                                "suss.async.wake-written-stats",
                                "async-scheduler-dispatch-needed",
                            ]
                            .contains(&e.name)
                            {
                                selected.push((module, e.name.to_owned()));
                            }
                        }
                    }
                }
                module += 1;
            }
            Payload::InstanceSection(s) if depth == 1 => {
                for entry in s {
                    if let Instance::Instantiate { module_index, .. } = entry.unwrap() {
                        for (m, name) in &selected {
                            if *m == module_index {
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
    assert_eq!(targets.len(), 2);
    let (mut aliases, mut types, mut canonical, mut exports) = (
        ComponentAliasSection::new(),
        ComponentTypeSection::new(),
        CanonicalFunctionSection::new(),
        ComponentExportSection::new(),
    );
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
            if name == "async-scheduler-dispatch-needed" {
                "dispatch-needed"
            } else {
                "wake-written-stats"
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
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    println!(
        "owned-passive-cancel parking-observer=true one-private-module-extended=true all-original-function-bodies-retained=true original-component-prefix=false"
    );
    result
}
