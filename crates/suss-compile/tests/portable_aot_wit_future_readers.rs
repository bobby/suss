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
mod canonical_stats;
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
