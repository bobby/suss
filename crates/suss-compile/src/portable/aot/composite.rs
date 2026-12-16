//! Generate one set of canonical operations per resolved WIT node.
//!
//! The registry supplies layout and nominal identity to every pass. Source
//! projection and validation precede the argument ownership walk and allocation.
//! Releasing transfer buffers is independent of retiring unclaimed handles.
use super::{self as aot, Scalar};
use wasm_encoder::*;
use wit_parser::Int;

mod buffers;
mod flat;
mod indirect;
mod layout;
mod ownership;
mod source;
mod validate;

pub(super) use layout::{Registry, Shape, flat};

pub(super) const COPY: u32 = 0;
pub(super) const VALIDATE: u32 = 1;
pub(super) const WRITE: u32 = 2;
pub(super) const FREE: u32 = 3;
pub(super) const STORE_FLAT: u32 = 4;
pub(super) const LOAD_FLAT: u32 = 5;
const WIDTH: u32 = 6;
const ARRAY_NEW: u32 = super::HELPERS + 4;
const ARRAY_SET: u32 = super::HELPERS + 5;
const ARRAY_GET: u32 = super::HELPERS + 6;
const ARRAY_LENGTH: u32 = super::HELPERS + 7;

pub(super) fn function(base: u32, node: usize, operation: u32) -> u32 {
    base + node as u32 * WIDTH + operation
}

fn emit(body: &mut Function, instructions: &[Instruction<'_>]) {
    for instruction in instructions {
        body.instruction(instruction);
    }
}
fn memory(offset: u32, align: u32) -> MemArg {
    MemArg {
        offset: u64::from(offset),
        align,
        memory_index: 0,
    }
}
fn load(scalar: Scalar) -> Instruction<'static> {
    use Instruction::*;
    match scalar {
        Scalar::Bool | Scalar::U8 => I32Load8U(memory(0, 0)),
        Scalar::S8 => I32Load8S(memory(0, 0)),
        Scalar::U16 => I32Load16U(memory(0, 1)),
        Scalar::S16 => I32Load16S(memory(0, 1)),
        Scalar::U32 | Scalar::S32 | Scalar::Char => I32Load(memory(0, 2)),
        Scalar::U64 | Scalar::S64 => I64Load(memory(0, 3)),
        Scalar::F32 => F32Load(memory(0, 2)),
        Scalar::F64 => F64Load(memory(0, 3)),
    }
}
fn store(scalar: Scalar) -> Instruction<'static> {
    use Instruction::*;
    match scalar {
        Scalar::Bool | Scalar::U8 | Scalar::S8 => I32Store8(memory(0, 0)),
        Scalar::U16 | Scalar::S16 => I32Store16(memory(0, 1)),
        Scalar::U32 | Scalar::S32 | Scalar::Char => I32Store(memory(0, 2)),
        Scalar::U64 | Scalar::S64 => I64Store(memory(0, 3)),
        Scalar::F32 => F32Store(memory(0, 2)),
        Scalar::F64 => F64Store(memory(0, 3)),
    }
}
fn tag_scalar(tag: Int) -> Scalar {
    match tag {
        Int::U8 => Scalar::U8,
        Int::U16 => Scalar::U16,
        Int::U32 => Scalar::U32,
        Int::U64 => Scalar::U64,
    }
}

struct Locals {
    value: u32,
    tree: u32,
    integer: u32,
    pointer: u32,
    length: u32,
    index: u32,
    unit: u32,
    wide: u32,
    data: u32,
}
impl Locals {
    fn new(parameters: u32) -> Self {
        Self {
            value: parameters,
            tree: parameters + 1,
            integer: parameters + 3,
            pointer: parameters + 4,
            length: parameters + 5,
            index: parameters + 6,
            unit: parameters + 7,
            wide: parameters + 8,
            data: parameters + 9,
        }
    }
    fn declarations() -> Vec<(u32, ValType)> {
        vec![
            (3, super::VALUE),
            (5, ValType::I32),
            (1, ValType::I64),
            (1, ValType::I32),
        ]
    }
    fn string(&self) -> super::strings::Locals {
        super::strings::Locals {
            value: self.value,
            pointer: self.pointer,
            length: self.length,
            index: self.index,
            unit: self.unit,
        }
    }
}
fn strings() -> super::strings::Helpers {
    super::strings::Helpers {
        new: 4,
        length: super::HELPERS,
        unit: super::HELPERS + 1,
        set_unit: 5,
        realloc: super::HELPERS + 2,
    }
}

