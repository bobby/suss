//! Reuse the independently generated, pinned Rust provider from
//! wit_interop_rust_resources; no Rust guest or nominalization is duplicated.
use super::{IoOperation, Probe, artifact, canonical_stats, drive, engine};
use std::{sync::Arc, sync::atomic::Ordering, task::Poll};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasm_encoder::*;
use wasmtime::{
    AsContextMut, Store,
    component::{Component as Executable, Linker, Val},
};

const PROVIDER: &str = "fixture:rust-resources/provider@0.1.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [value]
 (future
  (let [initial (host/open value) identity (host/identity initial)
        owner (host/relay initial)
        moved? (try (host/read initial) false (catch :default error true))]
   (try
    (let [before (host/read owner) echoed (host/echo before)
          reply (await (host/wait value))]
     (list identity (host/identity owner) (host/read owner) reply echoed moved?))
    (finally (suss.resource/close! owner))))))"#;

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn provider() -> (std::path::PathBuf, Vec<u8>) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-resource-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
    for (name, expected) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            sha(&std::fs::read(root.join(name)).unwrap()),
            expected.as_str().unwrap(),
            "unrecorded generated resource provider source change: {name}"
        );
    }
    let checked = std::fs::read(root.join("provider.wasm")).unwrap();
    assert_eq!(
        checked.len() as u64,
        manifest["component_bytes"].as_u64().unwrap()
    );
    assert_eq!(
        sha(&checked),
        manifest["component_sha256"].as_str().unwrap()
    );
    let selected = std::env::var_os("SUSS_WIT_RUST_RESOURCE_COMPONENT")
        .map_or(checked, |path| std::fs::read(path).unwrap());
    artifact("mixed-resource-rust-provider", &selected);
    (root, selected)
}
pub(super) fn compose(rust: &[u8], suss: &[u8]) -> Vec<u8> {
    // This new outer component only connects the exact two nested artifacts
    // and an ordinary root async import. It does not patch either artifact.
    let mut outer = Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .async_(true)
        .params([("value", PrimitiveValType::U64)])
        .result(Some(PrimitiveValType::U64.into()));
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("wait", ComponentTypeRef::Func(0));
    outer.section(&imports);
    for data in [rust, suss] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [] as [(&str, ComponentExportKind, u32); 0]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: PROVIDER,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        1,
        [
            (PROVIDER, ComponentExportKind::Instance, 1),
            ("wait", ComponentExportKind::Func, 0),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("rust", ComponentExportKind::Instance, 0, None);
    exports.export("suss", ComponentExportKind::Instance, 2, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let mut depth = 0;
    let mut nested = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested.push(
                        &bytes[usize::try_from(unchecked_range.start).unwrap()
                            ..usize::try_from(unchecked_range.end).unwrap()],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert_eq!(nested, [rust, suss], "exact executing nested components");
    bytes
}
fn u32_value(value: Val) -> u32 {
    let Val::U32(value) = value else {
        panic!("u32 field")
    };
    value
}
#[test]
fn generated_rust_resource_keeps_identity_after_move_and_ordinary_await() {
    let (fixture, rust) = provider();
    let dir = tempfile::tempdir().unwrap();
    let wit = dir.path().join("api.wit");
    let source = dir.path().join("app.sus");
    let mut schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    schema.push_str(
        r#"
world async-consumer {
 import provider;
 import wait:async func(value:u64)->u64;
 export run:async func(value:u64)->tuple<u32,u32,u64,u64,u64,bool>;
}"#,
    );
    std::fs::write(&wit, schema).unwrap();
    std::fs::write(&source, SOURCE).unwrap();
    let mappings = [
        ("[constructor]counter", "open"),
        ("[method]counter.read", "read"),
        ("[method]counter.identity", "identity"),
        ("[static]counter.echo", "echo"),
        ("[constructor]other", "open-other"),
        ("relay", "relay"),
        ("consume", "consume"),
        ("consume-error", "consume-error"),
        ("checked", "checked"),
        ("pair", "pair"),
        ("mixed", "mixed"),
        ("borrow-pair", "borrow-pair"),
        ("consume-bundle", "consume-bundle"),
        ("statistics", "statistics"),
        ("trap", "trap"),
    ];
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("async-consumer"),
        &[],
        &AotOptions {
            exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
            imports: mappings
                .into_iter()
                .map(|(path, name)| {
                    (
                        format!("{PROVIDER}#{path}"),
                        Symbol::namespaced("host", name),
                    )
                })
                .collect(),
            async_imports: vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            ..Default::default()
        },
    )
    .unwrap();
    artifact("mixed-resource-rust-original", &original);
    let observed = canonical_stats::instrument(&original);
    assert!(observed.starts_with(&original));
    artifact("mixed-resource-rust-observed", &observed);
    for (observe, suss) in [(false, &original), (true, &observed)] {
        let bytes = compose(&rust, suss);
        artifact(
            if observe {
                "mixed-resource-rust-composed-observed"
            } else {
                "mixed-resource-rust-composed-original"
            },
            &bytes,
        );
        let component = Executable::new(engine(), &bytes).unwrap();
        let names = component
            .component_type()
            .imports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["wait"]);
        let mut linker = Linker::<Arc<Probe>>::new(engine());
        linker
            .root()
            .func_new_concurrent("wait", |accessor, _, params, results| {
                let [Val::U64(value)] = params else {
                    panic!("ordinary u64 wait")
                };
                let value = *value;
                let probe = accessor.with(|mut access| access.as_context_mut().data().clone());
                probe.io_starts.fetch_add(1, Ordering::SeqCst);
                let operation = IoOperation(probe.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        probe.io_pending_polls.fetch_add(1, Ordering::SeqCst);
                        if first {
                            first = false;
                            cx.waker().wake_by_ref();
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::U64(value ^ 0x55aa);
                    Ok(())
                })
            })
            .unwrap();
        let probe = Arc::new(Probe::default());
        let mut store = Store::new(engine(), probe.clone());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let suss_index = instance.get_export_index(&mut store, None, "suss").unwrap();
        let run_index = instance
            .get_export_index(&mut store, Some(&suss_index), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(u64,), ((u32, u32, u64, u64, u64, bool),)>(&mut store, run_index)
            .unwrap();
        let rust_index = instance.get_export_index(&mut store, None, "rust").unwrap();
        let provider_index = instance
            .get_export_index(&mut store, Some(&rust_index), PROVIDER)
            .unwrap();
        let stats_index = instance
            .get_export_index(&mut store, Some(&provider_index), "statistics")
            .unwrap();
        let stats = instance.get_func(&mut store, stats_index).unwrap();
        let memory = observe.then(|| {
            let index = instance
                .get_export_index(&mut store, Some(&suss_index), "canonical-stats")
                .unwrap();
            instance
                .get_typed_func::<(), (u64,)>(&mut store, index)
                .unwrap()
        });
        for (round, value) in [u64::MAX - 10, (1u64 << 63) + 17, 0]
            .into_iter()
            .enumerate()
        {
            store.set_fuel(100_000_000).unwrap();
            let actual =
                drive(store.run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, (value,)).await
                }))
                .unwrap()
                .unwrap()
                .0;
            let n = round as u32 + 1;
            assert_eq!(actual, (n, n, value, value ^ 0x55aa, value, true));
            store.gc(None).unwrap();
            let mut result = [Val::Bool(false)];
            drive(stats.call_async(&mut store, &[], &mut result)).unwrap();
            let Val::Record(fields) = result[0].clone() else {
                panic!("Rust counters")
            };
            let mut fields = fields
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>();
            for (name, expected) in [("calls", 7 * n), ("opened", n), ("dropped", n), ("live", 0)] {
                assert_eq!(u32_value(fields.remove(name).unwrap()), expected, "{name}");
            }
            let Val::List(order) = fields.remove("drop-order").unwrap() else {
                panic!("drop order")
            };
            assert_eq!(
                order.into_iter().map(u32_value).collect::<Vec<_>>(),
                (1..=n).collect::<Vec<_>>()
            );
            assert!(fields.is_empty());
            assert_eq!(probe.io_starts.load(Ordering::SeqCst), n as usize);
            assert_eq!(probe.io_drops.load(Ordering::SeqCst), n as usize);
            assert!(probe.io_pending_polls.load(Ordering::SeqCst) >= 2 * n as usize);
            if let Some(memory) = memory {
                assert_eq!(drive(memory.call_async(&mut store, ())).unwrap().0, 0);
            }
            println!(
                "mixed-resource-rust observed={observe} round={round} value={value} physical-id={n} source-old-carrier-rejected=true rust-live=0 rust-drops={n} native-drops={n}"
            );
        }
    }
}
