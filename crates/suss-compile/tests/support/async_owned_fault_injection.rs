//! Shared test-only real VM trap at an asynchronous codec call boundary.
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
#[allow(dead_code)] // Shared file: ordinary-only harnesses use the entry point below.
pub(super) fn trap_codec(
    bytes: &[u8],
    entry: &str,
    after_calls: usize,
    expected_codecs: usize,
) -> (Vec<u8>, u32) {
    trap_codec_profile(bytes, entry, after_calls, expected_codecs, true)
}
/// Ordinary values have no owned-resource commit between WRITE and return.
#[allow(dead_code)] // Shared file: owned-only harnesses use the entry point above.
pub(super) fn trap_ordinary_codec(
    bytes: &[u8],
    entry: &str,
    after_calls: usize,
    expected_codecs: usize,
) -> (Vec<u8>, u32) {
    trap_codec_profile(bytes, entry, after_calls, expected_codecs, false)
}
fn trap_codec_profile(
    bytes: &[u8],
    entry: &str,
    after_calls: usize,
    expected_codecs: usize,
    owned: bool,
) -> (Vec<u8>, u32) {
    assert!(after_calls > 0);
    use wasm_encoder::*;
    fn module(bytes: &[u8], entry: &str, after_calls: usize, owned: bool) -> (Vec<u8>, u32) {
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
        let mut calls = bodies[local].1.as_slice();
        if owned && entry == "read-result" {
            // The owner capture starts before COPY. Keep the trap after the
            // generated copy and before any receipt or result publication.
            let (begin, rest) = calls.split_first().expect("owned result capture");
            assert_eq!(
                imports[begin.0 as usize],
                ("suss.bindings.runtime".into(), "async-owner-copy-begin".into())
            );
            calls = rest;
        }
        assert!(calls.len() >= after_calls);
        if entry == "return-result" {
            assert_eq!(
                imports[calls[0].0 as usize],
                ("suss.memory".into(), "cabi_realloc".into())
            );
            assert!(
                calls[1].0 >= imports.len() as u32,
                "second call writes complete result"
            );
            if owned {
                assert_eq!(imports[calls[2].0 as usize].0, "suss.resource.adapter");
                assert!(
                    imports[calls[2].0 as usize].1.ends_with("commit"),
                    "next call commits owned moves"
                );
            } else {
                let returned = calls
                    .iter()
                    .position(|(function, _)| {
                        imports
                            .get(*function as usize)
                            .is_some_and(|(module, name)| {
                                module == "suss.canonical" && name == "return"
                            })
                    })
                    .unwrap();
                assert!(
                    returned == 2 || returned == 3,
                    "ordinary return follows WRITE and optional LOAD_FLAT"
                );
                if returned == 3 {
                    assert!(
                        calls[2].0 >= imports.len() as u32,
                        "direct ordinary result loads its flat values before return"
                    );
                }
                if after_calls > 2 {
                    assert_eq!(
                        after_calls,
                        returned + 2,
                        "late fault follows recursive FREE after canonical return"
                    );
                    assert!(
                        calls[returned + 1].0 >= imports.len() as u32,
                        "recursive FREE is a generated schema function"
                    );
                }
            }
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
                        let (patched, function) = module(candidate, entry, after_calls, owned);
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
        matched, expected_codecs,
        "unexpected selected async codec count; first export uses codec0"
    );
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    (bytes, selected.unwrap())
}
