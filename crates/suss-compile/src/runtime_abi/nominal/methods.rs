//! Rooted descriptor method tables and numeric class inheritance.
use super::*;

pub(super) fn register(b: &mut Builder) -> (u32, u32, u32) {
    use Instruction::*;
    // Each method key is a rooted nominal descriptor. Matching by reference avoids
    // structural identity or forged duplicate numeric identities.
    let mut method_get = 0;
    let mut method_set = 0;
    for writing in [false, true] {
        let index = if writing { 3 } else { 2 };
        let table = index + 1;
        let fresh = index + 2;
        let length = table + if writing { 2 } else { 1 };
        let typed_table = length + 1;
        let mut body = vec![];
        if writing {
            // Every method table write invalidates call sites' inline
            // caches (#355).
            body.extend([GlobalGet(PROTOCOL_EPOCH_GLOBAL), I32Const(1), I32Add, GlobalSet(PROTOCOL_EPOCH_GLOBAL)]);
        }
        guard(&mut body, 0, DESCRIPTOR);
        guard(&mut body, 1, DESCRIPTOR);
        if writing {
            body.extend([
                LocalGet(2),
                RefTestNonNull(HeapType::Concrete(CLOSURE)),
                I32Eqz,
                If(BlockType::Empty),
                LocalGet(2),
                GlobalGet(SENTINEL_GLOBAL),
                RefEq,
                LocalGet(2),
                sentinel_value(TRUE),
                RefEq,
                I32Or,
                I32Eqz,
                If(BlockType::Empty),
            ]);
            error(&mut body);
            body.push(End);
            get(&mut body, 1, DESCRIPTOR, DESCRIPTOR_SCHEMA);
            body.push(LocalSet(fresh));
            guard(&mut body, fresh, ARGS);
            array(&mut body, fresh);
            body.extend([ArrayLen, If(BlockType::Empty)]);
            error(&mut body);
            body.extend([End, End]);
        }
        get(&mut body, 0, DESCRIPTOR, DESCRIPTOR_METHODS);
        body.push(LocalSet(table));
        guard(&mut body, table, ARGS);
        // Retain the checked array in a typed local for this call only. No
        // callback occurs during lookup; later calls still load the live table.
        body.extend([LocalGet(table), RefCastNonNull(HeapType::Concrete(ARGS)), LocalSet(typed_table)]);
        // Reject malformed odd-length tables before pair indexing.
        body.push(LocalGet(typed_table));
        body.extend([ArrayLen, LocalTee(length), I32Const(1), I32And, If(BlockType::Empty)]);
        error(&mut body);
        body.push(End);
        if !writing {
            fn pair(body: &mut Vec<Instruction<'static>>, table: u32, key: u32, offset: i32) {
                body.extend([LocalGet(table), I32Const(offset), ArrayGet(ARGS),
                    LocalGet(key), RefEq, If(BlockType::Empty), LocalGet(table),
                    I32Const(offset + 1), ArrayGet(ARGS), Return, End]);
            }
            fn exhausted(body: &mut Vec<Instruction<'static>>, length: u32, offset: i32) {
                body.extend([LocalGet(length), I32Const(offset), I32LeU, If(BlockType::Empty),
                    sentinel_value(NIL), Return, End]);
            }
            // Preserve the original short-table/early-hit path exactly. Later
            // complete groups share bounds checks; partial groups still check
            // each remaining pair in order, without a variable-index loop.
            for offset in (0..8).step_by(2) {
                exhausted(&mut body, length, offset);
                pair(&mut body, typed_table, 1, offset);
            }
            for group in (8..32).step_by(8) {
                exhausted(&mut body, length, group);
                body.extend([LocalGet(length), I32Const(group + 8), I32LtU, If(BlockType::Empty)]);
                for offset in (group..group + 8).step_by(2) {
                    if offset != group { exhausted(&mut body, length, offset); }
                    pair(&mut body, typed_table, 1, offset);
                }
                body.extend([sentinel_value(NIL), Return, Else]);
                for offset in (group..group + 8).step_by(2) {
                    pair(&mut body, typed_table, 1, offset);
                }
                body.push(End);
            }
        }
        body.extend([
            I32Const(if writing { 0 } else { 32 }),
            LocalSet(index),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(index),
        ]);
        // No callback occurs during this table walk. Its GC array length is
        // immutable even when an existing slot is replaced, so read it once.
        body.extend([LocalGet(length), I32GeU, BrIf(1)]);
        body.push(LocalGet(typed_table));
        body.extend([
            LocalGet(index),
            ArrayGet(ARGS),
            LocalGet(1),
            RefEq,
            If(BlockType::Empty),
        ]);
        body.push(LocalGet(typed_table));
        body.extend([LocalGet(index), I32Const(1), I32Add]);
        if writing {
            body.extend([LocalGet(2), ArraySet(ARGS), Return]);
        } else {
            body.extend([ArrayGet(ARGS), Return]);
        }
        body.extend([
            End,
            LocalGet(index),
            I32Const(2),
            I32Add,
            LocalSet(index),
            Br(0),
            End,
            End,
        ]);
        if writing {
            body.extend([
                LocalGet(length),
                I32Const(i32::MAX - 2),
                I32GtU,
                If(BlockType::Empty),
            ]);
            error(&mut body);
            body.push(End);
            body.extend([
                LocalGet(length),
                I32Const(2),
                I32Add,
                ArrayNewDefault(ARGS),
                LocalSet(fresh),
            ]);
            array(&mut body, fresh);
            body.push(I32Const(0));
            body.push(LocalGet(typed_table));
            body.push(I32Const(0));
            body.extend([
                LocalGet(length),
                ArrayCopy {
                    array_type_index_dst: ARGS,
                    array_type_index_src: ARGS,
                },
            ]);
            for (offset, value) in [(0, 1), (1, 2)] {
                array(&mut body, fresh);
                body.push(LocalGet(index));
                if offset != 0 {
                    body.extend([I32Const(offset), I32Add]);
                }
                body.extend([LocalGet(value), ArraySet(ARGS)]);
            }
            body.extend([
                LocalGet(0),
                RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
                LocalGet(fresh),
                StructSet {
                    struct_type_index: DESCRIPTOR,
                    field_index: DESCRIPTOR_METHODS,
                },
            ]);
        } else {
            body.extend([sentinel_value(NIL)]);
        }
        let method_function = b.function_with_locals(
            if writing {
                "protocol-method-set"
            } else {
                "protocol-method-get"
            },
            if writing {
                &[VALUE, VALUE, VALUE]
            } else {
                &[VALUE, VALUE]
            },
            if writing { &[] } else { &[VALUE] },
            &[(1, ValType::I32), (if writing { 2 } else { 1 }, VALUE), (1, ValType::I32), (1, reference(ARGS))],
            &body,
        );
        if !writing {
            method_get = method_function;
        } else {
            method_set = method_function;
        }
    }
    // Numeric classes inherit portable protocol extensions from Number. Keep
    // constructor-cache/private-key lookups on the raw descriptor getter.
    let class_method_get = b.function_with_locals("protocol-class-method-get", &[VALUE, VALUE], &[VALUE], &[(1, VALUE)], &[
        LocalGet(0), LocalGet(1), Call(method_get), LocalTee(2), sentinel_value(NIL), RefEq,
        If(BlockType::Empty),
        LocalGet(0), Call(b.names["numeric-class-index"]), I32Const(6), I32LtU, If(BlockType::Empty),
        GlobalGet(numeric_classes::ROOT + 6), LocalGet(1), Call(method_get), Return, End, End, LocalGet(2),
    ]);
    (method_get, method_set, class_method_get)
}
