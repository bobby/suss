//! SDK-only toolchain route controls. MIT OR Apache-2.0.
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    path::Path,
    pin::pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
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
fn drive<F, T>(future: F) -> wasmtime::Result<T>
where
    F: Future<Output = wasmtime::Result<T>>,
{
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    let started = Instant::now();
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                if started.elapsed() >= Duration::from_secs(120) {
                    return Err(wasmtime::Error::msg("SDK-only control operation stalled"));
                }
                std::thread::park_timeout(Duration::from_millis(1));
            }
        }
    }
}

fn compose(provider: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    for bytes in [provider, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [] as [(&str, ComponentExportKind, u32); 0]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: "api",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [("api", ComponentExportKind::Instance, 1)]);
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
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
    assert_eq!(nested, [provider, consumer]);
    println!(
        "error-context-SDK-control composition exact-provider=true exact-consumer=true components=2 Suss-components=0 bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}
#[test]
fn pinned_sdk_error_context_routes_characterize_supported_and_unsupported_lifetimes() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-controls");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let sources = fixture.clone();
    for (name, expected) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(sources.join(name)).unwrap())
            ),
            expected.as_str().unwrap(),
            "SDK source {name}"
        );
    }
    let mut components = vec![];
    for role in ["provider", "consumer"] {
        let bytes = std::fs::read(fixture.join(format!("{role}.wasm"))).unwrap();
        assert_eq!(
            bytes.len() as u64,
            manifest["artifacts"][role]["component_bytes"]
                .as_u64()
                .unwrap()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            manifest["artifacts"][role]["component_sha256"]
                .as_str()
                .unwrap()
        );
        components.push(bytes);
    }
    let bytes = compose(&components[0], &components[1]);
    let output_guard = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_ERROR_CONTEXT_SDK_CONTROL_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| output_guard.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("sdk-control-composed.wasm"), &bytes).unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    // Dependency characterization: known unsupported modes never count as
    // successful interoperability. An unexpected pass or different failure
    // requires updating the pinned baseline, not silently accepting it.
    let mut failures = vec![];
    let mut supported = vec![];
    for mode in 0..5u32 {
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let linker = Linker::<()>::new(engine());
        let instance = match drive(linker.instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => {
                drop(store);
                println!(
                    "error-context-SDK-control mode={mode} whole-Store-consumed-before-Native-only-error=true phase=instantiate error={error:#}"
                );
                panic!("unexpected pre-runtime SDK control failure after whole-Store retirement");
            }
        };
        let view = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&view), "exercise")
            .unwrap();
        let exercise = match instance.get_typed_func::<(u32, u32), (u32,)>(&mut store, index) {
            Ok(exercise) => exercise,
            Err(error) => {
                drop(store);
                println!(
                    "error-context-SDK-control mode={mode} whole-Store-consumed-before-Native-only-error=true phase=typecheck error={error:#}"
                );
                panic!("unexpected pre-runtime SDK control failure after whole-Store retirement");
            }
        };
        let mut failed = None;
        for scope in 0..16u32 {
            store.set_fuel(100_000_000).unwrap();
            match drive(exercise.call_async(&mut store, (scope, mode))) {
                Ok((actual,)) => {
                    if actual != scope {
                        drop(store);
                        panic!(
                            "SDK decoded result mismatch after whole-Store retirement: mode={mode} scope={scope} actual={actual}"
                        );
                    }
                }
                Err(error) => {
                    failed = Some((scope, error));
                    break;
                }
            }
            if let Err(error) = store.gc(None) {
                failed = Some((scope, error));
                break;
            }
        }
        drop(store);
        if let Some((scope, error)) = failed {
            println!(
                "error-context-SDK-control mode={mode} scope={scope} whole-Store-consumed-before-Native-only-error=true phase=runtime error={error:#}"
            );
            let native_error = format!("{error:#}");
            assert!(
                [1, 3, 4].contains(&mode)
                    && scope == 0
                    && native_error.ends_with("unknown handle index 1"),
                "unexpected SDK runtime failure after whole-Store retirement: mode={mode} scope={scope}: {native_error}"
            );
            failures.push(mode);
        } else {
            supported.push(mode);
            println!(
                "error-context-SDK-control mode={mode} scopes=16 decoded-messages=true Unicode-NUL-empty=true same-Store-identity-unassessed=true global-refcounts-unassessed=true Suss-runtime-cases=0"
            );
        }
    }
    assert_eq!(
        supported,
        [0, 2],
        "SDK support changed; update the explicit pinned baseline"
    );
    assert_eq!(
        failures,
        [1, 3, 4],
        "SDK failures changed; update the explicit pinned baseline"
    );
    println!(
        "error-context-SDK-characterization supported-modes={supported:?} unsupported-modes={failures:?} unsupported-counted-as-interoperability-success=false Suss-runtime-cases=0"
    );
}
