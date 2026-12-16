//! Guarded edits of canonical, already editable HAMT storage for i31 keys.
//! Unsupported paths decline without writing; core retains full collisions/COW.
//! Layout/algorithm reference: pinned core.cljs c4295f303100bbf5afac449242d30bca1126f1a1,
//! BitmapIndexedNode/ArrayNode, imported with EPL provenance in core-import.json.
//! This original WasmGC implementation uses the existing shared nominal storage.
use super::*;
use Instruction::*;

mod allocation;
mod array_node;
mod bitmap;
mod eligibility;

const MAP: u32 = transient_vectors::GLOBAL_LIMIT;
const BITMAP: u32 = MAP + 1;
const ARRAY: u32 = MAP + 2;
const TOKEN: u32 = MAP + 3;
const VECTOR: u32 = MAP + 4;
pub(super) const GLOBAL_LIMIT: u32 = VECTOR + 1;

// Slots in the registered source descriptor schemas.
const MAP_EDIT: i32 = 0;
const MAP_ROOT: i32 = 1;
const MAP_COUNT: i32 = 2;
const NODE_EDIT: i32 = 0;
const NODE_STATE: i32 = 1;
const NODE_STORAGE: i32 = 2;
const VECTOR_COUNT: i32 = 1;
const VECTOR_TAIL: i32 = 4;

pub(super) fn append_globals(globals: &mut GlobalSection) {
    assert_eq!(globals.len(), MAP);
    for _ in 0..5 {
        globals.global(
            GlobalType {
                val_type: VALUE,
                mutable: true,
                shared: false,
            },
            &ConstExpr::extended([sentinel_value(NIL)]),
        );
    }
}

fn miss(code: &mut Vec<Instruction<'static>>) {
    code.extend([If(BlockType::Empty), sentinel_value(UNDEFINED), Return, End]);
}
fn cast(ty: HeapType, depth: u32) -> Instruction<'static> {
    BrOnCastFail {
        relative_depth: depth,
        from_ref_type: RefType::EQREF,
        to_ref_type: RefType {
            nullable: false,
            heap_type: ty,
        },
    }
}
fn nullable(ty: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: true,
        heap_type: HeapType::Concrete(ty),
    })
}
fn field(code: &mut Vec<Instruction<'static>>, array: u32, slot: i32) {
    code.extend([
        LocalGet(array),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(slot),
        ArrayGet(ARGS),
    ]);
}
// Save the checked OBJECT and its fields. The caller separately
// checks its descriptor when accepting more than one node type.
fn object(
    code: &mut Vec<Instruction<'static>>,
    value: u32,
    destination: u32,
    count: i32,
    depth: u32,
    checked_object: u32,
) {
    code.extend([
        LocalGet(value),
        cast(HeapType::Concrete(OBJECT), depth),
        LocalTee(checked_object),
        StructGet {
            struct_type_index: OBJECT,
            field_index: 1,
        },
        LocalTee(destination),
        ArrayLen,
        I32Const(count),
        I32Ne,
    ]);
    miss(code);
}
fn object_descriptor(object: u32) -> [Instruction<'static>; 3] {
    [
        LocalGet(object),
        RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet { struct_type_index: OBJECT, field_index: 0 },
    ]
}
fn descriptor(code: &mut Vec<Instruction<'static>>, object: u32, global: u32) {
    code.extend(object_descriptor(object));
    code.extend([GlobalGet(global), RefEq]);
}
fn require_descriptor(code: &mut Vec<Instruction<'static>>, object: u32, global: u32) {
    descriptor(code, object, global);
    code.push(I32Eqz);
    miss(code);
}
// Read object-array storage from the checked packed wrapper.
fn storage(code: &mut Vec<Instruction<'static>>, depth: u32, destination: u32) {
    code.extend([
        cast(HeapType::Concrete(PACKED), depth),
        StructGet {
            struct_type_index: PACKED,
            field_index: 0,
        },
        cast(HeapType::Concrete(ARGS), depth),
        LocalSet(destination),
    ]);
}


/// Locals shared by the guarded traversal and the two node edit paths.
struct EditLocals {
    map_fields: u32,
    node_fields: u32,
    node_storage: u32,
    checked_object: u32,
    slot_key: u32,
    edit: u32,
    node: u32,
    hash: u32,
    map_count: u32,
    shift: u32,
    bitmap: u32,
    insertion_bit: u32,
    pair_offset: u32,
    slot_count: u32,
    capacity: u32,
    hash_scratch: u32,
    raw_key_or_bitmap: u32,
    next_storage: u32,
    replace_storage: u32,
    parent_storage: u32,
    parent_index: u32,
}

