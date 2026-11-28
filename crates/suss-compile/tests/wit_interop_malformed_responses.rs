//! Original raw-core fault injection, alongside the safe generated Rust corpora.
//! Canonical names/signatures and component metadata come from pinned upstream
//! wit-parser/wit-component 0.258.0 (Apache-2.0 WITH LLVM-exception OR MIT).
#![cfg(not(target_family = "wasm"))]
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasm_encoder::*;
use wasmtime::{
    Config, Engine, Store, StoreContextMut, Trap,
    component::{Component as Executable, Linker, Val},
};
use wit_component::StringEncoding;
use wit_parser::{
    ManglingAndAbi, Resolve, WasmExport, WasmExportKind, WasmImport, WorldId, WorldItem,
    abi::{AbiVariant, WasmType},
};

const SOURCE: &str = r#"(ns app)
(defn run [scenario]
  (let [value (try (host/read scenario) (catch :default error "caught"))]
    (probe/mark 1)
    value))"#;
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .gc_heap_initial_size(8 * 1024 * 1024)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_function_references(true)
            .wasm_component_model(true)
            .wasm_component_model_implements(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
fn retain(name: &str, kind: &str, bytes: &[u8]) {
    println!(
        "artifact {name}/{kind}: {} bytes sha256={}",
        bytes.len(),
        sha(bytes)
    );
    if let Some(root) = std::env::var_os("SUSS_WIT_MALFORMED_ARTIFACT_DIR") {
        let path = PathBuf::from(root).join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join(format!("{kind}.wasm")), bytes).unwrap();
    }
}
struct Response {
    raw: u32,
    memory: Vec<u8>,
    encoding: StringEncoding,
}
impl Response {
    fn scalar(raw: u32) -> Self {
        Self {
            raw,
            memory: vec![],
            encoding: StringEncoding::UTF8,
        }
    }
    fn text(pointer: u32, length: u32, payload: &[u8], encoding: StringEncoding) -> Self {
        let mut memory = vec![0; 16];
        memory[..4].copy_from_slice(&pointer.to_le_bytes());
        memory[4..8].copy_from_slice(&length.to_le_bytes());
        memory.extend_from_slice(payload);
        Self {
            raw: 0,
            memory,
            encoding,
        }
    }
}
struct Client {
    name: &'static str,
    resolve: Resolve,
    provider_world: WorldId,
    suss: Vec<u8>,
    cases: Vec<Case>,
}
struct Case {
    label: String,
    response: Response,
    expected: Expected,
    trace: Vec<u32>,
}
impl Client {
    fn new(name: &'static str, declarations: &str, result: &str, source: &str) -> Self {
        let wit = format!(
            "package fixture:malformed@0.1.0;
interface values {{ {declarations} read: func(scenario: u32) -> {result}; }}
world provider {{ import mark: func(phase: u32); export provider: values; }}
world app {{ import provider: values; import mark: func(phase: u32); export api: values; }}"
        );
        let mut resolve = Resolve::new();
        let package = resolve.push_str("fixture.wit", &wit).unwrap();
        let provider_world = resolve.select_world(&[package], Some("provider")).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("app.sus");
        let wit_path = directory.path().join("api.wit");
        std::fs::write(&source_path, source).unwrap();
        std::fs::write(&wit_path, &wit).unwrap();
        if let Some(root) = std::env::var_os("SUSS_WIT_MALFORMED_ARTIFACT_DIR") {
            let path = PathBuf::from(root).join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("api.wit"), &wit).unwrap();
            std::fs::write(path.join("app.sus"), source).unwrap();
        }
        let options = AotOptions {
            imports: vec![
                ("provider#read".into(), Symbol::parse("host/read")),
                ("mark".into(), Symbol::parse("probe/mark")),
            ],
            exports: vec![("api#read".into(), Symbol::parse("app/run"))],
            ..Default::default()
        };
        let suss =
            compile_file_with_options(&source_path, &wit_path, Some("app"), &[], &options).unwrap();
        let component = Executable::new(engine(), &suss).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(imports, ["mark", "provider"]);
        assert_eq!(
            component
                .component_type()
                .exports(engine())
                .map(|(n, _)| n)
                .collect::<Vec<_>>(),
            ["api"]
        );
        retain(name, "suss", &suss);
        Self {
            name,
            resolve,
            provider_world,
            suss,
            cases: Vec::new(),
        }
    }
    fn provider(&self, cases: &[&Case], encoding: StringEncoding) -> (Vec<u8>, Vec<u8>) {
        let world = &self.resolve.worlds[self.provider_world];
        let (key, id) = world
            .exports
            .iter()
            .find_map(|(key, item)| {
                if let WorldItem::Interface { id, .. } = item {
                    Some((key, *id))
                } else {
                    None
                }
            })
            .unwrap();
        let read = &self.resolve.interfaces[id].functions["read"];
        let WorldItem::Function(mark) = world.imports.values().next().unwrap() else {
            panic!("mark schema")
        };
        let (module, field) = self.resolve.wasm_import_name(
            ManglingAndAbi::Standard32,
            WasmImport::Func {
                interface: None,
                func: mark,
            },
        );
        let read_name = self.resolve.wasm_export_name(
            ManglingAndAbi::Standard32,
            WasmExport::Func {
                interface: Some(key),
                func: read,
                kind: WasmExportKind::Normal,
            },
        );
        let memory_name = self
            .resolve
            .wasm_export_name(ManglingAndAbi::Standard32, WasmExport::Memory);
        let abi = self.resolve.wasm_signature(AbiVariant::GuestExport, read);
        assert_eq!(abi.params, [WasmType::I32]);
        assert_eq!(abi.results.len(), 1);
        assert!(matches!(abi.results[0], WasmType::I32 | WasmType::Pointer));
        for case in cases {
            assert_eq!(abi.retptr, !case.response.memory.is_empty());
        }
        let mut core = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32], []);
        types.ty().function([ValType::I32], [ValType::I32]);
        core.section(&types);
        let mut imports = ImportSection::new();
        imports.import(&module, &field, EntityType::Function(0));
        core.section(&imports);
        let mut functions = FunctionSection::new();
        functions.function(1);
        core.section(&functions);
        let mut memory = MemorySection::new();
        memory.memory(MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        core.section(&memory);
        let mut exports = ExportSection::new();
        exports.export(&read_name, ExportKind::Func, 1);
        exports.export(&memory_name, ExportKind::Memory, 0);
        core.section(&exports);
        let mut code = CodeSection::new();
        let mut function = Function::new([]);
        function
            .instruction(&Instruction::I32Const(0))
            .instruction(&Instruction::Call(0));
        let mut data = DataSection::new();
        for (index, case) in cases.iter().enumerate() {
            function
                .instruction(&Instruction::LocalGet(0))
                .instruction(&Instruction::I32Const(index as i32))
                .instruction(&Instruction::I32Eq)
                .instruction(&Instruction::If(BlockType::Empty));
            if !case.response.memory.is_empty() {
                let data_index = data.len();
                data.passive(case.response.memory.iter().copied());
                function
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(case.response.memory.len() as i32))
                    .instruction(&Instruction::MemoryInit { mem: 0, data_index });
            }
            function
                .instruction(&Instruction::I32Const(case.response.raw as i32))
                .instruction(&Instruction::Return)
                .instruction(&Instruction::End);
        }
        function
            .instruction(&Instruction::Unreachable)
            .instruction(&Instruction::End);
        code.function(&function);
        if !data.is_empty() {
            core.section(&DataCountSection { count: data.len() });
        }
        core.section(&code);
        if !data.is_empty() {
            core.section(&data);
        }
        let mut bytes = core.finish();
        wit_component::embed_component_metadata(
            &mut bytes,
            &self.resolve,
            self.provider_world,
            encoding,
        )
        .unwrap();
        let component = wit_component::ComponentEncoder::default()
            .module(&bytes)
            .unwrap()
            .validate(true)
            .encode()
            .unwrap();
        (bytes, component)
    }
    fn add(&mut self, label: &str, response: Response, expected: Expected, trace: &[u32]) {
        self.cases.push(Case {
            label: label.into(),
            response,
            expected,
            trace: trace.to_vec(),
        });
    }
    fn run_all(&self) {
        assert!(!self.cases.is_empty(), "a schema must execute controls");
        let mut executed = 0;
        // Compile one actual composition per schema/encoding. Each case still
        // gets a fresh Store; a failed canonical call never reuses its Store.
        for encoding in [
            StringEncoding::UTF8,
            StringEncoding::UTF16,
            StringEncoding::CompactUTF16,
        ] {
            let cases = self
                .cases
                .iter()
                .filter(|c| c.response.encoding == encoding)
                .collect::<Vec<_>>();
            if cases.is_empty() {
                continue;
            }
            let label = format!("{}/{encoding}", self.name);
            let (core, provider) = self.provider(&cases, encoding);
            let bytes = compose(&provider, &self.suss);
            retain(&label, "provider-core", &core);
            retain(&label, "provider", &provider);
            retain(&label, "composed", &bytes);
            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                .validate_all(&bytes)
                .unwrap();
            let component = Executable::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                ["mark"]
            );
            assert_eq!(
                component
                    .component_type()
                    .exports(engine())
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                ["api"]
            );
            for (index, case) in cases.into_iter().enumerate() {
                self.execute(&component, case, index as u32);
                executed += 1;
            }
        }
        assert_eq!(
            executed,
            self.cases.len(),
            "every declared case must execute"
        );
        println!(
            "PASS {}: {executed} cases, values={}, canonical-traps={}, encoding-errors={}",
            self.name,
            self.cases
                .iter()
                .filter(|c| matches!(c.expected, Expected::Value(_)))
                .count(),
            self.cases
                .iter()
                .filter(|c| matches!(c.expected, Expected::Trap(_)))
                .count(),
            self.cases
                .iter()
                .filter(|c| matches!(c.expected, Expected::Encoding(_)))
                .count()
        );
    }
    fn execute(&self, component: &Executable, case: &Case, scenario: u32) {
        let label = format!("{}/{}", self.name, case.label);
        println!(
            "RUN {label} scenario={scenario} encoding={}",
            case.response.encoding
        );
        let trace = Arc::new(Mutex::new(Vec::<u32>::new()));
        let mut linker = Linker::new(engine());
        linker
            .root()
            .func_wrap(
                "mark",
                |cx: StoreContextMut<'_, Arc<Mutex<Vec<u32>>>>, (phase,): (u32,)| {
                    assert!(phase <= 1);
                    cx.data().lock().unwrap().push(phase);
                    Ok(())
                },
            )
            .unwrap();
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        let instance = linker.instantiate(&mut store, component).unwrap();
        let api = instance.get_export_index(&mut store, None, "api").unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "read")
            .unwrap();
        let read = instance.get_func(&mut store, index).unwrap();
        let mut result = [Val::Bool(false)];
        let outcome = read.call(&mut store, &[Val::U32(scenario)], &mut result);
        match &case.expected {
            Expected::Value(value) => {
                outcome.unwrap_or_else(|e| panic!("{label}: {e:#}"));
                assert_eq!(&result[0], value, "{label}");
            }
            Expected::Trap(trap) => {
                let error = outcome.expect_err(&label);
                assert_eq!(
                    error.downcast_ref::<Trap>(),
                    Some(trap),
                    "{label}: {error:#}"
                );
                println!("EXPECTED canonical trap {label}: {error:#}");
            }
            Expected::Encoding(message) => {
                let error = outcome.expect_err(&label);
                assert!(
                    format!("{error:#}").contains(*message),
                    "{label}: {error:#}"
                );
                println!("EXPECTED canonical encoding error {label}: {error:#}");
            }
        }
        // A failed canonical call retires its Store. Only the independent host
        // trace is examined after drop; no Store reuse or trap cleanup claim.
        drop(store);
        assert_eq!(
            *trace.lock().unwrap(),
            case.trace,
            "{label}: source catch/effects changed boundary behavior"
        );
    }
}
enum Expected {
    Value(Val),
    Trap(Trap),
    Encoding(&'static str),
}
fn compose(provider: &[u8], suss: &[u8]) -> Vec<u8> {
    let mut outer = Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([("phase", PrimitiveValType::U32)])
        .result(None);
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("mark", ComponentTypeRef::Func(0));
    outer.section(&imports);
    for data in [provider, suss] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [("mark", ComponentExportKind::Func, 0)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: "provider",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        1,
        [
            ("provider", ComponentExportKind::Instance, 1),
            ("mark", ComponentExportKind::Func, 0),
        ],
    );
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Instance,
        name: "api",
    });
    outer.section(&aliases);
    let mut public = ComponentExportSection::new();
    public.export("api", ComponentExportKind::Instance, 3, None);
    outer.section(&public);
    outer.finish()
}

