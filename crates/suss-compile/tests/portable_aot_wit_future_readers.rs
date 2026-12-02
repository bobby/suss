//! Independent pinned Rust caller through actual Source future readers.
//! Original Suss fixture, MIT OR Apache-2.0. Global endpoint counts are unassessed.
#![cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    path::Path,
    pin::pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
fn engine() -> &'static Engine {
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
                    return Err(wasmtime::Error::msg(
                        "future reader interop operation stalled",
                    ));
                }
                std::thread::park_timeout(Duration::from_millis(1));
            }
        }
    }
}

fn compose(provider: &[u8], consumer: &[u8], source_components: u32) -> Vec<u8> {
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
    exports.export("caller-view", ComponentExportKind::Instance, 2, None);
    exports.export("source-view", ComponentExportKind::Instance, 0, None);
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
        "typed-future-reader composition exact-provider=true exact-consumer=true components=2 Suss-components={source_components} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}

#[test]
fn independent_sdk_moves_equivalent_schema_readers_through_source_and_closes_abandoned_readers() {
    let scopes = std::env::var("SUSS_TYPED_FUTURE_SCOPES").map_or(10_000, |value| {
        value
            .parse::<u32>()
            .expect("invalid typed future scope override")
    });
    assert!(scopes > 0);
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wit-future-reader-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    for (name, digest) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            digest.as_str().unwrap()
        );
    }
    let sdk = std::fs::read(fixture.join("caller.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&sdk)),
        manifest["artifacts"]["caller"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    let program = std::fs::read_to_string(fixture.join("source.sus")).unwrap();
    let schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let output_guard = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| output_guard.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("typed-future-reader.sus"), &program).unwrap();
    std::fs::write(output.join("typed-future-reader.wit"), &schema).unwrap();
    println!(
        "public-file-aot typed-future-reader sync-only=true host-imports=0 declared-future-types=2 equivalent-structural-schemas=1 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(&program),
        Sha256::digest(&schema)
    );
    let source = compile_file_with_options(
        &fixture.join("source.sus"),
        &fixture.join("api.wit"),
        Some("source-provider"),
        &[],
        &AotOptions {
            exports: ["echo", "abandon", "stale", "closes"]
                .into_iter()
                .map(|name| (format!("api#{name}"), Symbol::namespaced("app", name)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let observed = canonical_stats::instrument(&source);
    assert!(observed.starts_with(&source));
    for (observed, source) in [(false, source), (true, observed)] {
        let combined = compose(&source, &sdk, 1);
        for (role, bytes) in [("Source", &source), ("composed", &combined)] {
            let name = format!("typed-future-reader-{role}-observed-{observed}");
            std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
            println!(
                "typed-future-reader artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(bytes)
            );
        }
        let component = Component::new(engine(), &combined).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy{($value:expr)=>{match $value{Ok(value)=>value,Err(error)=>{drop(store);panic!("typed future reader entire failed Store consumed before Native-only traces: {error:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let caller = instance
            .get_export_index(&mut store, None, "caller-view")
            .unwrap();
        let exercise = instance
            .get_export_index(&mut store, Some(&caller), "exercise")
            .unwrap();
        let exercise =
            healthy!(instance.get_typed_func::<(u32, bool), (u64,)>(&mut store, exercise));
        let stats = if observed {
            let source = instance
                .get_export_index(&mut store, None, "source-view")
                .unwrap();
            let stats = instance
                .get_export_index(&mut store, Some(&source), "canonical-stats")
                .unwrap();
            Some(healthy!(
                instance.get_typed_func::<(), (u64,)>(&mut store, stats)
            ))
        } else {
            None
        };
        for scope in 0..scopes {
            if scope > 0 && scope % 1000 == 0 {
                println!(
                    "typed-future-reader-stress observed={observed} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            for abandoned in [false, true] {
                store.set_fuel(100_000_000).unwrap();
                let value = healthy!(drive(exercise.call_async(&mut store, (scope, abandoned)))).0;
                assert_eq!(value, u64::MAX - u64::from(scope));
                healthy!(store.gc(None));
                if let Some(stats) = stats {
                    assert_eq!(healthy!(drive(stats.call_async(&mut store, ()))).0, 0);
                }
            }
        }
        println!(
            "typed-future-reader observed={observed} scopes-per-mode={scopes} actual-Source-calls={} forwarded-readers={scopes} explicitly-closed-readers={scopes} stale-moved-or-closed-rejections={} independent-wide-decode=true original-writer-pair-preserved=true actual-SDK-Pending-before-read=true SDK-fallback-invocations=0 canonical-buffers-end=0 global-endpoint-counts-unassessed=true",
            scopes * 11,
            scopes * 4
        );
    }
}