fn address(body: &mut Function, base: u32, offset: u32) {
    emit(
        body,
        &[
            Instruction::LocalGet(base),
            Instruction::I32Const(offset as i32),
            Instruction::I32Add,
        ],
    );
}
fn array_index(body: &mut Function, index: u32) {
    emit(
        body,
        &[Instruction::I32Const(index as i32), Instruction::RefI31],
    );
}
fn get(body: &mut Function, array: u32, index: u32) {
    body.instruction(&Instruction::LocalGet(array));
    array_index(body, index);
    body.instruction(&Instruction::Call(ARRAY_GET));
}
fn dynamic_get(body: &mut Function, array: u32, index: u32, wide: u32) {
    use Instruction::*;
    emit(body, &[LocalGet(array), LocalGet(index), I64ExtendI32U]);
    for instruction in crate::runtime_abi::long_box_in(wide) {
        body.instruction(&instruction);
    }
    body.instruction(&Call(ARRAY_GET));
}
fn array_length(body: &mut Function, value: u32, locals: &Locals) {
    emit(
        body,
        &[
            Instruction::LocalGet(value),
            Instruction::Call(ARRAY_LENGTH),
            Instruction::LocalSet(locals.value),
        ],
    );
    for instruction in crate::runtime_abi::long_to_i64(locals.value) {
        body.instruction(&instruction);
    }
    emit(
        body,
        &[
            Instruction::I32WrapI64,
            Instruction::LocalSet(locals.length),
        ],
    );
}

fn packed_data(body: &mut Function, value: u32) {
    use Instruction::*;
    emit(
        body,
        &[
            LocalGet(value),
            RefCastNonNull(HeapType::Concrete(crate::runtime_abi::PACKED)),
            StructGet {
                struct_type_index: crate::runtime_abi::PACKED,
                field_index: 0,
            },
        ],
    );
}
fn allocate_array(body: &mut Function, length: u32, locals: &Locals) {
    emit(
        body,
        &[
            Instruction::LocalGet(length),
            Instruction::ArrayNewDefault(crate::runtime_abi::ARGS),
            Instruction::Call(ARRAY_NEW),
            Instruction::LocalSet(locals.tree),
        ],
    );
}

fn set(body: &mut Function, array: u32, index: u32, value: u32) {
    body.instruction(&Instruction::LocalGet(array));
    array_index(body, index);
    emit(
        body,
        &[
            Instruction::LocalGet(value),
            Instruction::Call(ARRAY_SET),
            Instruction::Drop,
        ],
    );
}
fn begin_loop(body: &mut Function, locals: &Locals) {
    use Instruction::*;
    emit(
        body,
        &[
            I32Const(0),
            LocalSet(locals.index),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(locals.index),
            LocalGet(locals.length),
            I32GeU,
            BrIf(1),
        ],
    );
}
fn end_loop(body: &mut Function, locals: &Locals) {
    use Instruction::*;
    emit(
        body,
        &[
            LocalGet(locals.index),
            I32Const(1),
            I32Add,
            LocalSet(locals.index),
            Br(0),
            End,
            End,
        ],
    );
}
fn element_address(body: &mut Function, locals: &Locals, stride: u32) {
    use Instruction::*;
    emit(
        body,
        &[
            LocalGet(locals.data),
            LocalGet(locals.index),
            I32Const(stride as i32),
            I32Mul,
            I32Add,
        ],
    );
}
fn load_list(body: &mut Function, base: u32, locals: &Locals) {
    use Instruction::*;
    emit(
        body,
        &[
            LocalGet(base),
            I32Load(memory(0, 2)),
            LocalSet(locals.data),
            LocalGet(base),
            I32Load(memory(4, 2)),
            LocalSet(locals.length),
        ],
    );
}
fn fail(body: &mut Function, locals: &Locals, name: &str) {
    super::boundary_error_message(
        body,
        locals.value,
        &format!("WIT {name} has an invalid canonical discriminant"),
    );
}

