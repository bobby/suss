//! Execute independent pinned generated Rust resource static calls into Suss.
use super::*;
fn consumer() -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/wit-static-export-rust");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["wit_bindgen"], "0.61.1");
    for (name, hash) in manifest["sources"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            hash.as_str().unwrap(),
            "independent Rust source {name}"
        );
    }
    let bytes = std::fs::read(fixture.join("consumer.wasm")).unwrap();
    assert_eq!(
        bytes.len() as u64,
        manifest["component"]["bytes"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        manifest["component"]["sha256"].as_str().unwrap()
    );
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    artifact("static-export-rust-consumer", &bytes);
    bytes
}
fn compose(source: &[u8], rust: &[u8], canonical: bool) -> Vec<u8> {
    use wasm_encoder::*;
    let template = if canonical {
        include_bytes!(
            "../../../../tests/fixtures/wit-static-export-rust/compose-canonical-true.wasm"
        )
        .as_slice()
    } else {
        include_bytes!(
            "../../../../tests/fixtures/wit-static-export-rust/compose-canonical-false.wasm"
        )
        .as_slice()
    };
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut inserted) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    assert!(inserted < 2);
                    result.section(&RawSection {
                        id,
                        data: if inserted == 0 { source } else { rust },
                    });
                    inserted += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[range.start as usize..range.end as usize],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(inserted, 2);
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let mut nested = vec![];
    depth = 0;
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
    assert_eq!(nested, [source, rust]);
    bytes
}
#[test]
fn async_resource_static_exports_generated_rust_calls_preserve_owners_and_wide_values() {
    enum Step {
        Pending(u32),
        Complete(u64),
    }
    let rust = consumer();
    let scopes = std::env::var("SUSS_ASYNC_STATIC_EXPORT_RUST_SCOPES")
        .map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for canonical in [false, true] {
        let original = compile(canonical);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, source) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-rust-source-canonical-{canonical}-observed-{observe}"),
                &source,
            );
            let bytes = compose(&source, &rust, canonical);
            artifact(
                &format!("static-export-rust-composed-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    next: 1,
                    peak_rep: 0,
                },
            );
            store.set_fuel(100_000_000).unwrap();
            macro_rules! healthy{($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-static-rust-store-consumed starts={:?} backing={:?} io={:?} live={:?}",s.starts,s.backing_drops,s.io_drops,s.live);panic!("static Rust failed after Store retirement: {error:#}");}}};}
            let instance = healthy!(drive(
                super::super::linker(canonical).instantiate_async(&mut store, &component)
            ));
            let runs = ["consumer-service", "consumer-mirror"].map(|name| {
                let (_, parent) = instance.get_export(&mut store, None, name).unwrap();
                let (_, index) = instance
                    .get_export(&mut store, Some(&parent), "exercise")
                    .unwrap();
                instance
                    .get_typed_func::<(u32,), (u64,)>(&mut store, index)
                    .unwrap()
            });
            let source_view = instance
                .get_export(&mut store, None, "source-view")
                .unwrap()
                .1;
            let mut operations = 0;
            for scope in 0..scopes {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let expected =
                    [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope % 5];
                let consumed = scope % 3 != 0;
                let mut collections = 0;
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(runs[scope % 2].call_concurrent(accessor, (scope as u32,)));
                    loop {
                        let next = std::future::poll_fn(|cx| {
                            match call.as_mut().poll(cx) {
                                Poll::Ready(result) => {
                                    return Poll::Ready(result.map(|(v,)| Step::Complete(v)));
                                }
                                Poll::Pending => (),
                            }
                            let mut s = trace.lock().unwrap();
                            if let Some(ticket) = [10, 20, 30]
                                .into_iter()
                                .find(|t| s.polled.contains(t) && !s.released.contains(t))
                            {
                                Poll::Ready(Ok(Step::Pending(ticket)))
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await?;
                        match next {
                            Step::Complete(value) => break Ok::<_, wasmtime::Error>(value),
                            Step::Pending(ticket) => {
                                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                                collections += 1;
                                let mut s = trace.lock().unwrap();
                                s.released.insert(ticket);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                        }
                    }
                }))
                .and_then(|r| r);
                assert_eq!(healthy!(result), expected);
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                let count = if consumed { 3 } else { 2 };
                assert_eq!(collections, count);
                operations += count;
                {
                    let s = trace.lock().unwrap();
                    let physical = s.starts[&10];
                    assert_eq!(physical.1, expected);
                    assert_eq!(s.starts[&20], physical);
                    if consumed {
                        assert_eq!(s.starts[&30], physical);
                        assert!(s.canonical_drops.is_empty());
                    } else {
                        assert_eq!(s.canonical_drops, [physical.0]);
                    }
                    assert_eq!(s.starts.len(), count);
                    assert_eq!(s.backing_drops, [physical.0]);
                    assert_eq!(s.io_drops.len(), count);
                    assert_eq!(s.returned.len(), count);
                    assert!(s.live.is_empty());
                }
                if observe {
                    for (name, bound) in [
                        ("canonical-stats", 0),
                        ("async-ownership-stats", 256),
                        ("owned-result-stats", 1),
                    ] {
                        let (_, index) = instance
                            .get_export(&mut store, Some(&source_view), name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, index)
                            .unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        if name == "canonical-stats" {
                            assert_eq!(n, 0);
                        } else {
                            assert_eq!(n & 0xffff_ffff, 0);
                            assert!(n >> 32 <= bound);
                        }
                    }
                    for i in 0..6 {
                        let name = if i == 0 {
                            "async-retirement-stats".into()
                        } else {
                            format!("async-retirement-stats-{i}")
                        };
                        let (_, index) = instance
                            .get_export(&mut store, Some(&source_view), &name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, index)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 0);
                if scope % 1000 == 999 {
                    println!(
                        "static-export-rust-progress canonical={canonical} observed={observe} scopes={}",
                        scope + 1
                    );
                }
            }
            println!(
                "static-export-rust canonical={canonical} observed={observe} scopes={scopes} backing-drops={scopes} operation-drops={operations} checked-Pending-GC={operations} checked-return-GC={scopes} exact-wide-native-Rust=true exact-physical-id-address=true two-selected-static-aliases=true native-consume-and-Rust-drop=true queried-drivers=6-if-observed live=0 native-slots<=1"
            );
        }
    }
}
