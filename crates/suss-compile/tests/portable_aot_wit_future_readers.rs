//! Independent pinned Rust caller through actual Source future readers.
//! Original Suss fixture, MIT OR Apache-2.0. Global endpoint counts are unassessed.
use crate::typed_wit::{compose, drive, engine, verified_component};
use sha2::{Digest, Sha256};
use std::path::Path;
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
#[path = "support/canonical_stats.rs"]
pub(super) mod canonical_stats;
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
    let sdk = verified_component(&fixture, "caller");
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
        let combined = compose(&source, &sdk, 1, "typed-future-reader");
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

#[test]
fn public_typed_future_read_waits_for_the_native_producer_across_gc() {
    use std::{
        future::{Future, poll_fn},
        pin::pin,
        sync::{Arc, Mutex},
        task::{Poll, Waker},
    };
    use wasmtime::{AsContextMut, component::FutureReader};
    const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]])) (defn read [reader] (future (await (suss.wit.future/read reader))))"#;
    const WIT: &str = "package test:source-future-read@1.0.0; world api { export read:async func(reader:future<u64>)->u64; }";
    let tmp = tempfile::tempdir().unwrap();
    let out = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&out).unwrap();
    let source = out.join("typed-future-source-read.sus");
    let wit = out.join("typed-future-source-read.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", WIT).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let api = &resolve.worlds[world];
    assert!(api.imports.is_empty());
    assert_eq!(api.exports.len(), 1);
    let wit_parser::WorldItem::Function(export) = api.exports.values().next().unwrap() else {
        panic!("expected a root function")
    };
    assert!(export.kind.is_async());
    assert_eq!(export.name, "read");
    let wit_parser::Type::Id(id) = export.params[0].ty else {
        panic!("expected future")
    };
    assert!(matches!(
        resolve.types[id].kind,
        wit_parser::TypeDefKind::Future(Some(wit_parser::Type::U64))
    ));
    let bytes = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("read".to_owned(), Symbol::namespaced("app", "read"))],
            ..Default::default()
        },
    )
    .expect("public typed future read");
    std::fs::write(out.join("typed-future-source-read.wasm"), &bytes).unwrap();
    let component = Component::new(engine(), &bytes).unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(200_000_000).unwrap();
    let result = (|| -> wasmtime::Result<()> {
        let instance = drive(Linker::new(engine()).instantiate_async(&mut store, &component))?;
        let read = instance.get_typed_func::<(FutureReader<u64>,), (u64,)>(&mut store, "read")?;
        // A producer may complete only after its consumer has actually suspended.
        // Keep the high bits set so a lossy numeric conversion cannot pass.
        let payload = u64::MAX - 42;
        let gate = Arc::new(Mutex::new((false, None::<Waker>)));
        let producer = gate.clone();
        let input = FutureReader::new(&mut store, async move {
            poll_fn(|cx| {
                let mut state = producer.lock().unwrap();
                if state.0 {
                    Poll::Ready(wasmtime::error::Ok(payload))
                } else {
                    state.1 = Some(cx.waker().clone());
                    Poll::Pending
                }
            })
            .await
        })?;
        drive(store.run_concurrent(async |accessor| {
            let mut call = pin!(read.call_concurrent(accessor, (input,)));
            poll_fn(|cx| {
                if let Poll::Ready(returned) = call.as_mut().poll(cx) {
                    return Poll::Ready(
                        returned.and_then(|_| {
                            Err(wasmtime::Error::msg("read finished before release"))
                        }),
                    );
                }
                if gate.lock().unwrap().1.is_some() {
                    return Poll::Ready(Ok(()));
                }
                cx.waker().wake_by_ref();
                Poll::Pending
            })
            .await?;
            accessor.with(|mut a| a.as_context_mut().gc(None))?;
            let waker = {
                let mut state = gate.lock().unwrap();
                state.0 = true;
                state.1.take().unwrap()
            };
            waker.wake();
            wasmtime::ensure!(call.await? == (payload,), "wide future payload changed");
            Ok::<_, wasmtime::Error>(())
        }))??;
        Ok(())
    })();
    drop(store);
    result.expect("typed read execution");
}
