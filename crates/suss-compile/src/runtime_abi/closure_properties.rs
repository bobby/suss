//! Original closure-owned native dispatch storage, using the existing shared ABI.
//! No global registry retains replaced closures or their implementations.
use super::*;
pub(super) const TAG_GLOBAL: u32 = dynamic::CURRENT + 1;
const KEYS: i32 = 8;

fn guard(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32) {
    use Instruction::*;
    body.extend([
        LocalGet(local),
        RefTestNonNull(HeapType::Concrete(ty)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(body);
    body.push(End);
}
fn field(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32, index: u32) {
    use Instruction::*;
    body.extend([
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(ty)),
        StructGet {
            struct_type_index: ty,
            field_index: index,
        },
    ]);
}
fn array(body: &mut Vec<Instruction<'static>>, local: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn nil(body: &mut Vec<Instruction<'static>>) {
    body.extend([sentinel_value(NIL)]);
}

pub(super) fn functions(b: &mut Builder) -> u32 {
    use Instruction::*;
    // A universal closure's environment; any other closure has none (nil).
    // The universal test comes first (#378): it is an exact type match, inline
    // in wasmtime 49, where a closure test of a universal closure is an
    // out-of-line subtype check. Anything else must still be a closure.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(UNIVERSAL)),
        If(BlockType::Result(VALUE)),
    ];
    field(&mut body, 0, UNIVERSAL, UNIVERSAL_ENVIRONMENT);
    body.push(Else);
    guard(&mut body, 0, CLOSURE);
    nil(&mut body);
    body.push(End);
    let environment = b.function("closure-environment", &[VALUE], &[VALUE], &body);

    // A closure's property storage, `[keyed properties, named table, display name]`,
    // created in its `properties` field on first use (ADR-0004). Until then
    // the field holds nil or the display name a source function was made
    // with (#801), so making a closure allocates nothing for its name.
    let mut body = vec![];
    guard(&mut body, 0, CLOSURE);
    field(&mut body, 0, CLOSURE, CLOSURE_PROPERTIES);
    body.extend([LocalTee(1), RefTestNonNull(HeapType::Concrete(ARGS)), I32Eqz, If(BlockType::Empty)]);
    nil(&mut body);
    body.extend([I32Const(0), ArrayNewDefault(ARGS), LocalGet(1)]);
    body.extend([
        ArrayNewFixed {
            array_type_index: ARGS,
            array_size: 3,
        },
        LocalSet(1),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(CLOSURE)),
        LocalGet(1),
        StructSet {
            struct_type_index: CLOSURE,
            field_index: CLOSURE_PROPERTIES,
        },
        End,
        LocalGet(1),
    ]);
    let fields = b.function_with_locals(
        "closure-property-fields",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    let mut body = vec![LocalGet(0), Call(fields), LocalSet(1)];
    guard(&mut body, 1, ARGS);
    array(&mut body, 1);
    body.extend([I32Const(2), ArrayGet(ARGS), LocalSet(1)]);
    // An unset kernel name must fail visibly; it is not an anonymous source fn.
    guard(&mut body, 1, super::STRING);
    body.push(LocalGet(1));
    b.function_with_locals(
        "closure-source-name",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    let mut body = vec![LocalGet(0), Call(fields), LocalSet(2)];
    guard(&mut body, 2, ARGS);
    guard(&mut body, 1, super::STRING);
    array(&mut body, 2);
    body.extend([I32Const(2), LocalGet(1), ArraySet(ARGS)]);
    b.function_with_locals(
        "closure-source-name-initialize",
        &[VALUE, VALUE],
        &[],
        &[(1, VALUE)],
        &body,
    );
    // Native dispatch keys live in a dense array allocated on first assignment.
    for (writing, name) in [(false, "closure-property-get"), (true, "closure-property-set")] {
        let owner = if writing { 3 } else { 2 };
        let keys = owner + 1;
        let mut body = vec![
            LocalGet(1),
            I32Const(KEYS - 1),
            I32GtU,
            If(BlockType::Empty),
        ];
        nominal::error(&mut body);
        body.push(End);
        if writing {
            body.extend([GlobalGet(PROTOCOL_EPOCH_GLOBAL), I32Const(1), I32Add, GlobalSet(PROTOCOL_EPOCH_GLOBAL)]);
        }
        body.extend([LocalGet(0), Call(fields), LocalSet(owner)]);
        guard(&mut body, owner, ARGS);
        array(&mut body, owner);
        body.extend([I32Const(0), ArrayGet(ARGS), LocalTee(keys)]);
        body.extend([
            RefTestNonNull(HeapType::Concrete(ARGS)),
            I32Eqz,
            If(BlockType::Empty),
        ]);
        if writing {
            body.extend([I32Const(KEYS), ArrayNewDefault(ARGS), LocalSet(keys)]);
            array(&mut body, owner);
            body.extend([I32Const(0), LocalGet(keys), ArraySet(ARGS)]);
        } else {
            body.extend([sentinel_value(NIL), Return]);
        }
        body.push(End);
        array(&mut body, keys);
        body.extend([ArrayLen, I32Const(KEYS), I32Ne, If(BlockType::Empty)]);
        nominal::error(&mut body);
        body.push(End);
        array(&mut body, keys);
        body.push(LocalGet(1));
        if writing {
            body.extend([LocalGet(2), ArraySet(ARGS), LocalGet(2)]);
        } else {
            body.extend([
                ArrayGet(ARGS),
                LocalTee(keys),
                RefIsNull,
                If(BlockType::Result(VALUE)),
                sentinel_value(NIL),
                Else,
                LocalGet(keys),
                End,
            ]);
        }
        b.function_with_locals(
            name,
            if writing {
                &[VALUE, ValType::I32, VALUE]
            } else {
                &[VALUE, ValType::I32]
            },
            &[VALUE],
            &[(2, VALUE)],
            &body,
        );
    }
    environment
}