#[test]
fn canonical_strings_reject_invalid_ranges_encodings_and_alignment_before_source_effects() {
    let mut client = Client::new("strings", "", "string", SOURCE);
    client.add(
        "utf8-valid",
        Response::text(16, 5, "A😀".as_bytes(), StringEncoding::UTF8),
        Expected::Value(Val::String("A😀".into())),
        &[0, 1],
    );
    client.add(
        "utf8-empty-end",
        Response::text(65536, 0, &[], StringEncoding::UTF8),
        Expected::Value(Val::String("".into())),
        &[0, 1],
    );
    client.add(
        "utf8-oob",
        Response::text(65536, 1, &[], StringEncoding::UTF8),
        Expected::Trap(Trap::StringOutOfBounds),
        &[0],
    );
    client.add(
        "utf8-range-overflow",
        Response::text(u32::MAX - 3, 8, &[], StringEncoding::UTF8),
        Expected::Trap(Trap::StringOutOfBounds),
        &[0],
    );
    client.add(
        "utf8-invalid",
        Response::text(16, 1, &[0xff], StringEncoding::UTF8),
        Expected::Encoding("invalid utf8 encoding"),
        &[0],
    );
    client.add(
        "utf16-valid",
        Response::text(
            16,
            3,
            &[0x41, 0, 0x3d, 0xd8, 0, 0xde],
            StringEncoding::UTF16,
        ),
        Expected::Value(Val::String("A😀".into())),
        &[0, 1],
    );
    client.add(
        "utf16-lone-high",
        Response::text(16, 1, &[0, 0xd8], StringEncoding::UTF16),
        Expected::Encoding("invalid utf16 encoding"),
        &[0],
    );
    client.add(
        "utf16-unaligned",
        Response::text(17, 1, &[0, 0x41, 0], StringEncoding::UTF16),
        Expected::Trap(Trap::UnalignedPointer),
        &[0],
    );
    client.add(
        "utf16-oob",
        Response::text(65534, 2, &[], StringEncoding::UTF16),
        Expected::Trap(Trap::StringOutOfBounds),
        &[0],
    );
    client.run_all();
}

