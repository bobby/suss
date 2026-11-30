//! Actual native/VM faults consume the failed Store before Rust-only inspection.
use super::async_owned_nested::{Packet, Reply, WORLD, compile_source, packet};
use super::*;

fn read_u32(bytes: &[u8], at: &mut usize) -> u32 {
    let (mut n, mut shift) = (0, 0);
    loop {
        let b = bytes[*at];
        *at += 1;
        n |= u32::from(b & 127) << shift;
        if b < 128 {
            return n;
        }
        shift += 7;
        assert!(shift < 35);
    }
}
fn write_u32(mut n: u32, out: &mut Vec<u8>) {
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        out.push(b | if n == 0 { 0 } else { 128 });
        if n == 0 {
            return;
        }
    }
}
/// Retain every original instruction, injecting one real unreachable after an
/// identified call in codec0 (the nested import and the first export codec).
fn trap_codec(bytes: &[u8], entry: &str, after_calls: usize) -> (Vec<u8>, u32) {
    use wasm_encoder::*;
    fn module(bytes: &[u8], entry: &str, after_calls: usize) -> (Vec<u8>, u32) {
        let (mut imports, mut target, mut bodies) = (Vec::new(), None, Vec::new());
        for payload in wasmparser::Parser::new(0).parse_all(bytes) {
            match payload.unwrap() {
                wasmparser::Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        let i = import.unwrap();
                        if matches!(
                            i.ty,
                            wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                        ) {
                            imports.push((i.module.to_owned(), i.name.to_owned()));
                        }
                    }
                }
                wasmparser::Payload::ExportSection(section) => {
                    for export in section {
                        let e = export.unwrap();
                        if e.name == entry {
                            assert_eq!(e.kind, wasmparser::ExternalKind::Func);
                            assert!(target.replace(e.index).is_none());
                        }
                    }
                }
                wasmparser::Payload::CodeSectionEntry(body) => {
                    let range = body.range();
                    let mut ops = body.get_operators_reader().unwrap();
                    let mut calls = Vec::new();
                    while !ops.eof() {
                        if let wasmparser::Operator::Call { function_index } = ops.read().unwrap() {
                            calls.push((
                                function_index,
                                (ops.original_position() - range.start) as usize,
                            ));
                        }
                    }
                    bodies.push((
                        bytes[range.start as usize..range.end as usize].to_vec(),
                        calls,
                    ));
                }
                _ => (),
            }
        }
        let target = target.unwrap();
        let local = (target - imports.len() as u32) as usize;
        let calls = &bodies[local].1;
        assert!(calls.len() >= after_calls);
        if entry == "return-result" {
            assert_eq!(
                imports[calls[0].0 as usize],
                ("suss.memory".into(), "cabi_realloc".into())
            );
            assert!(
                calls[1].0 >= imports.len() as u32,
                "second call writes complete owned result"
            );
            assert_eq!(imports[calls[2].0 as usize].0, "suss.resource.adapter");
            assert!(
                imports[calls[2].0 as usize].1.ends_with("commit"),
                "next call commits moves"
            );
        } else {
            assert!(
                calls[after_calls - 1].0 >= imports.len() as u32,
                "copy/free is a generated schema function"
            );
        }
        let insert = calls[after_calls - 1].1;
        let mut code = Vec::new();
        write_u32(bodies.len() as u32, &mut code);
        for (index, (body, _)) in bodies.iter().enumerate() {
            write_u32((body.len() + usize::from(index == local)) as u32, &mut code);
            if index == local {
                code.extend_from_slice(&body[..insert]);
                code.push(0x00);
                code.extend_from_slice(&body[insert..]);
            } else {
                code.extend_from_slice(body);
            }
        }
        let (mut result, mut at) = (Module::new(), 8);
        while at < bytes.len() {
            let id = bytes[at];
            at += 1;
            let size = read_u32(bytes, &mut at) as usize;
            let part = &bytes[at..at + size];
            at += size;
            result.section(&RawSection {
                id,
                data: if id == 10 { &code } else { part },
            });
        }
        (result.finish(), target)
    }
    let (mut result, mut depth, mut matched, mut selected) =
        (wasm_encoder::Component::new(), 0, 0, None);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        let mut replacement = None;
        if depth == 0 {
            if let wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                let candidate =
                    &bytes[unchecked_range.start as usize..unchecked_range.end as usize];
                let codec =
                    wasmparser::Parser::new(0)
                        .parse_all(candidate)
                        .any(|p| match p.unwrap() {
                            wasmparser::Payload::ExportSection(s) => s
                                .into_iter()
                                .any(|e| e.unwrap().name == "allocate-arguments"),
                            _ => false,
                        });
                if codec {
                    if matched == 0 {
                        let (patched, function) = module(candidate, entry, after_calls);
                        replacement = Some(patched);
                        selected = Some(function);
                    }
                    matched += 1;
                }
            }
            if let Some((id, range)) = payload.as_section() {
                result.section(&RawSection {
                    id,
                    data: replacement
                        .as_deref()
                        .unwrap_or(&bytes[range.start as usize..range.end as usize]),
                });
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(
        matched, 3,
        "three selected async import codecs; export uses codec0"
    );
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    (bytes, selected.unwrap())
}
fn source(cleanup: bool) -> String {
    let source = super::async_owned_nested::SOURCE.replace(
        "returned (await request)",
        "returned (try (await request) (catch :default error (host/open 123)))",
    );
    if !cleanup {
        return source;
    }
    source
        + r#"
(defn run [packet ticket fail]
 (future
  (let [returned (try (await (host/nested packet ticket fail)) (catch :default error (host/open 123)))]
   (try (mapv (fn [owner] (suss.resource/close! owner)) (owners (nth returned 1)))
        (catch :default error (host/open 123)))
   returned)))"#
}
fn native_linker(mode: &str) -> Linker<State> {
    let mut linker =
        super::async_owned_nested::native_linker_with_failure(if mode == "native-operation" {
            Some(10)
        } else {
            None
        });
    if mode == "native-cleanup" {
        linker.allow_shadowing(true);
        linker
            .instance(PROVIDER)
            .unwrap()
            .resource(
                "counter",
                ResourceType::host::<HostCounter>(),
                |ctx: StoreContextMut<'_, State>, rep| {
                    let owner = ctx
                        .data()
                        .table
                        .get(&Resource::<HostCounter>::new_borrow(rep))?;
                    ctx.data()
                        .trace
                        .lock()
                        .unwrap()
                        .canonical_drops
                        .push(owner.id);
                    // Keep the actual backing in the native table until Store teardown.
                    Err(wasmtime::Error::msg("nested-owned-native-cleanup-fault"))
                },
            )
            .unwrap();
    }
    linker
}
#[test]
fn owned_nested_faults_abort_operation_serialization_lift_and_cleanup_with_pending_sibling() {
    let production = compile_source(&source(false), WORLD, &["run"]);
    let cleanup = compile_source(&source(true), WORLD, &["run"]);
    for mode in [
        "native-operation",
        "export-serialization",
        "lift-before-receipt",
        "returned-free",
        "native-cleanup",
    ] {
        let production = if mode == "native-cleanup" {
            &cleanup
        } else {
            &production
        };
        artifact(&format!("async-owned-fault-{mode}-production"), production);
        let (original, target) = match mode {
            "export-serialization" => {
                let (b, f) = trap_codec(production, "return-result", 2);
                (b, Some(f))
            }
            "lift-before-receipt" => {
                let (b, f) = trap_codec(production, "read-result", 1);
                (b, Some(f))
            }
            "returned-free" => {
                let (b, f) = trap_codec(production, "release", 2);
                (b, Some(f))
            }
            _ => (production.clone(), None),
        };
        if let Some(function) = target {
            println!(
                "async-owned-fault-injection mode={mode} codec=0 function={function} original-instructions-retained=true one-real-unreachable=true"
            );
        }
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("async-owned-fault-{mode}-observed-{observe}"),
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
            let instance =
                drive(native_linker(mode).instantiate_async(&mut store, &component)).unwrap();
            let run = instance
                .get_typed_func::<(Packet, u32, bool), (Reply,)>(&mut store, "run")
                .unwrap();
            let a_packet = packet(&mut store, 10, 0, 0);
            let b_packet = packet(&mut store, 20, 0, 0);
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (a_packet, 10, false)));
                let mut b = pin!(run.call_concurrent(accessor, (b_packet, 20, false)));
                std::future::poll_fn(|cx| {
                    assert!(b.as_mut().poll(cx).is_pending());
                    assert!(a.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&10) && s.polled.contains(&20) {
                        assert_eq!(s.live.len(), 4);
                        s.released.insert(10);
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                let _ = a.await?;
                Err::<(), _>(wasmtime::Error::msg("fault injection did not abort A"))
            }))
            .and_then(|result| result);
            // Consume all source state and the pending sibling before trace.
            drop(store);
            let error = result.unwrap_err();
            let message = format!("{error:#}");
            let s = trace.lock().unwrap();
            println!(
                "async-owned-failed-store-consumed mode={mode} observed={observe} starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?} error={message}",
                s.starts, s.returned, s.canonical_drops, s.backing_drops, s.io_drops, s.live
            );
            assert!(!message.contains("fault injection did not abort A"));
            if mode.starts_with("native-") {
                assert!(message.contains(if mode == "native-operation" {
                    "nested-owned-native-operation-fault"
                } else {
                    "nested-owned-native-cleanup-fault"
                }));
            } else {
                assert!(
                    message.contains("unreachable"),
                    "actual VM trap required: {message}"
                );
            }
            assert_eq!(
                s.starts.keys().copied().collect::<Vec<_>>(),
                vec![100, 101, 200, 201]
            );
            assert!(!s.returned.contains(&20));
            assert!(s.live.is_empty());
            let mut backing = s.backing_drops.clone();
            backing.sort();
            assert_eq!(
                backing,
                vec![1, 2, 3, 4],
                "no source recovery constructor may run"
            );
            let mut io = s.io_drops.clone();
            io.sort();
            assert_eq!(io, vec![10, 20]);
            if mode == "native-cleanup" {
                assert_eq!(s.canonical_drops.len(), 1);
            } else {
                assert!(s.canonical_drops.is_empty());
            }
        }
    }
}
