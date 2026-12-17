//! Lift canonical memory into Suss values and write validated trees to memory.
use super::*;

impl Registry<'_> {
    pub(super) fn copy(
        &self,
        body: &mut Function,
        id: usize,
        base: u32,
        root: u32,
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
                emit(
                    body,
                    &[LocalGet(0), I32Load(memory(0, 2)), Call(codec.make)],
                );
                return;
            }
            Shape::Reader { id, .. } => {
                let codec = resource.expect("installed canonical endpoint ownership carrier");
                codec.copy(body, *id, true);
                return;
            }
            Shape::Resource { id, owned } => {
                if let Some(codec) = resource {
                    codec.copy(body, *id, *owned);
                } else {
                    body.instruction(&Unreachable);
                }
                return;
            }

            Shape::Scalar(scalar) => {
                emit(body, &[LocalGet(0), load(*scalar)]);
                aot::lift_scalar(body, scalar, sentinels, locals.wide);
                if node.symbols.is_some() {
                    body.instruction(&LocalSet(locals.value));
                    schema_call(body, root, id, false, locals.value);
                }
                return;
            }
            Shape::String => {
                emit(
                    body,
                    &[
                        LocalGet(0),
                        I32Load(memory(0, 2)),
                        LocalSet(locals.pointer),
                        LocalGet(0),
                        I32Load(memory(4, 2)),
                        LocalSet(locals.length),
                    ],
                );
                aot::strings::copy_in(body, &locals.string(), &strings());
                body.instruction(&LocalGet(locals.value));
                return;
            }
            Shape::Product { fields, .. } => {
                emit(
                    body,
                    &[I32Const(fields.len() as i32), LocalSet(locals.length)],
                );
                allocate_array(body, locals.length, locals);
                for (index, (_, offset, child)) in fields.iter().enumerate() {
                    address(body, 0, *offset);
                    emit(
                        body,
                        &[Call(function(base, *child, COPY)), LocalSet(locals.value)],
                    );
                    set(body, locals.tree, index as u32, locals.value);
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
                        I32Const(2),
                        LocalSet(locals.length),
                    ],
                );
                allocate_array(body, locals.length, locals);
                emit(
                    body,
                    &[LocalGet(locals.integer), RefI31, LocalSet(locals.value)],
                );
                set(body, locals.tree, 0, locals.value);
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
                        address(body, 0, *payload);
                        body.instruction(&Call(function(base, *child, COPY)));
                    } else {
                        body.instruction(&crate::runtime_abi::sentinel_value(
                            crate::runtime_abi::NIL,
                        ));
                    }
                    body.instruction(&LocalSet(locals.value));
                    set(body, locals.tree, 1, locals.value);
                    schema_call(body, root, id, false, locals.tree);
                    body.instruction(&Return).instruction(&End);
                }
                fail(body, locals, &node.name);
                return;
            }
            Shape::List {
                element, stride, ..
            } => {
                load_list(body, 0, locals);
                allocate_array(body, locals.length, locals);
                begin_loop(body, locals);
                element_address(body, locals, *stride);
                emit(
                    body,
                    &[
                        Call(function(base, *element, COPY)),
                        LocalSet(locals.value),
                        LocalGet(locals.tree),
                        LocalGet(locals.index),
                        RefI31,
                        LocalGet(locals.value),
                        Call(ARRAY_SET),
                        Drop,
                    ],
                );
                end_loop(body, locals);
            }
        }
        schema_call(body, root, id, false, locals.tree);
    }

    pub(super) fn write(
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
                emit(
                    body,
                    &[
                        LocalGet(1),
                        LocalGet(0),
                        Call(codec.handle),
                        I32Store(memory(0, 2)),
                    ],
                );
            }
            Shape::Reader { id, .. } => {
                let codec = resource.expect("installed canonical endpoint ownership carrier");
                codec.write(body, *id, true);
                return;
            }
            Shape::Resource { id, owned } => {
                if let Some(codec) = resource {
                    codec.write(body, *id, *owned);
                } else {
                    body.instruction(&Unreachable);
                }
            }

            Shape::Scalar(scalar) => {
                emit(body, &[LocalGet(0), LocalSet(locals.value), LocalGet(1)]);
                aot::lower_scalar(
                    body,
                    *scalar,
                    locals.value,
                    locals.integer,
                    locals.wide,
                    &node.name,
                    sentinels,
                );
                body.instruction(&store(*scalar));
            }
            Shape::String => {
                emit(
                    body,
                    &[
                        LocalGet(0),
                        LocalSet(locals.value),
                        LocalGet(0),
                        Call(aot::HELPERS),
                        LocalSet(locals.length),
                    ],
                );
                aot::strings::copy_out(body, &locals.string(), &strings());
                emit(
                    body,
                    &[
                        LocalGet(1),
                        LocalGet(locals.pointer),
                        I32Store(memory(0, 2)),
                        LocalGet(1),
                        LocalGet(locals.length),
                        I32Store(memory(4, 2)),
                    ],
                );
            }
            Shape::Product { fields, .. } => {
                if let Some((scalar, kind)) =
                    node.fixed_element.and_then(|child| self.packed(child))
                {
                    let storage = crate::runtime_abi::PACKED_STORAGE + kind;
                    packed_data(body, 0);
                    emit(
                        body,
                        &[
                            RefTestNonNull(HeapType::Concrete(storage)),
                            If(BlockType::Empty),
                            LocalGet(1),
                            LocalSet(locals.data),
                            I32Const(fields.len() as i32),
                            LocalSet(locals.length),
                        ],
                    );
                    begin_loop(body, locals);
                    element_address(body, locals, self.nodes[node.fixed_element.unwrap()].size);
                    packed_data(body, 0);
                    emit(
                        body,
                        &[
                            RefCastNonNull(HeapType::Concrete(storage)),
                            LocalGet(locals.index),
                            if kind < 2 {
                                ArrayGetU(storage)
                            } else {
                                ArrayGet(storage)
                            },
                            store(scalar),
                        ],
                    );
                    end_loop(body, locals);
                    emit(body, &[Return, End]);
                }
                for (index, (_, offset, child)) in fields.iter().enumerate() {
                    get(body, 0, index as u32);
                    address(body, 1, *offset);
                    body.instruction(&Call(function(base, *child, WRITE)));
                }
            }
            Shape::Variant {
                tag,
                payload,
                cases,
            } => {
                tree_tag(body, locals);
                emit(
                    body,
                    &[
                        LocalGet(1),
                        LocalGet(locals.integer),
                        store(tag_scalar(*tag)),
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
                        get(body, 0, 1);
                        address(body, 1, *payload);
                        body.instruction(&Call(function(base, *child, WRITE)));
                    }
                    body.instruction(&Return).instruction(&End);
                }
                fail(body, locals, &node.name);
            }
            Shape::List {
                element, stride, ..
            } => {
                self.allocate_list(body, *element, *stride, locals);
                if let Some((scalar, kind)) = self.packed(*element) {
                    emit(
                        body,
                        &[
                            LocalGet(0),
                            RefCastNonNull(HeapType::Concrete(crate::runtime_abi::PACKED)),
                            StructGet {
                                struct_type_index: crate::runtime_abi::PACKED,
                                field_index: 0,
                            },
                            RefTestNonNull(HeapType::Concrete(
                                crate::runtime_abi::PACKED_STORAGE + kind,
                            )),
                            If(BlockType::Empty),
                        ],
                    );
                    let storage = crate::runtime_abi::PACKED_STORAGE + kind;
                    begin_loop(body, locals);
                    element_address(body, locals, *stride);
                    emit(
                        body,
                        &[
                            LocalGet(0),
                            RefCastNonNull(HeapType::Concrete(crate::runtime_abi::PACKED)),
                            StructGet {
                                struct_type_index: crate::runtime_abi::PACKED,
                                field_index: 0,
                            },
                            RefCastNonNull(HeapType::Concrete(storage)),
                            LocalGet(locals.index),
                            if kind < 2 {
                                ArrayGetU(storage)
                            } else {
                                ArrayGet(storage)
                            },
                            store(scalar),
                        ],
                    );
                    end_loop(body, locals);
                    emit(body, &[Return, End]);
                }
                begin_loop(body, locals);
                dynamic_get(body, 0, locals.index, locals.wide);
                element_address(body, locals, *stride);
                body.instruction(&Call(function(base, *element, WRITE)));
                end_loop(body, locals);
            }
        }
    }
}
