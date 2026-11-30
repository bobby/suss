//! Execute independent wit-bindgen async calls against real Suss mixed exports.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    path::Path,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, ComponentExportIndex, Instance, Linker, Val},
};

fn consumer(fixture: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let hashes = manifest["source_hashes"].as_object().unwrap();
    assert_eq!(hashes.len(), 6);
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "api.wit",
        "src/lib.rs",
        "app.sus",
        "suss.wit",
    ] {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            hashes[name].as_str().unwrap(),
            "source identity: {name}"
        );
    }
    let checked = std::fs::read(fixture.join("consumer.wasm")).unwrap();
    assert_eq!(
        checked.len() as u64,
        manifest["component_bytes"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&checked)),
        manifest["component_sha256"].as_str().unwrap()
    );
    // An explicit rebuild may exercise fresh bytes; the checked artifact and
    // its source identity are still verified even when this override is used.
    let bytes = std::env::var_os("SUSS_WIT_EXPORT_RUST_COMPONENT")
        .map_or(checked, |p| std::fs::read(p).unwrap());
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
fn compose(suss: &[u8], rust: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let template = include_bytes!("../fixtures/generated_rust_export_consumer.wasm");
    let mut result = Component::new();
    let mut depth = 0;
    let mut inserted = 0;
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    assert!(inserted < 2);
                    result.section(&RawSection {
                        id,
                        data: if inserted == 0 { suss } else { rust },
                    });
                    inserted += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[usize::try_from(range.start).unwrap()
                            ..usize::try_from(range.end).unwrap()],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert_eq!(inserted, 2);
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
// Surface inspection does not separately compile unused copies of the large
// Suss component. Both exact components execute inside the validated composition.
fn import_names(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0;
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let wasmparser::Payload::ComponentImportSection(reader) = &payload {
                names.extend(
                    reader
                        .clone()
                        .into_iter()
                        .map(|i| i.unwrap().name.name.to_owned()),
                );
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    names.sort();
    names
}
fn member(instance: Instance, store: &mut Store<()>, name: &str) -> ComponentExportIndex {
    let (_, view) = instance
        .get_export(&mut *store, None, "source-view")
        .unwrap();
    instance
        .get_export(&mut *store, Some(&view), name)
        .unwrap()
        .1
}
#[derive(Default)]
struct Trace {
    starts: Vec<u32>,
    polled: Vec<u32>,
    returned: Vec<u32>,
    drops: Vec<u32>,
    order: [u32; 2],
    requested: bool,
    released: bool,
    wakers: Vec<Waker>,
}
struct Operation(u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        self.1.lock().unwrap().drops.push(self.0);
    }
}

#[test]
fn generated_rust_consumer_overlaps_same_and_distinct_suss_exports_and_reads_shared_state() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wit-export-consumer-rust");
    let rust = consumer(&fixture);
    artifact("export-rust-consumer-guest", &rust);
    assert_eq!(import_names(&rust), ["gate", "peek", "run", "run-alt"]);
    let options = AotOptions {
        exports: ["run", "run-alt", "peek"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "work".into(),
            source: Symbol::namespaced("host", "work"),
        }],
        ..Default::default()
    };
    let original = compile_file_with_options(
        &fixture.join("app.sus"),
        &fixture.join("suss.wit"),
        Some("api"),
        &[],
        &options,
    )
    .unwrap();
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    for (kind, suss, observe) in [("original", original, false), ("observed", observed, true)] {
        artifact(&format!("export-rust-consumer-{kind}-suss"), &suss);
        assert_eq!(
            import_names(&suss),
            ["work"],
            "no native test gate in Suss's selected world"
        );
        let bytes = compose(&suss, &rust);
        artifact(&format!("export-rust-consumer-{kind}-composition"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        let mut imports = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        imports.sort();
        assert_eq!(imports, ["gate", "work"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut linker = Linker::new(engine());
        let native = trace.clone();
        linker
            .root()
            .func_new_concurrent("work", move |accessor, _, params, results| {
                let [Val::U32(value)] = params else {
                    panic!("complete native request")
                };
                let value = *value;
                assert!([11, 29].contains(&value));
                {
                    let mut s = native.lock().unwrap();
                    assert!(!s.starts.contains(&value));
                    s.starts.push(value);
                }
                let native = native.clone();
                let operation = Operation(value, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.polled.push(value);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        if s.released && s.order[s.returned.len()] == value {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::U32(value);
                    let mut s = native.lock().unwrap();
                    s.returned.push(value);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                    Ok(())
                })
            })
            .unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new("gate", move |_, _, params, results| {
                assert!(params.is_empty());
                let mut s = native.lock().unwrap();
                if s.polled.len() == 2 {
                    assert_eq!(s.starts.len(), 2);
                    if !s.requested {
                        assert!(s.returned.is_empty());
                        s.requested = true;
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                    }
                }
                results[0] = Val::Bool(s.released);
                Ok(())
            })
            .unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let exercise = instance
            .get_typed_func::<(bool,), ((u32, u32, u32),)>(&mut store, "exercise")
            .unwrap();
        let peek_index = member(instance, &mut store, "peek");
        let peek = instance
            .get_typed_func::<(), (u32,)>(&mut store, peek_index)
            .unwrap();
        let memory = observe.then(|| {
            let i = member(instance, &mut store, "canonical-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let operations = observe.then(|| {
            let i = member(instance, &mut store, "async-ownership-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let drivers = if observe {
            ["async-retirement-stats", "async-retirement-stats-1"]
                .into_iter()
                .map(|n| {
                    let i = member(instance, &mut store, n);
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for (round, (distinct, order)) in [
            (false, [29, 11]),
            (true, [11, 29]),
            (false, [11, 29]),
            (true, [29, 11]),
        ]
        .into_iter()
        .enumerate()
        {
            *trace.lock().unwrap() = Trace {
                order,
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let expected_count = 2 * (round as u32 + 1);
            let result=drive(store.run_concurrent(async |accessor|{
                let mut client=pin!(exercise.call_concurrent(accessor,(distinct,)));
                std::future::poll_fn(|cx|{
                    assert!(client.as_mut().poll(cx).is_pending(),"generated Rust consumer must suspend both calls");let mut s=trace.lock().unwrap();
                    if s.requested{Poll::Ready(())}else{s.wakers.push(cx.waker().clone());Poll::Pending}
                }).await;
                assert_eq!(peek.call_concurrent(accessor,()).await.unwrap().0,expected_count);
                if observe{
                    let canonical_stats=memory.unwrap().call_concurrent(accessor,()).await.unwrap().0;
                    assert_eq!(operations.unwrap().call_concurrent(accessor,()).await.unwrap().0,(64u64<<32)|2);
                    for (i,d) in drivers.iter().enumerate(){assert_eq!(d.call_concurrent(accessor,()).await.unwrap().0,if distinct{1}else if i==0{2}else{0});}
                    println!("export-rust-consumer-live round={round} distinct={distinct} native-pending=2 source-count={expected_count} canonical-stats-packed={canonical_stats}");
                }
                {let mut s=trace.lock().unwrap();assert!(s.requested&&s.returned.is_empty()&&s.drops.is_empty());s.released=true;for w in s.wakers.drain(..){w.wake();}}
                client.await.unwrap().0
            })).unwrap();
            assert_eq!(
                result,
                (111, if distinct { 229 } else { 129 }, expected_count)
            );
            assert_eq!(
                drive(peek.call_async(&mut store, ())).unwrap().0,
                expected_count
            );
            store.gc(None).unwrap();
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.returned, order);
                let mut starts = s.starts.clone();
                let mut drops = s.drops.clone();
                starts.sort();
                drops.sort();
                assert_eq!(starts, [11, 29]);
                assert_eq!(drops, starts);
            }
            if observe {
                assert_eq!(
                    drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                    0
                );
                assert_eq!(
                    drive(operations.unwrap().call_async(&mut store, ()))
                        .unwrap()
                        .0,
                    64u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            println!(
                "export-rust-consumer kind={kind} round={round} distinct={distinct} order={order:?} results={result:?} native-drops=2 shared-source=true retired=true"
            );
        }
    }
}
