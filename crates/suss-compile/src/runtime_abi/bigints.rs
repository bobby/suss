//! Original signed-magnitude BigInt storage and arithmetic (#338).
//!
//! Published limbs are GC-owned, little-endian u32s. Only a new result/scratch
//! array is written; zero has sign 0 and no significant limbs. The magnitude
//! capacity can exceed its normalized length. No linear-memory owner escapes.
use super::*;
use Instruction::*;

pub(super) const LIMBS: u32 = PACKED_STORAGE + 2;

mod arithmetic;
mod division;
mod integer;
mod multiplication;
mod representation;
mod text;

pub(super) use arithmetic::arithmetic;
pub(super) use division::division;
pub(super) use integer::integer_functions;
pub(super) use multiplication::multiplication;
pub(super) use representation::representation;
pub(super) use text::string;

const LIMBS_REF: ValType = ValType::Ref(RefType {
    nullable: true,
    heap_type: HeapType::Concrete(LIMBS),
});

/// The immutable BIGINT fields in the runtime type group. Used is normalized
/// by bigint-new and can be smaller than the backing array's capacity.
#[derive(Clone, Copy)]
enum Field {
    Sign,
    Limbs,
    Used,
    Carrier,
}
use Field::*;

fn field(local: u32, field: Field) -> [Instruction<'static>; 3] {
    [
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(BIGINT)),
        StructGet {
            struct_type_index: BIGINT,
            field_index: field as u32,
        },
    ]
}

fn load_fields(code: &mut Vec<Instruction<'static>>, fields: &[(u32, u32, Field)]) {
    for &(object, target, member) in fields {
        code.extend(field(object, member));
        code.push(LocalSet(target));
    }
}

fn limb(array: u32, index: u32) -> [Instruction<'static>; 3] {
    [LocalGet(array), LocalGet(index), ArrayGet(LIMBS)]
}