#[test]
fn canonical_scalar_controls_validate_chars_discriminants_and_normalize_booleans() {
    let mut chars = Client::new("chars", "", "char", SOURCE);
    chars.add(
        "valid",
        Response::scalar(0x1f600),
        Expected::Value(Val::Char('😀')),
        &[0, 1],
    );
    chars.add(
        "surrogate",
        Response::scalar(0xd800),
        Expected::Trap(Trap::InvalidChar),
        &[0],
    );
    chars.add(
        "outside-unicode",
        Response::scalar(0x110000),
        Expected::Trap(Trap::InvalidChar),
        &[0],
    );
    chars.run_all();
    let mut enums = Client::new("enums", "enum color { red, green }", "color", SOURCE);
    enums.add(
        "valid",
        Response::scalar(1),
        Expected::Value(Val::Enum("green".into())),
        &[0, 1],
    );
    enums.add(
        "invalid",
        Response::scalar(2),
        Expected::Trap(Trap::InvalidDiscriminant),
        &[0],
    );
    enums.run_all();
    let mut bools = Client::new("bools", "", "bool", SOURCE);
    bools.add(
        "zero",
        Response::scalar(0),
        Expected::Value(Val::Bool(false)),
        &[0, 1],
    );
    bools.add(
        "noncanonical-true",
        Response::scalar(2),
        Expected::Value(Val::Bool(true)),
        &[0, 1],
    );
    bools.run_all();
    let mut unsigned = Client::new("u8", "", "u8", SOURCE);
    unsigned.add(
        "valid",
        Response::scalar(7),
        Expected::Value(Val::U8(7)),
        &[0, 1],
    );
    unsigned.add(
        "ignored-high-bits",
        Response::scalar(256),
        Expected::Value(Val::U8(0)),
        &[0, 1],
    );
    unsigned.run_all();
    let mut signed = Client::new("s8", "", "s8", SOURCE);
    signed.add(
        "low-byte-sign",
        Response::scalar(255),
        Expected::Value(Val::S8(-1)),
        &[0, 1],
    );
    signed.add(
        "ignored-high-bits",
        Response::scalar(u32::MAX),
        Expected::Value(Val::S8(-1)),
        &[0, 1],
    );
    signed.run_all();
}

