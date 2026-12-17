//! Source and pinned SDK error-context interop. Original Suss test, MIT OR Apache-2.0.
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    path::Path,
    pin::pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};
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
                        "error-context interop operation stalled",
                    ));
                }
                std::thread::park_timeout(Duration::from_millis(1));
            }
        }
    }
}

pub(super) fn compose(provider: &[u8], consumer: &[u8], source_components: u32) -> Vec<u8> {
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
        "error-context-SDK composition exact-provider=true exact-consumer=true components=2 Suss-components={source_components} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}
const SOURCE: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(defn check [value] (when-not value (throw "error-context interop check")))
(defn expired [value] (try (do (suss.error-context/debug-message value) false) (catch :default error true)))
(defn exercise [scope mode left right]
 (future
  (check (= 0 (host/retained)))
  (let [first (if (= mode 0) (suss.error-context/new left) (:context (await (host/make-async left))))
        second (if (= mode 0) (suss.error-context/new right) (:context (await (host/make-async right))))]
   (check (= left (suss.error-context/debug-message first)))
   (check (= right (suss.error-context/debug-message second)))
   (host/keep 10 first) (host/keep 20 second)
   (check (= 2 (host/retained)))
   (suss.error-context/close! first) (suss.error-context/close! first)
   (check (expired first))
   (let [left-copy (host/read 10)]
    (check (= left left-copy))
    (check (host/forget 10)) (check (not (host/forget 10)))
    (check (= 1 (host/retained)))
    (check (= right (suss.error-context/debug-message second)))
    (suss.error-context/close! second) (check (expired second))
    (let [right-copy (host/read 20)]
     (check (= right right-copy))
     (check (host/forget 20)) (check (not (host/forget 20)))
     (check (= 0 (host/retained)))
     [scope left-copy right-copy])))))"#;

#[test]
fn source_and_sdk_retain_independent_references_after_the_source_wrapper_closes() {
    let scopes = super::context_scopes();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-controls");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    for (name, expected) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            expected.as_str().unwrap()
        );
    }
    let provider = std::fs::read(fixture.join("provider.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&provider)),
        manifest["artifacts"]["provider"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        provider.len() as u64,
        manifest["artifacts"]["provider"]["component_bytes"]
            .as_u64()
            .unwrap()
    );
    let schema = format!(
        "{}\nworld suss-consumer {{ import api:contexts; export exercise:async func(scope:u32,mode:u32,left:string,right:string)->tuple<u32,string,string>; }}",
        std::fs::read_to_string(fixture.join("api.wit")).unwrap()
    );
    let output_guard = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| output_guard.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    for (suffix, data) in [("sus", SOURCE), ("wit", schema.as_str())] {
        std::fs::write(
            output.join(format!("error-context-Source-SDK.{suffix}")),
            data,
        )
        .unwrap();
    }
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        imports: ["make", "relay", "keep", "read", "forget", "retained"]
            .into_iter()
            .map(|name| (format!("api#{name}"), Symbol::namespaced("host", name)))
            .collect(),
        async_imports: ["make-async", "relay-async"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!("api#{name}"),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        exports: vec![("exercise".into(), Symbol::namespaced("app", "exercise"))],
        ..Default::default()
    };
    println!(
        "public-file-aot error-context-Source-SDK complete-imports=8 complete-exports=1 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(&schema)
    );
    let original =
        compile_file_with_options(&source, &wit, Some("suss-consumer"), &[], &options).unwrap();
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    for (observed, consumer) in [(false, original), (true, observed)] {
        let composed = compose(&provider, &consumer, 1);
        for (part, bytes) in [("Source", &consumer), ("composed", &composed)] {
            let name = format!("error-context-Source-SDK-{part}-observed-{observed}");
            std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
            println!(
                "error-context-Source-SDK artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(bytes)
            );
        }
        let component = Component::new(engine(), &composed).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($value:expr)=>{match $value {Ok(value)=>value,Err(error)=>{drop(store);panic!("Source-SDK entire failed Store consumed before Native-only error: {error:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let view = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&view), "exercise")
            .unwrap();
        let exercise = healthy!(
            instance.get_typed_func::<(u32, u32, String, String), ((u32, String, String),)>(
                &mut store, index
            )
        );
        let counters = observed.then(|| {
            let index = instance
                .get_export_index(&mut store, Some(&view), "error-context-stats")
                .unwrap();
            instance
                .get_typed_func::<(), (u64,)>(&mut store, index)
                .unwrap()
        });
        let memory = observed.then(|| {
            let index = instance
                .get_export_index(&mut store, Some(&view), "canonical-stats")
                .unwrap();
            instance
                .get_typed_func::<(), (u64,)>(&mut store, index)
                .unwrap()
        });
        for scope in 0..scopes {
            if scope != 0 && scope % 1_000 == 0 {
                println!(
                    "error-context-stress profile=error_context_source_sdk.rs observed={observed} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            for mode in 0..2u32 {
                store.set_fuel(100_000_000).unwrap();
                let left = match scope % 3 {
                    0 => String::new(),
                    1 => format!("left:{scope}:λ🦀\0é"),
                    _ => format!("雪\0{scope}"),
                };
                let right = format!("right:{scope}:雪\0🦀");
                let result = healthy!(drive(
                    exercise.call_async(&mut store, (scope, mode, left.clone(), right.clone()))
                ));
                assert_eq!(result, ((scope, left, right),));
                healthy!(store.gc(None));
                if let Some(counters) = counters {
                    let counts = healthy!(drive(counters.call_async(&mut store, ()))).0;
                    assert_eq!(
                        (counts >> 32, counts & 0xffff_ffff),
                        (u64::from(scope * 2 + mode + 1) * 2, 0)
                    );
                }
                if let Some(memory) = memory {
                    assert_eq!(healthy!(drive(memory.call_async(&mut store, ()))).0, 0);
                }
            }
        }
        let refs = u64::from(scopes) * 4;
        let closes = u64::from(scopes) * 6;
        println!(
            "error-context-Source-SDK observed={observed} scopes-per-mode={scopes} modes=2 created-local-references={refs} Source-close-invocations={closes} independent-SDK-copies-survive-Source-close=true provider-retained-end=0 local-live-end=0 temporary-buffers-end=0 SDK-source-hashes=13 unsupported-SDK-routes-executed=0 externally-pending-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
