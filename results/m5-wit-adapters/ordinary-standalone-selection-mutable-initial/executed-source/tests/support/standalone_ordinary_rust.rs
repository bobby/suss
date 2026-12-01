//! Independent generated Rust caller for Source-only ordinary suspension.
use super::{artifact, canonical_stats, drive, engine, wake_stats};
use std::{future::Future, pin::pin, task::Poll};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker},
};
const API: &str = "test:standalone-ordinary/api@1.0.0";
fn compose(source: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut component = wasm_encoder::Component::new();
    for bytes in [source, consumer] {
        component.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [] as [(&str, ComponentExportKind, u32); 0]);
    component.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: API,
    });
    component.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(API, ComponentExportKind::Instance, 1)]);
    component.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("source-view", ComponentExportKind::Instance, 0, None);
    exports.export("consumer-view", ComponentExportKind::Instance, 2, None);
    component.section(&exports);
    let bytes = component.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    // Both nested components are retained exactly, not rebuilt by composition.
    for nested in [source, consumer] {
        assert_eq!(
            bytes
                .windows(nested.len())
                .filter(|part| *part == nested)
                .count(),
            1
        );
    }
    bytes
}
#[test]
fn generated_rust_calls_ordinary_source_completions_with_exact_data_and_cleanup() {
    use sha2::{Digest, Sha256};
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-standalone-ordinary-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    for (name, hash) in manifest["sources"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            hash.as_str().unwrap(),
            "fixture source {name}"
        );
    }
    let checked = std::fs::read(fixture.join("consumer.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&checked)),
        manifest["component"]["sha256"].as_str().unwrap()
    );
    assert_eq!(
        checked.len() as u64,
        manifest["component"]["bytes"].as_u64().unwrap()
    );
    let consumer = if let Some(path) = std::env::var_os("SUSS_STANDALONE_ORDINARY_RUST_CONSUMER") {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes, checked, "fresh deterministic fixture");
        bytes
    } else {
        checked
    };
    artifact("ordinary-rust-consumer", &consumer);
    let options = AotOptions {
        exports: ["run", "run-alt", "ready", "signal", "view"]
            .into_iter()
            .map(|name| (format!("{API}#{name}"), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "ordinary-rust compiler-source-sha256={} selected-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(
        &fixture.join("app.sus"),
        &fixture.join("api.wit"),
        Some("suss"),
        &[],
        &options,
    )
    .unwrap();
    let observed = wake_stats::instrument_drivers(&canonical_stats::instrument(&original), 2);
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_STANDALONE_ORDINARY_RUST_SCOPES")
        .map_or(10_000, |value| value.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("ordinary-rust-source-observed-{observe}"), &bytes);
        let source_component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            source_component.component_type().imports(engine()).count(),
            0
        );
        let composed = compose(&bytes, &consumer);
        artifact(
            &format!("ordinary-rust-composed-observed-{observe}"),
            &composed,
        );
        let component = Component::new(engine(), &composed).unwrap();
        assert_eq!(component.component_type().imports(engine()).count(), 0);
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance =
            match drive(Linker::<()>::new(engine()).instantiate_async(&mut store, &component)) {
                Ok(value) => value,
                Err(error) => {
                    drop(store);
                    panic!("whole Store consumed before Rust initialization trace: {error:#}")
                }
            };
        let source = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let api = instance
            .get_export_index(&mut store, Some(&source), API)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "ready")
            .unwrap();
        let ready = instance
            .get_typed_func::<(u32, u32), (bool,)>(&mut store, index)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "signal")
            .unwrap();
        let signal = instance
            .get_typed_func::<(u32, u32, u64, bool), (bool,)>(&mut store, index)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "view")
            .unwrap();
        let view = instance
            .get_typed_func::<(), ((u32, u32, u32, u32, u32),)>(&mut store, index)
            .unwrap();
        let caller = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&caller), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32,), ((u64, u32),)>(&mut store, index)
            .unwrap();
        let counters = if observe {
            ["wake-stats", "driver-stats", "driver-stats-1"]
                .into_iter()
                .map(|name| {
                    let index = instance
                        .get_export_index(&mut store, Some(&source), name)
                        .unwrap();
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, index)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let memory = observe.then(|| {
            let index = instance
                .get_export_index(&mut store, Some(&source), "canonical-stats")
                .unwrap();
            instance
                .get_typed_func::<(), (u64,)>(&mut store, index)
                .unwrap()
        });
        let mut failure = None;
        let mut caught = 0;
        let mut completed = 0;
        for scope in 0..scopes {
            store.set_fuel(100_000_000).unwrap();
            let mode = scope % 11 % 4;
            let ticket = scope + 1;
            let mut phase = 0;
            let mut collections = 0;
            let outcome = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(exercise.call_concurrent(accessor, (scope,)));
                std::future::poll_fn(|cx| {
                    match call.as_mut().poll(cx) {
                        Poll::Ready(result) => return Poll::Ready(result),
                        Poll::Pending => (),
                    }
                    let step = accessor.with(|mut access| -> wasmtime::Result<()> {
                        let mut store = access.as_context_mut();
                        if phase < 2 && ready.call(&mut store, (ticket, phase))?.0 {
                            store.gc(None)?;
                            collections += 1;
                            assert!(
                                signal
                                    .call(
                                        &mut store,
                                        (
                                            ticket,
                                            phase,
                                            17 + u64::from(scope % 7),
                                            phase == 0 && mode == 3
                                        )
                                    )?
                                    .0
                            );
                            phase += 1;
                        }
                        Ok(())
                    });
                    if let Err(error) = step {
                        return Poll::Ready(Err(error));
                    }
                    cx.waker().wake_by_ref();
                    Poll::Pending
                })
                .await
            }))
            .and_then(|value| value);
            let ((wide, actual_mode),) = match outcome {
                Ok(value) => value,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            };
            assert_eq!(
                (phase, collections),
                (2, 2),
                "both actual body/cleanup suspension and checked GC"
            );
            let expected =
                [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope as usize % 5];
            assert_eq!((wide, actual_mode), (expected, mode));
            caught += u32::from(mode >= 2);
            match view.call(&mut store, ()) {
                Ok((state,)) => assert_eq!(state, (ticket, ticket, caught, ticket, 0)),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            if let Err(error) = drive(store.gc_async(None)) {
                failure = Some(error);
                break;
            }
            for counter in &counters {
                match counter.call(&mut store, ()) {
                    Ok((live,)) => assert_eq!(live, 0),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            if failure.is_some() {
                break;
            }
            if let Some(memory) = memory {
                match memory.call(&mut store, ()) {
                    Ok((live,)) => assert_eq!(live, 0),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            if failure.is_some() {
                break;
            }
            completed += 1;
        }
        drop(store);
        if let Some(error) = failure {
            panic!(
                "whole failed Store consumed before Rust-only generated caller trace: observed={observe} completed={completed} error={error:#}"
            );
        }
        assert_eq!(completed, scopes);
        println!(
            "ordinary-rust observed={observe} scopes={completed} exact-generated-values=true unicode-wide-nested=true typed-source-rejection-cycles=true source-only-body-cleanup-Pending=true checked-pending-GC={} checked-return-GC={completed} source-gates=0 wake-driver-canonical=0-if-observed pure-outer=true",
            2 * completed
        );
    }
}
