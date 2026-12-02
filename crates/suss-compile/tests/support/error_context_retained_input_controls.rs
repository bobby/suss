//! Development-patched SDK-only input-entry controls. Original Suss fixture, MIT OR Apache-2.0.
use super::source_sdk::{drive, engine};
use super::*;
use wasmtime::{
    Store,
    component::{Component, Linker, Val},
};
#[test]
fn patched_sdk_retains_context_arguments_until_all_native_input_entries() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-error-context-retained-inputs");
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
    let bytes = std::fs::read(fixture.join("caller.wasm")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        manifest["artifacts"]["caller"]["component_sha256"]
            .as_str()
            .unwrap()
    );
    let component = Component::new(engine(), &bytes).unwrap();
    let mut positive = vec![];
    let mut unsupported = vec![];
    for (index, shape) in [
        "direct", "alias", "record", "tuple", "list", "option", "result",
    ]
    .into_iter()
    .enumerate()
    {
        for asynchronous in [false, true] {
            for parity in [0, 1] {
                let selected = format!("echo-{shape}{}", if asynchronous { "-async" } else { "" });
                let async_entries =
                    std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
                let mut store = Store::new(engine(), Vec::<String>::new());
                store.set_fuel(100_000_000).unwrap();
                let mut linker = Linker::<Vec<String>>::new(engine());
                {
                    let mut api = linker.instance("api").unwrap();
                    api.func_new("live", |_store, _ty, params, results| {
                        assert!(params.is_empty());
                        results[0] = Val::U32(0);
                        Ok(())
                    })
                    .unwrap();
                    api.func_new("close", |_store, _ty, _params, _results| {
                        Err(wasmtime::Error::msg(
                            "unexpected SDK close before entry-stop",
                        ))
                    })
                    .unwrap();
                    for shape in [
                        "direct", "alias", "record", "tuple", "list", "option", "result",
                    ] {
                        for suffix in ["", "-async"] {
                            let name = format!("echo-{shape}{suffix}");
                            let recorded = name.clone();
                            if suffix.is_empty() {
                                api.func_new(&name, move |mut store, _ty, params, _results| {
                                    assert_eq!(params.len(), 2);
                                    store.data_mut().push(recorded.clone());
                                    Err(wasmtime::Error::msg("intentional SDK input entry-stop"))
                                })
                                .unwrap();
                            } else {
                                let entries = std::sync::Arc::clone(&async_entries);
                                api.func_new_concurrent(
                                    &name,
                                    move |_accessor, _ty, params, _results| {
                                        let count = params.len();
                                        let entries = std::sync::Arc::clone(&entries);
                                        let recorded = recorded.clone();
                                        Box::pin(async move {
                                            assert_eq!(count, 2);
                                            entries.lock().unwrap().push(recorded);
                                            Err(wasmtime::Error::msg(
                                                "intentional SDK input entry-stop",
                                            ))
                                        })
                                    },
                                )
                                .unwrap();
                            }
                        }
                    }
                }
                let instance = match drive(linker.instantiate_async(&mut store, &component)) {
                    Ok(instance) => instance,
                    Err(error) => {
                        drop(store);
                        panic!(
                            "SDK profile input whole Store consumed before Native-only instantiate error: {error:#}"
                        );
                    }
                };
                let exercise = match instance
                    .get_typed_func::<(u32, bool), (u32,)>(&mut store, "exercise")
                {
                    Ok(exercise) => exercise,
                    Err(error) => {
                        drop(store);
                        panic!(
                            "SDK profile input whole Store consumed before Native-only type error: {error:#}"
                        );
                    }
                };
                let scope = (((index as u32) + 1) << 24) | parity;
                let result = drive(exercise.call_async(&mut store, (scope, asynchronous)));
                let mut entries = store.data().clone();
                entries.extend(async_entries.lock().unwrap().iter().cloned());
                drop(store);
                let error = match result {
                    Err(error) => format!("{error:#}"),
                    Ok(value) => panic!(
                        "SDK input control unexpectedly completed after whole Store retirement: {value:?}"
                    ),
                };
                if entries == [selected.clone()]
                    && error.contains("intentional SDK input entry-stop")
                {
                    positive.push(selected.clone());
                    println!(
                        "error-context-SDK-profile-input path={selected} Native-entries=1 controlled-entry-stop=true whole-Store-consumed-before-Native-only-traces=true Suss-components=0"
                    );
                } else if entries.is_empty() && error.contains("unknown handle index") {
                    unsupported.push(selected.clone());
                    println!(
                        "error-context-SDK-profile-input path={selected} Native-entries=0 unknown-handle-before-entry=true whole-Store-consumed-before-Native-only-traces=true Suss-components=0 error={error}"
                    );
                } else {
                    panic!(
                        "unexpected SDK input outcome after whole Store retirement: path={selected} entries={entries:?} error={error}"
                    );
                }
            }
        }
    }
    println!(
        "error-context-SDK-profile-input actual-entry-paths={positive:?} actual-unsupported-paths={unsupported:?} Suss-components=0 interop-success-claims=0"
    );
    assert!(
        unsupported.is_empty(),
        "patched SDK must reach Native input entry for every shape, mode and branch"
    );
    assert_eq!(positive.len(), 28);
    for shape in [
        "direct", "alias", "record", "tuple", "list", "option", "result",
    ] {
        for suffix in ["", "-async"] {
            let selected = format!("echo-{shape}{suffix}");
            assert_eq!(positive.iter().filter(|name| **name == selected).count(), 2);
        }
    }
    println!(
        "error-context-patched-SDK-input-control profiles=14 branches-per-profile=2 actual-Native-entries=28 unsupported-inputs=0 whole-Store-consumed-before-Native-only-traces=true Suss-components=0 interop-success-claims=0"
    );
}