/// Invoke one privately captured constructor/projector with its owned data.
pub(super) fn schema_call(body: &mut Function, root: u32, node: usize, project: bool, value: u32) {
    use Instruction::*;
    body.instruction(&GlobalGet(root));
    array_index(body, 2 * node as u32 + u32::from(project));
    emit(
        body,
        &[
            Call(ARRAY_GET),
            LocalGet(value),
            ArrayNewFixed {
                array_type_index: crate::runtime_abi::ARGS,
                array_size: 1,
            },
            Call(2),
        ],
    );
}

impl Registry<'_> {
    pub fn emit(
        &self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        base: u32,
        root: u32,
        sentinels: u32,
        resource: Option<&aot::resources::Codec<'_>>,
    ) {
        let mut signatures = vec![];
        let mut blocks = vec![];
        for node in &self.nodes {
            let mut store_params = node.flat.clone();
            store_params.push(ValType::I32);
            let shapes = [
                (vec![ValType::I32], vec![super::VALUE]),
                (vec![super::VALUE], vec![]),
                (vec![super::VALUE, ValType::I32], vec![]),
                (vec![ValType::I32], vec![]),
                (store_params, vec![]),
                (vec![ValType::I32], node.flat.clone()),
            ];
            for (params, results) in shapes {
                let index = types.len() + crate::runtime_abi::TYPE_COUNT - 1;
                types.ty().function(params, results);
                signatures.push(index);
            }
            let index = types.len() + crate::runtime_abi::TYPE_COUNT - 1;
            let payload = if matches!(node.shape, Shape::Variant { .. }) {
                &node.flat[1..]
            } else {
                &[]
            };
            types.ty().function([], payload.iter().copied());
            blocks.push(index);
        }
        for (id, node) in self.nodes.iter().enumerate() {
            for operation in 0..WIDTH {
                functions.function(signatures[id * WIDTH as usize + operation as usize]);
                let parameters = match operation {
                    WRITE => 2,
                    STORE_FLAT => node.flat.len() as u32 + 1,
                    _ => 1,
                };
                let locals = Locals::new(parameters);
                let mut declarations = Locals::declarations();
                if operation == LOAD_FLAT {
                    if let Shape::Variant { cases, .. } = &node.shape {
                        for (_, child) in cases {
                            if let Some(child) = child {
                                declarations
                                    .extend(self.nodes[*child].flat.iter().map(|ty| (1, *ty)));
                            }
                        }
                    }
                }
                let mut body = Function::new(declarations);
                match operation {
                    COPY => self.copy(&mut body, id, base, root, sentinels, &locals, resource),
                    VALIDATE => self.validate(&mut body, id, base, sentinels, &locals, resource),
                    WRITE => self.write(&mut body, id, base, sentinels, &locals, resource),
                    FREE => self.free(&mut body, id, base, &locals),
                    STORE_FLAT => self.store_flat(&mut body, id, base, &locals),
                    LOAD_FLAT => self.load_flat(&mut body, id, base, blocks[id], &locals),
                    _ => unreachable!(),
                }
                body.instruction(&Instruction::End);
                code.function(&body);
            }
        }
    }
}

fn tree_tag(body: &mut Function, locals: &Locals) {
    get(body, 0, 0);
    body.instruction(&Instruction::LocalSet(locals.value));
    for instruction in crate::runtime_abi::long_to_i64(locals.value) {
        body.instruction(&instruction);
    }
    emit(
        body,
        &[
            Instruction::I32WrapI64,
            Instruction::LocalSet(locals.integer),
        ],
    );
}
