//! Allocate typed Wasm locals after lowering. This includes compiler-generated
//! uses (boxing, caches, block argument moves and continuation spills) which
//! do not have a one-to-one correspondence with IR operands.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use wasm_encoder::{Encode, Function, ValType};
use wasmparser::{BinaryReader, FunctionBody, Operator};

struct Interval {
    first: usize,
    last: usize,
    // A definition dominates later uses until its enclosing arm ends.
    scope: usize,
    // A value entering a loop must survive a back edge after its last read.
    carried: Option<usize>,
}

#[derive(Clone, Copy)]
struct Scope {
    id: usize,
    outer_loop: Option<usize>,
}

pub(super) fn assign(
    function: Function,
    params: u32,
    declarations: &[(u32, ValType)],
) -> wasmparser::Result<Function> {
    let bytes = function.into_raw_body();
    let body = FunctionBody::new(BinaryReader::new(&bytes, 0));
    let mut reader = body.get_operators_reader()?;
    let start = reader.original_position() as usize;
    let types: Vec<_> = declarations
        .iter()
        .flat_map(|&(n, ty)| std::iter::repeat_n(ty, n as usize))
        .collect();
    let mut intervals: Vec<Option<Interval>> = (0..types.len()).map(|_| None).collect();
    let mut scopes = vec![Scope {
        id: 0,
        outer_loop: None,
    }];
    let mut ends = vec![bytes.len()];
    let mut patches = Vec::new();
    while !reader.eof() {
        let pos = reader.original_position() as usize;
        let op = reader.read()?;
        let scope = *scopes.last().expect("inside function");
        match op {
            Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
            | Operator::Else => {
                if matches!(op, Operator::Else) {
                    ends[scope.id] = pos;
                    scopes.pop();
                }
                let id = ends.len();
                ends.push(bytes.len());
                let outer_loop = scope
                    .outer_loop
                    .or_else(|| matches!(op, Operator::Loop { .. }).then_some(id));
                scopes.push(Scope { id, outer_loop });
            }
            Operator::End => {
                ends[scope.id] = pos;
                scopes.pop();
            }
            Operator::LocalGet { local_index }
            | Operator::LocalSet { local_index }
            | Operator::LocalTee { local_index }
                if local_index >= params =>
            {
                let i = (local_index - params) as usize;
                let span = intervals[i].get_or_insert_with(|| Interval {
                    // A read before a dominating definition needs the original
                    // zero/null value, even on paths that skip a prior write.
                    first: if matches!(op, Operator::LocalGet { .. }) {
                        0
                    } else {
                        pos
                    },
                    last: pos,
                    scope: scope.id,
                    carried: None,
                });
                if pos > ends[span.scope] {
                    span.first = 0;
                }
                span.last = pos;
                span.carried = scope.outer_loop;
                patches.push((pos, reader.original_position() as usize, i));
            }
            _ => {}
        }
    }

    // Linear scan. Only equal Wasm types can share storage, including nullability
    // and the concrete heap type. Function arguments keep their ABI indices.
    let mut ranges = Vec::new();
    for (i, interval) in intervals.into_iter().enumerate() {
        if let Some(Interval {
            first,
            last,
            carried,
            ..
        }) = interval
        {
            ranges.push((first, i, carried.map_or(last, |s| ends[s])));
        }
    }
    ranges.sort_unstable();
    let mut active = BinaryHeap::<Reverse<(usize, u32)>>::new();
    let mut free = HashMap::<ValType, Vec<u32>>::new();
    let mut physical = Vec::new();
    let mut indices = vec![0; types.len()];
    for (first, i, last) in ranges {
        while let Some(&Reverse((end, slot))) = active.peek() {
            if end >= first {
                break;
            }
            active.pop();
            free.entry(physical[slot as usize]).or_default().push(slot);
        }
        let slot = free
            .get_mut(&types[i])
            .and_then(Vec::pop)
            .unwrap_or_else(|| {
                physical.push(types[i]);
                physical.len() as u32 - 1
            });
        active.push(Reverse((last, slot)));
        indices[i] = params + slot;
    }
    let mut result = Function::new_with_locals_types(physical);
    let mut cursor = start;
    let mut encoded = Vec::new();
    for (pos, end, i) in patches {
        // Retain the single-byte local opcode and rewrite just its immediate.
        result.raw(bytes[cursor..=pos].iter().copied());
        indices[i].encode(&mut encoded);
        result.raw(encoded.drain(..));
        cursor = end;
    }
    result.raw(bytes[cursor..].iter().copied());
    Ok(result)
}
