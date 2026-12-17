//! Marshal flat parameters and results through the canonical memory layout.
use super::*;

impl Registry<'_> {
    pub(super) fn store_flat(&self, body: &mut Function, id: usize, base: u32, locals: &Locals) {
        use Instruction::*;
        let node = &self.nodes[id];
        let pointer = node.flat.len() as u32;
        match &node.shape {
            Shape::Resource { .. } | Shape::ErrorContext | Shape::Reader { .. } => emit(
                body,
                &[LocalGet(pointer), LocalGet(0), I32Store(memory(0, 2))],
            ),
            Shape::Scalar(scalar) => {
                if let Some((flags, names)) = &node.symbols {
                    if !flags || names.len() < 32 {
                        emit(
                            body,
                            &[
                                LocalGet(0),
                                I32Const(if *flags {
                                    (1_u32 << names.len()) as i32
                                } else {
                                    names.len() as i32
                                }),
                                I32GeU,
                                If(BlockType::Empty),
                            ],
                        );
                        fail(body, locals, &node.name);
                        body.instruction(&End);
                    }
                }
                emit(body, &[LocalGet(pointer), LocalGet(0), store(*scalar)]);
            }
            Shape::String | Shape::List { .. } => emit(
                body,
                &[
                    LocalGet(pointer),
                    LocalGet(0),
                    I32Store(memory(0, 2)),
                    LocalGet(pointer),
                    LocalGet(1),
                    I32Store(memory(4, 2)),
                ],
            ),
            Shape::Product { fields, .. } => {
                let mut field = 0;
                for (_, offset, child) in fields {
                    for index in 0..self.nodes[*child].flat.len() {
                        body.instruction(&LocalGet(field + index as u32));
                    }
                    address(body, pointer, *offset);
                    body.instruction(&Call(function(base, *child, STORE_FLAT)));
                    field += self.nodes[*child].flat.len() as u32;
                }
            }
            Shape::Variant {
                tag,
                payload,
                cases,
            } => {
                emit(
                    body,
                    &[LocalGet(pointer), LocalGet(0), store(tag_scalar(*tag))],
                );
                for (index, (_, child)) in cases.iter().enumerate() {
                    emit(
                        body,
                        &[
                            LocalGet(0),
                            I32Const(index as i32),
                            I32Eq,
                            If(BlockType::Empty),
                        ],
                    );
                    if let Some(child) = child {
                        for (field, ty) in self.nodes[*child].flat.iter().enumerate() {
                            body.instruction(&LocalGet(field as u32 + 1));
                            cast(body, node.flat[field + 1], *ty);
                        }
                        address(body, pointer, *payload);
                        body.instruction(&Call(function(base, *child, STORE_FLAT)));
                    }
                    body.instruction(&Return).instruction(&End);
                }
                fail(body, locals, &node.name);
            }
        }
    }

    pub(super) fn load_flat(
        &self,
        body: &mut Function,
        id: usize,
        base: u32,
        block: u32,
        locals: &Locals,
    ) {
        use Instruction::*;
        let node = &self.nodes[id];
        match &node.shape {
            Shape::Resource { .. } | Shape::ErrorContext | Shape::Reader { .. } => {
                emit(body, &[LocalGet(0), I32Load(memory(0, 2))])
            }
            Shape::Scalar(scalar) => emit(body, &[LocalGet(0), load(*scalar)]),
            Shape::String | Shape::List { .. } => emit(
                body,
                &[
                    LocalGet(0),
                    I32Load(memory(0, 2)),
                    LocalGet(0),
                    I32Load(memory(4, 2)),
                ],
            ),
            Shape::Product { fields, .. } => {
                for (_, offset, child) in fields {
                    address(body, 0, *offset);
                    body.instruction(&Call(function(base, *child, LOAD_FLAT)));
                }
            }
            Shape::Variant {
                tag,
                payload,
                cases,
            } => {
                emit(
                    body,
                    &[
                        LocalGet(0),
                        load(tag_scalar(*tag)),
                        LocalTee(locals.integer),
                    ],
                );
                let mut temporary = locals.data + 1;
                for (index, (_, child)) in cases.iter().enumerate() {
                    emit(
                        body,
                        &[
                            LocalGet(locals.integer),
                            I32Const(index as i32),
                            I32Eq,
                            If(BlockType::FunctionType(block)),
                        ],
                    );
                    if let Some(child) = child {
                        address(body, 0, *payload);
                        body.instruction(&Call(function(base, *child, LOAD_FLAT)));
                        let values = &self.nodes[*child].flat;
                        for field in (0..values.len()).rev() {
                            body.instruction(&LocalSet(temporary + field as u32));
                        }
                        for (field, ty) in node.flat[1..].iter().enumerate() {
                            if field < values.len() {
                                body.instruction(&LocalGet(temporary + field as u32));
                                cast(body, values[field], *ty);
                            } else {
                                zero(body, *ty);
                            }
                        }
                        temporary += values.len() as u32;
                    } else {
                        for ty in &node.flat[1..] {
                            zero(body, *ty);
                        }
                    }
                    body.instruction(&Else);
                }
                fail(body, locals, &node.name);
                for _ in cases {
                    body.instruction(&End);
                }
            }
        }
    }
}

fn zero(body: &mut Function, ty: ValType) {
    body.instruction(&match ty {
        ValType::I32 => Instruction::I32Const(0),
        ValType::I64 => Instruction::I64Const(0),
        ValType::F32 => Instruction::F32Const(0.0.into()),
        ValType::F64 => Instruction::F64Const(0.0.into()),
        _ => unreachable!(),
    });
}
/// Canonical variant joins carry float payload bits, never numeric conversions.
fn cast(body: &mut Function, from: ValType, to: ValType) {
    use Instruction::*;
    if from == to {
        return;
    }
    match (from, to) {
        (ValType::I32, ValType::F32) => {
            body.instruction(&F32ReinterpretI32);
        }
        (ValType::F32, ValType::I32) => {
            body.instruction(&I32ReinterpretF32);
        }
        (ValType::I64, ValType::F64) => {
            body.instruction(&F64ReinterpretI64);
        }
        (ValType::F64, ValType::I64) => {
            body.instruction(&I64ReinterpretF64);
        }
        (ValType::I64, ValType::I32) => {
            body.instruction(&I32WrapI64);
        }
        (ValType::I32, ValType::I64) => {
            body.instruction(&I64ExtendI32U);
        }
        (ValType::I64, ValType::F32) => {
            emit(body, &[I32WrapI64, F32ReinterpretI32]);
        }
        (ValType::F32, ValType::I64) => {
            emit(body, &[I32ReinterpretF32, I64ExtendI32U]);
        }
        _ => unreachable!("invalid canonical join {from:?} -> {to:?}"),
    }
}
