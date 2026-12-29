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
    loop_depth: usize,
    // A value entering a loop must survive a back edge after its last read.
    carried: Option<usize>,
}

pub(super) fn assign(
    function: Function,
    params: u32,
    declarations: &[(u32, ValType)],
    // Ascending code offsets, moved to where the same code ends up.
    positions: &mut [(usize, usize)],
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
    let mut scopes = vec![0];
    let mut loops = Vec::new();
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
                    ends[scope] = pos;
                    scopes.pop();
                }
                let id = ends.len();
                ends.push(bytes.len());
                if matches!(op, Operator::Loop { .. }) {
                    loops.push(id);
                }
                scopes.push(id);
            }
            Operator::End => {
                if loops.last() == Some(&scope) {
                    loops.pop();
                }
                ends[scope] = pos;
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
                    scope,
                    loop_depth: loops.len(),
                    carried: None,
                });
                if pos > ends[span.scope] {
                    span.first = 0;
                }
                span.last = pos;
                // Writes inside the loop that dominate every use run on
                // each iteration. Only extend through loops entered after
                // the definition, or all loops if we need the default value.
                let depth = if span.first == 0 { 0 } else { span.loop_depth };
                span.carried = loops.get(depth).copied();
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
    let mut positions = positions.iter_mut().peekable();
    for (pos, end, i) in patches {
        while let Some((offset, _)) = positions.next_if(|(offset, _)| *offset <= pos) {
            *offset = result.byte_len() + *offset - cursor;
        }
        // Retain the single-byte local opcode and rewrite just its immediate.
        result.raw(bytes[cursor..=pos].iter().copied());
        indices[i].encode(&mut encoded);
        result.raw(encoded.drain(..));
        cursor = end;
    }
    for (offset, _) in positions {
        *offset = result.byte_len() + *offset - cursor;
    }
    result.raw(bytes[cursor..].iter().copied());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{BlockType, Instruction::*};

    // Return the physical local indices in access order. These tests cover
    // join and loop patterns where assigning by last textual read is unsound.
    fn indices(ops: &[wasm_encoder::Instruction<'_>]) -> Vec<u32> {
        let decls = [(3, ValType::I32)];
        let mut f = Function::new(decls);
        for op in ops {
            f.instruction(op);
        }
        f.instruction(&End);
        let bytes = assign(f, 1, &decls, &mut []).unwrap().into_raw_body();
        let body = FunctionBody::new(BinaryReader::new(&bytes, 0));
        body.get_operators_reader()
            .unwrap()
            .into_iter()
            .filter_map(|op| match op.unwrap() {
                Operator::LocalGet { local_index }
                | Operator::LocalSet { local_index }
                | Operator::LocalTee { local_index } => Some(local_index),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn skipped_definition_preserves_default_at_join() {
        let slots = indices(&[
            I32Const(7),
            LocalSet(1),
            LocalGet(0),
            If(BlockType::Empty),
            I32Const(42),
            LocalSet(2),
            End,
            LocalGet(2),
            Drop,
        ]);
        assert_eq!(slots[1], 0);
        assert_ne!(slots[0], slots[3]);
        assert_eq!(slots[2], slots[3]);
    }

    #[test]
    fn loop_input_survives_while_iteration_temporaries_share() {
        let slots = indices(&[
            I32Const(42),
            LocalSet(1),
            Loop(BlockType::Empty),
            LocalGet(1),
            Drop,
            I32Const(12),
            LocalTee(2),
            Drop,
            I32Const(2),
            LocalSet(3),
            LocalGet(0),
            BrIf(0),
            End,
        ]);
        assert_ne!(slots[1], slots[2]);
        assert_eq!(slots[2], slots[3]);
    }
}
