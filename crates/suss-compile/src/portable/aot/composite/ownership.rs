//! Gather validated arguments and retire unclaimed handles before freeing buffers.
use super::*;

/// A borrowed handle participates in argument validation but never moves.
/// A context copies on forward, yet an unlifted result still owns a reference.
#[derive(Clone, Copy)]
enum Walk {
    Arguments,
    Owned,
    ResultCleanup,
}

impl Registry<'_> {
    pub fn contains_owned(&self, id: usize) -> bool {
        self.needs_walk(id, Walk::Owned)
    }

    pub fn needs_result_cleanup(&self, id: usize) -> bool {
        self.needs_walk(id, Walk::ResultCleanup)
    }

    fn needs_walk(&self, id: usize, walk: Walk) -> bool {
        match &self.nodes[id].shape {
            Shape::Resource { owned, .. } => *owned || matches!(walk, Walk::Arguments),
            Shape::ErrorContext => matches!(walk, Walk::ResultCleanup),
            Shape::Reader { .. } => true,
            Shape::Product { fields, .. } => fields
                .iter()
                .any(|(_, _, child)| self.needs_walk(*child, walk)),
            Shape::Variant { cases, .. } => cases
                .iter()
                .any(|(_, child)| child.is_some_and(|child| self.needs_walk(child, walk))),
            Shape::List { element, .. } => self.needs_walk(*element, walk),
            Shape::Scalar(_) | Shape::String => false,
        }
    }

    /// Walk validated, projected trees before allocating transfer memory. The
    /// private queue spans all arguments, including nested resource leaves.
    pub fn emit_resource_arguments(
        &self,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        ty: u32,
        base: u32,
        reserve: u32,
        resource: &aot::resources::Codec<'_>,
    ) {
        use Instruction::*;

        for (id, node) in self.nodes.iter().enumerate() {
            functions.function(ty);
            let locals = Locals::new(2);
            let mut body = Function::new(Locals::declarations());
            if self.needs_walk(id, Walk::Arguments) {
                match &node.shape {
                    Shape::Resource { id, owned } => {
                        resource.gather(&mut body, *id, *owned, reserve)
                    }
                    Shape::Reader { id, .. } => resource.gather(&mut body, *id, true, reserve),
                    Shape::Product { fields, .. } => {
                        for (index, (_, _, child)) in fields.iter().enumerate() {
                            get(&mut body, 0, index as u32);
                            emit(
                                &mut body,
                                &[LocalGet(1), Call(base + *child as u32), LocalSet(1)],
                            );
                        }
                    }
                    Shape::Variant { cases, .. } => {
                        tree_tag(&mut body, &locals);
                        for (index, (_, child)) in cases.iter().enumerate() {
                            emit(
                                &mut body,
                                &[
                                    LocalGet(locals.integer),
                                    I32Const(index as i32),
                                    I32Eq,
                                    If(BlockType::Empty),
                                ],
                            );
                            if let Some(child) = child {
                                get(&mut body, 0, 1);
                                emit(
                                    &mut body,
                                    &[LocalGet(1), Call(base + *child as u32), LocalSet(1)],
                                );
                            }
                            body.instruction(&End);
                        }
                    }
                    Shape::List { element, .. } => {
                        array_length(&mut body, 0, &locals);
                        begin_loop(&mut body, &locals);
                        dynamic_get(&mut body, 0, locals.index, locals.wide);
                        emit(
                            &mut body,
                            &[LocalGet(1), Call(base + *element as u32), LocalSet(1)],
                        );
                        end_loop(&mut body, &locals);
                    }
                    _ => unreachable!(),
                }
            }
            emit(&mut body, &[LocalGet(1), End]);
            code.function(&body);
        }
    }

    /// Canonical ownership retirement for results that never became source
    /// values. Buffer FREE stays independent: copied owners belong to their
    /// opaque carriers, while unlifted owners must be dropped before FREE.
    pub fn emit_result_cleanup(
        &self,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        ty: u32,
        base: u32,
        resource: Option<&aot::resources::Codec<'_>>,
        discard_context: Option<u32>,
    ) {
        use Instruction::*;
        for (id, node) in self.nodes.iter().enumerate() {
            functions.function(ty);
            let locals = Locals::new(1);
            let mut body = Function::new(Locals::declarations());
            if self.needs_result_cleanup(id) {
                match &node.shape {
                    Shape::Resource { id, owned: true } | Shape::Reader { id, .. } => resource
                        .expect("canonical owner cleanup codec")
                        .discard_owned(&mut body, *id),
                    Shape::ErrorContext => {
                        // Unsent arguments still refer to the caller's local
                        // context. Only an actual result owns a fresh reference.
                        if let Some(drop) = discard_context {
                            emit(&mut body, &[LocalGet(0), load(Scalar::U32), Call(drop)]);
                        }
                    }
                    Shape::Product { fields, .. } => {
                        for (_, offset, child) in fields {
                            if self.needs_result_cleanup(*child) {
                                address(&mut body, 0, *offset);
                                body.instruction(&Call(base + *child as u32));
                            }
                        }
                    }
                    Shape::Variant {
                        tag,
                        payload,
                        cases,
                    } => {
                        emit(
                            &mut body,
                            &[
                                LocalGet(0),
                                load(tag_scalar(*tag)),
                                LocalSet(locals.integer),
                            ],
                        );
                        for (index, (_, child)) in cases.iter().enumerate() {
                            emit(
                                &mut body,
                                &[
                                    LocalGet(locals.integer),
                                    I32Const(index as i32),
                                    I32Eq,
                                    If(BlockType::Empty),
                                ],
                            );
                            if let Some(child) =
                                child.filter(|child| self.needs_result_cleanup(*child))
                            {
                                address(&mut body, 0, *payload);
                                body.instruction(&Call(base + child as u32));
                            }
                            body.instruction(&Return).instruction(&End);
                        }
                        fail(&mut body, &locals, &node.name);
                    }
                    Shape::List {
                        element, stride, ..
                    } => {
                        load_list(&mut body, 0, &locals);
                        begin_loop(&mut body, &locals);
                        element_address(&mut body, &locals, *stride);
                        body.instruction(&Call(base + *element as u32));
                        end_loop(&mut body, &locals);
                    }
                    _ => unreachable!("result cleanup shape"),
                }
            }
            body.instruction(&End);
            code.function(&body);
        }
    }

    /// Retire fresh opaque carriers held by an unclaimed imported result.
    /// Input is the existing recursively projected private value tree.
    pub fn emit_source_visit(
        &self,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        ty: u32,
        base: u32,
        owner: Option<u32>,
        context: Option<u32>,
    ) {
        use Instruction::*;
        for (id, node) in self.nodes.iter().enumerate() {
            functions.function(ty);
            let locals = Locals::new(1);
            let mut body = Function::new(Locals::declarations());
            if self.needs_result_cleanup(id) {
                match &node.shape {
                    Shape::Resource { owned: true, .. } | Shape::Reader { .. } => {
                        if let Some(action) = owner {
                            emit(&mut body, &[LocalGet(0), Call(action)]);
                        }
                    }
                    Shape::ErrorContext => emit(
                        &mut body,
                        &[LocalGet(0), Call(context.expect("context action"))],
                    ),
                    Shape::Product { fields, .. } => {
                        for (index, (_, _, child)) in fields.iter().enumerate() {
                            if self.needs_result_cleanup(*child) {
                                get(&mut body, 0, index as u32);
                                body.instruction(&Call(base + *child as u32));
                            }
                        }
                    }
                    Shape::Variant { cases, .. } => {
                        tree_tag(&mut body, &locals);
                        for (index, (_, child)) in cases.iter().enumerate() {
                            emit(
                                &mut body,
                                &[
                                    LocalGet(locals.integer),
                                    I32Const(index as i32),
                                    I32Eq,
                                    If(BlockType::Empty),
                                ],
                            );
                            if let Some(child) =
                                child.filter(|child| self.needs_result_cleanup(*child))
                            {
                                get(&mut body, 0, 1);
                                body.instruction(&Call(base + child as u32));
                            }
                            body.instruction(&End);
                        }
                    }
                    Shape::List { element, .. } => {
                        array_length(&mut body, 0, &locals);
                        begin_loop(&mut body, &locals);
                        dynamic_get(&mut body, 0, locals.index, locals.wide);
                        body.instruction(&Call(base + *element as u32));
                        end_loop(&mut body, &locals);
                    }
                    _ => unreachable!("result cleanup shape"),
                }
            }
            body.instruction(&End);
            code.function(&body);
        }
    }
}