#[test]
fn canonical_nested_records_lists_and_return_frames_validate_before_source_effects() {
    let mut client = Client::new(
        "nested",
        "enum color { red, green } record packet { label: string, elements: list<char>, kind: color }",
        "packet",
        SOURCE,
    );
    let world = &client.resolve.worlds[client.provider_world];
    let interface = world
        .exports
        .values()
        .find_map(|item| {
            if let WorldItem::Interface { id, .. } = item {
                Some(*id)
            } else {
                None
            }
        })
        .unwrap();
    let packet = client.resolve.interfaces[interface].types["packet"];
    let wit_parser::TypeDefKind::Record(record) = &client.resolve.types[packet].kind else {
        panic!("record schema")
    };
    let mut sizes = wit_parser::SizeAlign::default();
    sizes.fill(&client.resolve);
    let types = record
        .fields
        .iter()
        .map(|field| field.ty)
        .collect::<Vec<_>>();
    let offsets = sizes
        .field_offsets(types.iter())
        .iter()
        .map(|(offset, _)| offset.size_wasm32())
        .collect::<Vec<_>>();
    assert!(sizes.size(&wit_parser::Type::Id(packet)).size_wasm32() <= 64);
    let mut memory = vec![0; 96];
    fn put(memory: &mut [u8], offset: usize, value: u32) {
        memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    put(&mut memory, offsets[0], 64);
    put(&mut memory, offsets[0] + 4, 2);
    put(&mut memory, offsets[1], 80);
    put(&mut memory, offsets[1] + 4, 2);
    memory[offsets[2]] = 1;
    memory[64..66].copy_from_slice(b"ok");
    put(&mut memory, 80, 'A' as u32);
    put(&mut memory, 84, '😀' as u32);
    let expected = |elements| {
        Val::Record(vec![
            ("label".into(), Val::String("ok".into())),
            ("elements".into(), Val::List(elements)),
            ("kind".into(), Val::Enum("green".into())),
        ])
    };
    let response = |memory, raw| Response {
        raw,
        memory,
        encoding: StringEncoding::UTF8,
    };
    client.add(
        "valid",
        response(memory.clone(), 0),
        Expected::Value(expected(vec![Val::Char('A'), Val::Char('😀')])),
        &[0, 1],
    );
    let mut empty = memory.clone();
    put(&mut empty, offsets[1], 65536);
    put(&mut empty, offsets[1] + 4, 0);
    client.add(
        "empty-list-end",
        response(empty, 0),
        Expected::Value(expected(vec![])),
        &[0, 1],
    );
    let mut invalid = memory.clone();
    invalid[offsets[2]] = 2;
    client.add(
        "enum-discriminant",
        response(invalid, 0),
        Expected::Trap(Trap::InvalidDiscriminant),
        &[0],
    );
    let mut invalid = memory.clone();
    put(&mut invalid, 84, 0xdfff);
    client.add(
        "list-char-surrogate",
        response(invalid, 0),
        Expected::Trap(Trap::InvalidChar),
        &[0],
    );
    let mut invalid = memory.clone();
    put(&mut invalid, offsets[1], 65536);
    client.add(
        "list-oob",
        response(invalid, 0),
        Expected::Trap(Trap::ListOutOfBounds),
        &[0],
    );
    let mut invalid = memory.clone();
    put(&mut invalid, offsets[1] + 4, u32::MAX);
    client.add(
        "list-byte-size-overflow",
        response(invalid, 0),
        Expected::Trap(Trap::ListOutOfBounds),
        &[0],
    );
    let mut invalid = memory.clone();
    put(&mut invalid, offsets[1], 81);
    client.add(
        "list-unaligned",
        response(invalid, 0),
        Expected::Trap(Trap::UnalignedPointer),
        &[0],
    );
    client.add(
        "return-frame-oob",
        response(memory.clone(), 65536),
        Expected::Trap(Trap::MemoryOutOfBounds),
        &[0],
    );
    client.add(
        "return-frame-unaligned",
        response(memory.clone(), 1),
        Expected::Trap(Trap::UnalignedPointer),
        &[0],
    );
    memory[64] = 0xff;
    client.add(
        "nested-invalid-utf8",
        response(memory, 0),
        Expected::Encoding("invalid utf8 encoding"),
        &[0],
    );
    client.run_all();
}

#[test]
fn source_language_errors_are_caught_and_have_distinct_effects() {
    let source = "(ns app) (defn run [scenario] (let [value (try (throw :source) (catch :default error \"caught\"))] (probe/mark 1) value))";
    let mut client = Client::new("language-control", "", "string", source);
    client.add(
        "caught",
        Response::text(16, 2, b"ok", StringEncoding::UTF8),
        Expected::Value(Val::String("caught".into())),
        &[1],
    );
    client.run_all();
}
