//! Shared Wasmtime configuration and exact-component checks for typed WIT fixtures.
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    path::Path,
    pin::pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
use wasmtime::{Config, Engine};
pub(super) fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .cranelift_opt_level(wasmtime::OptLevel::None)
            .wasm_component_model(true)
            .wasm_component_model_async(true)
            .wasm_component_model_error_context(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .concurrency_support(true)
            .consume_fuel(true);
        Engine::new(&config).unwrap()
    })
}
struct ThreadWake(std::thread::Thread);
impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}
pub(super) fn drive<F, T>(future: F) -> wasmtime::Result<T>
where
    F: Future<Output = wasmtime::Result<T>>,
{
    drive_for(future, Duration::from_secs(120))
}
pub(super) fn drive_for<T>(
    future: impl Future<Output = wasmtime::Result<T>>,
    timeout: Duration,
) -> wasmtime::Result<T> {
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    let started = Instant::now();
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if started.elapsed() >= timeout {
                    return Err(wasmtime::Error::msg("typed WIT interop operation stalled"));
                }
                std::thread::park_timeout(Duration::from_millis(1));
            }
        }
    }
}

pub(super) fn compose(
    provider: &[u8],
    consumer: &[u8],
    source_components: u32,
    label: &str,
) -> Vec<u8> {
    connect(provider, consumer, source_components, label, None)
}

pub(super) fn connect(
    provider: &[u8],
    consumer: &[u8],
    source_components: u32,
    label: &str,
    root: Option<&str>,
) -> Vec<u8> {
    use wasm_encoder::*;
    let (name, kind, item, caller) = match root {
        None => ("api", ComponentExportKind::Instance, 1, 2),
        Some(name) => (name, ComponentExportKind::Func, 0, 1),
    };
    let mut outer = wasm_encoder::Component::new();
    for bytes in [provider, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    if root.is_some() {
        // The SDK control world imports its two equality-bounded WIT types.
        // A nested instantiation must supply them even when calling only receive.
        use PrimitiveValType::{U32, U64};
        let mut types = ComponentTypeSection::new();
        types.defined_type().future(Some(U64.into()));
        types.defined_type().record([
            ("scope", U32),
            ("mode", U32),
            ("value", U64),
            ("write-pending", U32),
            ("read-pending", U32),
            ("fallbacks", U32),
        ]);
        outer.section(&types);
        instances.instantiate(
            0,
            [
                ("endpoint", ComponentExportKind::Type, 0),
                ("outcome", ComponentExportKind::Type, 1),
            ],
        );
    } else {
        instances.instantiate(0, [] as [(&str, ComponentExportKind, u32); 0]);
    }
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind,
        name,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(name, kind, item)]);
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("caller-view", ComponentExportKind::Instance, caller, None);
    if root.is_none() {
        // The SDK provider references private equality-bound types. Only the
        // Suss caller is part of the public surface of this composition.
        exports.export("source-view", ComponentExportKind::Instance, 0, None);
    }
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
    assert_eq!(nested, [provider, consumer]);
    println!(
        "{label} composition exact-provider=true exact-consumer=true components=2 Suss-components={source_components} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}

pub(super) fn verified_component(fixture: &Path, name: &str) -> Vec<u8> {
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let inputs = manifest["source_hashes"].as_object().unwrap();
    assert!(!inputs.is_empty());
    for (path, digest) in inputs {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(path)).unwrap())
            ),
            digest.as_str().unwrap(),
            "fixture source {path}"
        );
    }
    let bytes = std::fs::read(fixture.join(format!("{name}.wasm"))).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        manifest["artifacts"][name]["component_sha256"]
            .as_str()
            .unwrap()
    );
    bytes
}

pub(super) fn cancellation_caller(label: &str, source: &[u8], template: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let (mut depth, mut replaced) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let p = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = p.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    outer.section(&RawSection { id, data: source });
                    replaced += 1;
                } else {
                    outer.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match p {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(replaced, 1);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    println!(
        "{label} composition exact-source=true exact-other-template-sections=true bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}
