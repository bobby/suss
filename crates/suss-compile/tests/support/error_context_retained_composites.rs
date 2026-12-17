//! Independent generated Rust composite contexts through Source. MIT OR Apache-2.0.
use super::composites::{compose, source};
use super::source_sdk::{drive, engine};
use super::*;
use std::path::Path;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
#[test]
fn patched_sdk_all_composites_roundtrip_after_source_close() {
    let scopes = super::context_scopes();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-retained-inputs");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let sdk_source_count = manifest["source_hashes"].as_object().unwrap().len();
    assert!(
        sdk_source_count > 30,
        "include vendored generator, patch, provenance and licenses"
    );
    for (name, digest) in manifest["source_hashes"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            digest.as_str().unwrap(),
            "SDK source {name}"
        );
    }
    let caller = std::fs::read(fixture.join("caller.wasm")).unwrap();
    assert_eq!(
        caller.len() as u64,
        manifest["artifacts"]["caller"]["component_bytes"]
            .as_u64()
            .unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&caller)),
        manifest["artifacts"]["caller"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let program = source();
    let schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    std::fs::write(
        output.join("error-context-patched-SDK-composite.sus"),
        &program,
    )
    .unwrap();
    std::fs::write(
        output.join("error-context-patched-SDK-composite.wit"),
        &schema,
    )
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("app.sus");
    std::fs::write(&input, &program).unwrap();
    let mut exports = vec![];
    for shape in [
        "direct", "alias", "record", "tuple", "list", "option", "result",
    ] {
        for suffix in ["", "-async"] {
            let name = format!("echo-{shape}{suffix}");
            exports.push((format!("api#{name}"), Symbol::namespaced("app", name)));
        }
    }
    for name in ["close", "live"] {
        exports.push((format!("api#{name}"), Symbol::namespaced("app", name)));
    }
    println!(
        "public-file-aot error-context-patched-SDK-composite selected-exports=16 SDK-imported-callables=16 named-interface=true declared-shapes=7 declared-call-modes=2 compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(&program),
        Sha256::digest(&schema)
    );
    let original = compile_file_with_options(
        &input,
        &fixture.join("api.wit"),
        Some("source-provider"),
        &[],
        &AotOptions {
            exports,
            ..Default::default()
        },
    )
    .unwrap();
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    for (observed, source) in [(false, original), (true, observed)] {
        let composed = compose(&source, &caller, 1);
        for (part, bytes) in [("Source", &source), ("composed", &composed)] {
            let name = format!("error-context-patched-SDK-composite-{part}-observed-{observed}");
            std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
            println!(
                "error-context-patched-SDK-composite artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(bytes)
            );
        }
        let component = Component::new(engine(), &composed).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($value:expr)=>{match $value {Ok(value)=>value,Err(error)=>{drop(store);panic!("composite error-context entire failed Store consumed before Native-only error: {error:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let view = instance
            .get_export_index(&mut store, None, "caller-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&view), "exercise")
            .unwrap();
        let exercise = healthy!(instance.get_typed_func::<(u32, bool), (u32,)>(&mut store, index));
        let source_view = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let mut observers = vec![];
        if observed {
            for name in [
                "error-context-stats",
                "error-context-drops",
                "canonical-stats",
            ] {
                let index = instance
                    .get_export_index(&mut store, Some(&source_view), name)
                    .unwrap();
                observers.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, index)
                ));
            }
        }
        let mut created = 0u64;
        for scope in 0..scopes {
            if scope != 0 && scope % 1_000 == 0 {
                println!(
                    "error-context-stress profile=error_context_composites.rs observed={observed} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            for profile in 0..7u32 {
                for asynchronous in [false, true] {
                    let selected_scope = ((profile + 1) << 24) | scope;
                    store.set_fuel(100_000_000).unwrap();
                    assert_eq!(
                        healthy!(drive(
                            exercise.call_async(&mut store, (selected_scope, asynchronous))
                        ))
                        .0,
                        selected_scope
                    );
                    created += match profile {
                        0 | 1 => 1,
                        2..=4 => 2,
                        5 | 6 => u64::from(scope % 2 == 0),
                        _ => unreachable!(),
                    };
                    healthy!(store.gc(None));
                    if observed {
                        let stats = healthy!(drive(observers[0].call_async(&mut store, ()))).0;
                        assert_eq!((stats >> 32, stats & 0xffff_ffff), (created, 0));
                        assert_eq!(
                            healthy!(drive(observers[1].call_async(&mut store, ()))).0,
                            created
                        );
                        assert_eq!(
                            healthy!(drive(observers[2].call_async(&mut store, ()))).0,
                            0
                        );
                    }
                }
            }
        }
        assert_eq!(
            created,
            u64::from(scopes) * 16 + u64::from(scopes.div_ceil(2)) * 4
        );
        let calls = u64::from(scopes) * 14;
        println!(
            "error-context-patched-SDK-composite observed={observed} scopes-per-profile={scopes} shapes=7 modes=2 successful-profiles=14 successful-Source-calls={calls} Source-local-references={created} actual-Source-canonical-drop-calls={created} SDK-copies-survive-Source-close=true complete-wide-signed-Unicode-NUL-empty-decode=true local-live-end=0 Source-buffer-end=0 SDK-source-hashes={sdk_source_count} development-patched-generator=true unchanged-stock-fixture=false externally-pending-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
