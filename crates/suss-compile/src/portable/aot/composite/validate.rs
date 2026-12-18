//! Check the projected Suss value before transferring handles or allocating memory.
use super::*;

impl Registry<'_> {
    pub(super) fn validate(
        &self,
        body: &mut Function,
        id: usize,
        base: u32,
        sentinels: u32,
        locals: &Locals,
        resource: Option<&aot::resources::Codec<'_>>,
        context: Option<&aot::error_contexts::Codec>,
    ) {
        use Instruction::*;
        let node = &self.nodes[id];
        match &node.shape {
            Shape::ErrorContext => {
                let codec = context.expect("installed error-context carrier");
                emit(body, &[LocalGet(0), Call(codec.handle), Drop]);
            }
            Shape::Reader { id, .. } => {
                let codec = resource.expect("installed canonical endpoint ownership carrier");
                codec.validate(body, *id, true);
                return;
            }
            Shape::Resource { id, owned } => {
                if let Some(codec) = resource {
                    codec.validate(body, *id, *owned);
                } else {
                    body.instruction(&Unreachable);
                }
            }

            Shape::Scalar(scalar) => {
                emit(body, &[LocalGet(0), LocalSet(locals.value)]);
                aot::lower_scalar(
                    body,
                    *scalar,
                    locals.value,
                    locals.integer,
                    locals.wide,
                    &node.name,
                    sentinels,
                );
                body.instruction(&Drop);
            }
            Shape::String => {
                emit(body, &[LocalGet(0), LocalSet(locals.value)]);
                aot::strings::validate(body, &locals.string(), &strings(), |body| {
                    aot::boundary_error_message(
                        body,
                        locals.value,
                        "WIT composite contains an incompatible Unicode string",
                    )
                });
            }
            Shape::Product { fields, .. } => {
                if let Some((_, kind)) = node.fixed_element.and_then(|child| self.packed(child)) {
                    packed_data(body, 0);
                    emit(
                        body,
                        &[
                            RefTestNonNull(HeapType::Concrete(crate::runtime_abi::ARGS)),
                            I32Eqz,
                            If(BlockType::Empty),
                        ],
                    );
                    packed_data(body, 0);
                    emit(
                        body,
                        &[
                            RefTestNonNull(HeapType::Concrete(
                                crate::runtime_abi::PACKED_STORAGE + kind,
                            )),
                            I32Eqz,
                            If(BlockType::Empty),
                        ],
                    );
                    aot::boundary_error_message(
                        body,
                        locals.value,
                        "WIT fixed-length list returned a primitive array of another element type",
                    );
                    body.instruction(&End);
                    array_length(body, 0, locals);
                    emit(
                        body,
                        &[
                            LocalGet(locals.length),
                            I32Const(fields.len() as i32),
                            I32Ne,
                            If(BlockType::Empty),
                        ],
                    );
                    fail(body, locals, &node.name);
                    emit(body, &[End, Return, End]);
                }
                for (index, (_, _, child)) in fields.iter().enumerate() {
                    get(body, 0, index as u32);
                    body.instruction(&Call(function(base, *child, VALIDATE)));
                }
            }
            Shape::Variant { cases, .. } => {
                tree_tag(body, locals);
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
                        get(body, 0, 1);
                        body.instruction(&Call(function(base, *child, VALIDATE)));
                    }
                    body.instruction(&Return).instruction(&End);
                }
                fail(body, locals, &node.name);
            }
            Shape::List { element, .. } => {
                if let Some((_, kind)) = self.packed(*element) {
                    emit(
                        body,
                        &[
                            LocalGet(0),
                            RefCastNonNull(HeapType::Concrete(crate::runtime_abi::PACKED)),
                            StructGet {
                                struct_type_index: crate::runtime_abi::PACKED,
                                field_index: 0,
                            },
                            RefTestNonNull(HeapType::Concrete(crate::runtime_abi::ARGS)),
                            I32Eqz,
                            If(BlockType::Empty),
                            LocalGet(0),
                            RefCastNonNull(HeapType::Concrete(crate::runtime_abi::PACKED)),
                            StructGet {
                                struct_type_index: crate::runtime_abi::PACKED,
                                field_index: 0,
                            },
                            RefTestNonNull(HeapType::Concrete(
                                crate::runtime_abi::PACKED_STORAGE + kind,
                            )),
                            I32Eqz,
                            If(BlockType::Empty),
                        ],
                    );
                    aot::boundary_error_message(
                        body,
                        locals.value,
                        "WIT composite list returned a primitive array of another element type",
                    );
                    emit(body, &[End, Return, End]);
                }
                array_length(body, 0, locals);
                begin_loop(body, locals);
                dynamic_get(body, 0, locals.index, locals.wide);
                body.instruction(&Call(function(base, *element, VALIDATE)));
                end_loop(body, locals);
            }
        }
    }
}
