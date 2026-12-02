//! Independent pinned Rust caller of real Source-defined owning resources.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
const FIXTURE: &str = "../../tests/fixtures/wit-async-local-owned-rust";
fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE)
}
fn compile_sdk(pending_io: bool) -> Vec<u8> {
    let fixture = fixture();
    let schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let prefix = &schema[..schema.find("world rust-consumer").unwrap()];
    let schema = format!(
        "{prefix}\nworld api {{import dropped:func(value:u64);import read-probe:func(value:u64);{}export service:counters;}}",
        if pending_io {
            "import wait:async func(ticket:u32)->bool;"
        } else {
            ""
        }
    );
    let source=std::fs::read_to_string(fixture.join("source.sus.template")).unwrap().replace("PAUSE_BODY",if pending_io {"(await (host/wait ticket))"}else{"(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw \"local Rust completion changed first outcome\")))"});
    let options = AotOptions {
        imports: [("dropped", "dropped"), ("read-probe", "read-probe")]
            .into_iter()
            .map(|(p, n)| (p.into(), Symbol::namespaced("host", n)))
            .collect(),
        async_imports: if pending_io {
            vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }]
        } else {
            vec![]
        },
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("relay", "relay"),
            ("[static]counter.relay", "relay"),
            ("statistics", "statistics"),
            ("retained", "retained"),
            ("queued", "queued"),
            ("signal", "signal"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("service#{p}"), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut imports = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        assert!(
            matches!(item, wit_parser::WorldItem::Function(_)),
            "Source acquired an imported resource provider"
        );
        imports.push(resolve.name_world_key(key));
    }
    imports.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(imports, mapped);
    assert_eq!(resolve.worlds[world].exports.len(), 1);
    let (key, item) = resolve.worlds[world].exports.iter().next().unwrap();
    assert_eq!(resolve.name_world_key(key), "service");
    let wit_parser::WorldItem::Interface { id, .. } = item else {
        panic!("missing local defining interface")
    };
    let interface = &resolve.interfaces[*id];
    let resource = interface.types["counter"];
    assert_eq!(
        resolve.types[resource].owner,
        wit_parser::TypeOwner::Interface(*id)
    );
    let free = &interface.functions["relay"];
    let associated = &interface.functions["[static]counter.relay"];
    assert_eq!(free.kind, wit_parser::FunctionKind::AsyncFreestanding);
    assert!(matches!(associated.kind,wit_parser::FunctionKind::AsyncStatic(r)if r==resource));
    for f in [free, associated] {
        assert_eq!(f.params.len(), 2);
        let wit_parser::Type::Id(packet) = f.params[0].ty else {
            panic!("owning packet missing")
        };
        assert_eq!(f.result, Some(wit_parser::Type::Id(packet)));
        let wit_parser::TypeDefKind::Record(record) = &resolve.types[packet].kind else {
            panic!("owning record missing")
        };
        assert_eq!(
            record
                .fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["owner", "value", "label", "parts"]
        );
        let wit_parser::Type::Id(option) = record.fields[0].ty else {
            panic!("owner option missing")
        };
        let wit_parser::TypeDefKind::Option(wit_parser::Type::Id(handle)) =
            resolve.types[option].kind
        else {
            panic!("owning option payload missing")
        };
        assert!(
            matches!(resolve.types[handle].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Own(r))if r==resource)
        );
    }
    let mut actual = interface
        .functions
        .keys()
        .map(|n| format!("service#{n}"))
        .collect::<Vec<_>>();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    actual.sort();
    mapped.sort();
    assert_eq!(actual, mapped);
    println!(
        "public-file-aot local-own-Rust pending-io={pending_io} Source-defined-resource=true upstream-free-static-own=true complete-imports={imports:?} complete-exports=9 compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(&source),
        Sha256::digest(&schema)
    );
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source_path, source).unwrap();
    std::fs::write(&wit, schema).unwrap();
    compile_file_with_options(&source_path, &wit, Some("api"), &[], &options).unwrap()
}
fn compose(source: &[u8], consumer: &[u8], pending_io: bool) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([("value", PrimitiveValType::U64)])
        .result(None);
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::Bool.into()));
    if pending_io {
        types
            .function()
            .async_(true)
            .params([("ticket", PrimitiveValType::U32)])
            .result(Some(PrimitiveValType::Bool.into()));
    }
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("dropped", ComponentTypeRef::Func(0));
    imports.import("read-probe", ComponentTypeRef::Func(0));
    imports.import("gate", ComponentTypeRef::Func(1));
    if pending_io {
        imports.import("wait", ComponentTypeRef::Func(2));
    }
    outer.section(&imports);
    for bytes in [source, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    let mut arguments = vec![
        ("dropped", ComponentExportKind::Func, 0),
        ("read-probe", ComponentExportKind::Func, 1),
    ];
    if pending_io {
        arguments.push(("wait", ComponentExportKind::Func, 3));
    }
    instances.instantiate(0, arguments);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: "service",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        1,
        [
            ("service", ComponentExportKind::Instance, 1),
            ("gate", ComponentExportKind::Func, 2),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("source-view", ComponentExportKind::Instance, 0, None);
    exports.export("consumer-view", ComponentExportKind::Instance, 2, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested
                        .push(&bytes[unchecked_range.start as usize..unchecked_range.end as usize]);
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, [source, consumer]);
    println!(
        "local-own-Rust-composition pending-io={pending_io} exact-Source=true exact-consumer=true components=2 Rust-resource-provider=false"
    );
    bytes
}
#[derive(Default)]
struct Gate {
    scope: usize,
    accepted: usize,
}
fn sdk_linker(control: Arc<Mutex<Gate>>, pending_io: bool) -> Linker<Shared> {
    let mut linker = linker();
    linker
        .root()
        .func_wrap(
            "gate",
            move |mut cx: StoreContextMut<'_, Shared>, (): ()| {
                let trace = cx.data().clone();
                let mut gate = control.lock().unwrap();
                let first = if gate.scope % 2 == 0 { 10 } else { 20 };
                let last = 30 - first;
                let drops = trace.lock().unwrap().destructors.len();
                wasmtime::ensure!(drops <= 1, "SDK gate ran after both caller drops");
                if pending_io {
                    let native = trace.lock().unwrap();
                    if native.polled.len() != 2 {
                        return Ok((false,));
                    }
                    if drops == 0 {
                        wasmtime::ensure!(
                            native.returned.is_empty() && native.released.is_empty(),
                            "first SDK gate was not post-Pending"
                        );
                    } else {
                        wasmtime::ensure!(
                            native.returned == [first]
                                && native.io_drops == [first]
                                && !native.released.contains(&last),
                            "sibling did not remain Pending after actual caller Drop"
                        );
                    }
                } else {
                    let native = trace.lock().unwrap();
                    wasmtime::ensure!(
                        native.started.is_empty()
                            && native.polled.is_empty()
                            && native.returned.is_empty()
                            && native.io_drops.is_empty(),
                        "zero-async-import SDK profile entered Native I/O"
                    );
                }
                wasmtime::ensure!(
                    gate.accepted == drops,
                    "duplicate or out-of-order SDK GC gate"
                );
                cx.gc(None)?;
                gate.accepted += 1;
                if pending_io {
                    release(&trace, if drops == 0 { first } else { last });
                }
                Ok((true,))
            },
        )
        .unwrap();
    linker
}
fn sdk_drivers(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(exports) if depth == 0 => {
                for e in exports {
                    let e = e.unwrap();
                    if e.name.name.starts_with("async-retirement-stats") {
                        names.push(e.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert_eq!(names.len(), 2);
    names
}
#[test]
fn generated_rust_caller_moves_local_owning_packets_with_and_without_native_io() {
    let fixture = fixture();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    for (name, expected) in manifest["source_hashes"].as_object().unwrap() {
        let bytes = std::fs::read(fixture.join(name)).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(bytes)),
            expected.as_str().unwrap(),
            "SDK source {name}"
        );
    }
    let consumer = std::fs::read(fixture.join("consumer.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&consumer)),
        manifest["consumer"]["component_sha256"].as_str().unwrap()
    );
    artifact("local-own-Rust-consumer", &consumer);
    let scopes = std::env::var("SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES")
        .map_or(10_000usize, |v| v.parse().unwrap());
    assert!(scopes >= 16);
    for pending_io in [false, true] {
        let original = compile_sdk(pending_io);
        let observed = local_resource_stats::instrument(&async_owned_result_stats::instrument(
            &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
        ));
        assert!(observed.starts_with(&original));
        for (observe, source) in [(false, original), (true, observed)] {
            artifact(
                &format!("local-own-Rust-pending-{pending_io}-observed-{observe}"),
                &source,
            );
            let drivers = if observe {
                sdk_drivers(&source)
            } else {
                vec![]
            };
            let bytes = compose(&source, &consumer, pending_io);
            artifact(
                &format!("local-own-Rust-pending-{pending_io}-observed-{observe}-composed"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let control = Arc::new(Mutex::new(Gate::default()));
            let mut store = Store::new(engine(), trace.clone());
            store.set_fuel(100_000_000).unwrap();
            macro_rules! healthy {($v:expr)=>{match $v {Ok(v)=>v,Err(e)=>{drop(store);let native=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);panic!("local SDK whole Store consumed before Native-only trace: {e:#};native={native:?}")}}};}
            let instance = healthy!(drive(
                sdk_linker(control.clone(), pending_io).instantiate_async(&mut store, &component)
            ));
            let caller = instance
                .get_export_index(&mut store, None, "consumer-view")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&caller), "exercise")
                .unwrap();
            let exercise =
                healthy!(instance.get_typed_func::<(u32, u32), (u32,)>(&mut store, index));
            let source_view = instance
                .get_export_index(&mut store, None, "source-view")
                .unwrap();
            let mut observations = vec![];
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                    ("resource-stats", 2),
                ] {
                    let index = instance
                        .get_export_index(&mut store, Some(&source_view), name)
                        .unwrap();
                    observations.push((
                        name,
                        bound,
                        healthy!(instance.get_typed_func::<(), (u64,)>(&mut store, index)),
                    ));
                }
            }
            let mut driver_functions = vec![];
            for name in &drivers {
                let index = instance
                    .get_export_index(&mut store, Some(&source_view), name)
                    .unwrap();
                driver_functions.push(healthy!(
                    instance.get_typed_func::<(), (u32,)>(&mut store, index)
                ));
            }
            for static_member in [false, true] {
                let mode = u32::from(static_member) + if pending_io { 0 } else { 2 };
                for scope in 0..scopes {
                    *trace.lock().unwrap() = Trace::default();
                    *control.lock().unwrap() = Gate { scope, accepted: 0 };
                    store.set_fuel(100_000_000).unwrap();
                    let actual =
                        healthy!(drive(exercise.call_async(&mut store, (scope as u32, mode)))).0;
                    assert_eq!(
                        actual, 2,
                        "independent Rust caller must return two real owning resources"
                    );
                    healthy!(store.gc(None));
                    let values = [
                        u64::MAX - (scope % 5) as u64,
                        (1u64 << 63) + 7 + (scope % 7) as u64,
                    ];
                    let first = scope % 2;
                    let last = 1 - first;
                    let tickets = [10, 20];
                    {
                        let native = trace.lock().unwrap();
                        assert_eq!(native.destructors, [values[first], values[last]]);
                        assert_eq!(
                            native.returned,
                            if pending_io {
                                vec![tickets[first], tickets[last]]
                            } else {
                                vec![]
                            }
                        );
                        assert_eq!(native.io_drops, native.returned);
                    }
                    assert_eq!(control.lock().unwrap().accepted, 2);
                    for (name, bound, f) in &observations {
                        let value = healthy!(drive(f.call_async(&mut store, ()))).0;
                        if *name == "resource-stats" {
                            assert_eq!(value >> 32, 0);
                            assert!(value & 0xffff_ffff <= *bound);
                        } else {
                            assert_eq!(value & 0xffff_ffff, 0);
                            assert!(value >> 32 <= *bound);
                        }
                    }
                    for f in &driver_functions {
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                    if scope < 4 || (scope + 1) % 1000 == 0 {
                        println!(
                            "local-own-Rust pending-io={pending_io} observed={observe} static={static_member} scope={scope} caller-Source-destructors=2 callee-disposals=0 exact-wide-Unicode-NUL-nested-packet=true old-own-aliases-expired=true real-drop-with-Pending-sibling=true pool-live=0 pool-slots<=2"
                        );
                    }
                }
                println!(
                    "local-own-Rust pending-io={pending_io} observed={observe} static={static_member} scopes={scopes} pairs={scopes} caller-Source-destructors={} native-IO={} Source-completions={} wait-entry-GC={} actual-post-Pending-GC={} destructor-GC={} return-GC={scopes} owning-param-result=true moved-handles-never-reused=true drivers={} live=0",
                    2 * scopes,
                    if pending_io { 2 * scopes } else { 0 },
                    if pending_io { 0 } else { 2 * scopes },
                    if pending_io { 2 * scopes } else { 0 },
                    2 * scopes,
                    2 * scopes,
                    drivers.len()
                );
            }
        }
    }
}
