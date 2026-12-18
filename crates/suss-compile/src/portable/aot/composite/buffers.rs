//! Allocate list storage and release canonical buffers without dropping handles.
use super::*;

impl Registry<'_> {
    pub(super) fn allocate_list(
        &self,
        body: &mut Function,
        element: usize,
        stride: u32,
        locals: &Locals,
    ) {
        use Instruction::*;
        array_length(body, 0, locals);
        emit(
            body,
            &[
                I32Const(0),
                I32Const(0),
                I32Const(self.nodes[element].align as i32),
                LocalGet(locals.length),
                I64ExtendI32U,
                I64Const(i64::from(stride)),
                I64Mul,
                LocalTee(locals.wide),
                I64Const(i64::from(u32::MAX)),
                I64GtU,
                If(BlockType::Empty),
                Unreachable,
                End,
                LocalGet(locals.wide),
                I32WrapI64,
                Call(aot::HELPERS + 2),
                LocalSet(locals.data),
                LocalGet(1),
                LocalGet(locals.data),
                I32Store(memory(0, 2)),
                LocalGet(1),
                LocalGet(locals.length),
                I32Store(memory(4, 2)),
            ],
        );
    }

    pub(super) fn free(&self, body: &mut Function, id: usize, base: u32, locals: &Locals) {
        use Instruction::*;
        match &self.nodes[id].shape {
            Shape::Scalar(_)
            | Shape::Resource { .. }
            | Shape::ErrorContext
            | Shape::Reader { .. } => {}
            Shape::String => emit(
                body,
                &[
                    LocalGet(0),
                    I32Load(memory(0, 2)),
                    LocalGet(0),
                    I32Load(memory(4, 2)),
                    I32Const(2),
                    I32Mul,
                    Call(aot::HELPERS + 3),
                ],
            ),
            Shape::Product { fields, .. } => {
                for (_, offset, child) in fields {
                    if self.nodes[*child].dynamic {
                        address(body, 0, *offset);
                        body.instruction(&Call(function(base, *child, FREE)));
                    }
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
                        LocalSet(locals.integer),
                    ],
                );
                for (index, (_, child)) in cases.iter().enumerate() {
                    emit(
                        body,
                        &[
                            LocalGet(locals.integer),
                            I32Const(index as i32),
                            I32Eq,
                            If(BlockType::Empty),
                        ],
                    );
                    if let Some(child) = child {
                        if self.nodes[*child].dynamic {
                            address(body, 0, *payload);
                            body.instruction(&Call(function(base, *child, FREE)));
                        }
                    }
                    body.instruction(&Return).instruction(&End);
                }
                fail(body, locals, &self.nodes[id].name);
            }
            Shape::List {
                element, stride, ..
            } => {
                load_list(body, 0, locals);
                if self.nodes[*element].dynamic {
                    begin_loop(body, locals);
                    element_address(body, locals, *stride);
                    body.instruction(&Call(function(base, *element, FREE)));
                    end_loop(body, locals);
                }
                emit(
                    body,
                    &[
                        LocalGet(locals.data),
                        LocalGet(locals.length),
                        I32Const(*stride as i32),
                        I32Mul,
                        Call(aot::HELPERS + 3),
                    ],
                );
            }
        }
    }
}
