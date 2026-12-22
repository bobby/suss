//! Original checked named storage for retained source; no host object registry.
use super::*;

mod access;
mod names;
mod storage;

pub(super) use access::constructor_guard;

fn array(body: &mut Vec<Instruction<'static>>, local: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn structure(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32, index: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ty)),
        Instruction::StructGet {
            struct_type_index: ty,
            field_index: index,
        },
    ]);
}
fn guard(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefTestNonNull(HeapType::Concrete(ty)),
        Instruction::I32Eqz,
        Instruction::If(BlockType::Empty),
    ]);
    nominal::error(body);
    body.push(Instruction::End);
}
fn name(body: &mut Vec<Instruction<'static>>, value: &str) {
    let units: Vec<_> = value.encode_utf16().collect();
    body.extend(units.iter().map(|unit| Instruction::I32Const(*unit as i32)));
    body.push(Instruction::ArrayNewFixed {
        array_type_index: STRING,
        array_size: units.len() as u32,
    });
}

const INHERITED_NAMES: &[&str] = &[
    "constructor",
    "__proto__",
    "toString",
    "toLocaleString",
    "valueOf",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];
fn reject_host_names(body: &mut Vec<Instruction<'static>>, equal: u32, names: &[&str]) {
    use Instruction::*;
    for spelling in names {
        // Only a key of the name's length can equal it, so any other key
        // skips building the name (#801).
        body.extend([
            LocalGet(1),
            RefTestNonNull(HeapType::Concrete(STRING)),
            If(BlockType::Result(ValType::I32)),
            LocalGet(1),
            RefCastNonNull(HeapType::Concrete(STRING)),
            ArrayLen,
            I32Const(spelling.encode_utf16().count() as i32),
            I32Eq,
            Else,
            I32Const(0),
            End,
            If(BlockType::Empty),
            LocalGet(1),
        ]);
        name(body, spelling);
        body.extend([Call(equal), If(BlockType::Empty)]);
        nominal::error(body);
        body.extend([End, End]);
    }
}

/// Emit the validated stride-one lookup with the descriptor schema on the
/// stack and the property name in parameter 1.
fn find_field(body: &mut Vec<Instruction<'static>>, find: u32) {
    body.extend([Instruction::LocalGet(1), Instruction::I32Const(1), Instruction::Call(find)]);
}

pub(super) fn functions(b: &mut Builder) -> Vec<u32> {
    let equal = names::key_equal(b);
    let mut callbacks = object_methods::functions(b, equal);
    callbacks.extend(string_methods::functions(b));
    callbacks.extend(string_char_at::functions(b));
    let normalize = names::normalize_key(b);
    let field_supported = names::field_supported(b);
    let find = names::find(b, equal, field_supported);
    access::guards(b, equal, find);
    callbacks.extend(storage::properties(b, equal, normalize, find));
    storage::cached_members(b, normalize, find);
    callbacks.extend(callable_properties::functions(b, equal));
    callbacks
}
