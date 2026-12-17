//! Pinned SDK input ownership isolation, original Suss test, MIT OR Apache-2.0.
use super::source_sdk::{drive, engine};
use super::*;
use wasmtime::{
    Store,
    component::{Component, Linker, Val},
};
#[test]
fn pinned_sdk_option_result_inputs_characterize_context_retention_before_native_entry() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-composites");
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
    let bytes = std::fs::read(fixture.join("probe.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        manifest["artifacts"]["probe"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    let component = Component::new(engine(), &bytes).unwrap();
    let mut positive = vec![];
    let mut unsupported = vec![];
    for mode in 0..5u32 {
        let mut store = Store::new(engine(), 0u32);
        store.set_fuel(100_000_000).unwrap();
        let mut linker = Linker::<u32>::new(engine());
        for name in ["take-direct", "take-option", "take-result"] {
            linker
                .root()
                .func_new(name, move |mut store, _ty, params, results| {
                    assert_eq!(params.len(), 1);
                    assert!(results.is_empty());
                    *store.data_mut() += 1;
                    let valid = match (mode, name, &params[0]) {
                        (0, "take-direct", Val::ErrorContext(_)) => true,
                        (3, "take-option", Val::Option(None)) => true,
                        (4, "take-result", Val::Result(Err(Some(value)))) => {
                            matches!(value.as_ref(), Val::String(text) if text == "error branch")
                        }
                        _ => false,
                    };
                    if !valid {
                        return Err(wasmtime::Error::msg("unexpected SDK Native input decode"));
                    }
                    Ok(())
                })
                .unwrap();
        }
        let instance = match drive(linker.instantiate_async(&mut store, &component)) {
            Ok(instance) => instance,
            Err(error) => {
                drop(store);
                panic!(
                    "SDK input probe failed Store consumed before Native-only instantiate error: {error:#}"
                );
            }
        };
        let run = match instance.get_typed_func::<(u32,), (u32,)>(&mut store, "run") {
            Ok(run) => run,
            Err(error) => {
                drop(store);
                panic!(
                    "SDK input probe failed Store consumed before Native-only type error: {error:#}"
                );
            }
        };
        let result = drive(run.call_async(&mut store, (mode,)));
        let entered = *store.data();
        match result {
            Ok((actual,)) => {
                assert_eq!((actual, entered), (mode, 1));
                positive.push(mode);
                println!(
                    "error-context-SDK-input mode={mode} Native-entries=1 actual-decode=true Suss-components=0"
                );
                drop(store);
            }
            Err(error) => {
                drop(store);
                let message = format!("{error:#}");
                println!(
                    "error-context-SDK-input mode={mode} Native-entries={entered} whole-Store-consumed-before-Native-only-error=true Suss-components=0 error={message}"
                );
                assert_eq!(entered, 0);
                assert!(
                    message.contains("unknown handle index 1"),
                    "unexpected dependency failure: {message}"
                );
                unsupported.push(mode);
            }
        }
    }
    assert_eq!(positive, [0, 3, 4]);
    assert_eq!(unsupported, [1, 2]);
    println!(
        "error-context-SDK-input-characterization positive-modes=[0,3,4] unsupported-modes=[1,2] unsupported-counted-as-interop-success=false Suss-components=0 global-refcounts-unassessed=true"
    );
}