fn increment_map_count(code: &mut Vec<Instruction<'static>>, slots: &EditLocals) {
    code.extend([
        LocalGet(slots.map_fields),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(MAP_COUNT),
        LocalGet(slots.map_count),
        I32Const(1),
        I32Add,
        RefI31,
        ArraySet(ARGS),
    ]);
}

pub(super) fn functions(b: &mut Builder) {
    let mut code = vec![];
    for i in 0..5 {
        code.extend(object_descriptor(i));
        code.push(LocalSet(i + 5));
    }
    for (i, global) in [MAP, BITMAP, ARRAY, TOKEN, VECTOR].into_iter().enumerate() {
        code.extend([LocalGet(i as u32 + 5), GlobalSet(global)]);
    }
    code.push(sentinel_value(NIL));
    b.function_with_locals(
        "transient-map-types-register",
        &[VALUE; 5],
        &[VALUE],
        &[(5, VALUE)],
        &code,
    );

    let (leaf, split) = allocation::new_nodes(b);
    let promote = allocation::promotion(b, leaf);


    let assoc = assoc(b, leaf, split, promote);
    conj(b, assoc);
}

fn assoc(b: &mut Builder, leaf: u32, split: u32, promote: u32) -> u32 {
    let params = [VALUE; 3];
    let mut locals = Locals::new(&params);
    let slots = EditLocals {
        map_fields: locals.alloc(nullable(ARGS)),
        node_fields: locals.alloc(nullable(ARGS)),
        node_storage: locals.alloc(nullable(ARGS)),
        checked_object: locals.alloc(nullable(OBJECT)),
        slot_key: locals.alloc(VALUE),
        edit: locals.alloc(VALUE),
        node: locals.alloc(VALUE),
        hash: locals.alloc(ValType::I32),
        map_count: locals.alloc(ValType::I32),
        shift: locals.alloc(ValType::I32),
        bitmap: locals.alloc(ValType::I32),
        insertion_bit: locals.alloc(ValType::I32),
        pair_offset: locals.alloc(ValType::I32),
        slot_count: locals.alloc(ValType::I32),
        capacity: locals.alloc(ValType::I32),
        hash_scratch: locals.alloc(ValType::I32),
        raw_key_or_bitmap: locals.alloc(ValType::I64),
        next_storage: locals.alloc(nullable(ARGS)),
        replace_storage: locals.alloc(ValType::I32),
        parent_storage: locals.alloc(nullable(ARGS)),
        parent_index: locals.alloc(ValType::I32),
    };
    let mut code = Vec::new();
    eligibility::map(&mut code, &slots);
    code.extend([
        LocalSet(slots.hash),
        I32Const(0),
        LocalSet(slots.shift),
        Loop(BlockType::Empty),
    ]);

    eligibility::node(&mut code, &slots);
    bitmap::edit(&mut code, &slots, b, split, promote);
    array_node::edit(&mut code, &slots, leaf);
    code.extend([
        Br(0),
        End,
        Unreachable,
        End,
        Drop,
        sentinel_value(UNDEFINED),
    ]);
    b.function_with_locals(
        "transient-map-assoc",
        &params,
        &[VALUE],
        &locals.groups,
        &code,
    )
}

fn conj(b: &mut Builder, assoc: u32) {
    // Canonical two-element vector entry. Its fields/storage remain private;
    // custom map entries and vectors of other lengths retain protocol handling.
    let mut code = vec![Block(BlockType::Result(VALUE))];
    object(&mut code, 1, 4, 6, 0, 6);
    require_descriptor(&mut code, 6, VECTOR);
    field(&mut code, 4, VECTOR_COUNT);
    code.extend([I32Const(2), RefI31, RefEq, I32Eqz]);
    miss(&mut code);
    field(&mut code, 4, VECTOR_TAIL);
    storage(&mut code, 0, 5);
    code.extend([
        LocalGet(5),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        I32Const(2),
        I32Ne,
    ]);
    miss(&mut code);
    code.push(LocalGet(0));
    field(&mut code, 5, 0);
    field(&mut code, 5, 1);
    code.extend([Call(assoc), Return, End, Drop, sentinel_value(UNDEFINED)]);
    b.function_with_locals(
        "transient-map-conj",
        &[VALUE; 2],
        &[VALUE],
        &[(2, VALUE), (2, nullable(ARGS)), (1, nullable(OBJECT))],
        &code,
    );
}
