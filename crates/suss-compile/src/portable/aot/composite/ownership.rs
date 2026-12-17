//! Gather validated arguments and retire unclaimed handles before freeing buffers.
use super::*;

impl Registry<'_> {
    pub fn contains_owned(&self, id: usize) -> bool {
        self.contains_resource(id, true)
    }

    fn contains_resource(&self, id: usize, owned_only: bool) -> bool {
        match &self.nodes[id].shape {
            Shape::Resource { owned, .. } => !owned_only || *owned,
            Shape::Product { fields, .. } => fields
                .iter()
                .any(|(_, _, child)| self.contains_resource(*child, owned_only)),
            Shape::Variant { cases, .. } => cases.iter().any(|(_, child)| {
                child.is_some_and(|child| self.contains_resource(child, owned_only))
            }),
            Shape::List { element, .. } => self.contains_resource(*element, owned_only),
            _ => false,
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
            if self.contains_resource(id, false) {
                match &node.shape {
                    Shape::Resource { id, owned } => {
                        resource.gather(&mut body, *id, *owned, reserve)
                    }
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
    pub fn emit_owned_cleanup(
        &self,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        ty: u32,
        base: u32,
        resource: &aot::resources::Codec<'_>,
    ) {
        use Instruction::*;
        for (id, node) in self.nodes.iter().enumerate() {
            functions.function(ty);
            let locals = Locals::new(1);
            let mut body = Function::new(Locals::declarations());
            if self.contains_owned(id) {
                match &node.shape {
                    Shape::Resource { id, owned: true } => resource.discard_owned(&mut body, *id),
                    Shape::Product { fields, .. } => {
                        for (_, offset, child) in fields {
                            if self.contains_owned(*child) {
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
                            if let Some(child) = child.filter(|child| self.contains_owned(*child)) {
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
                    _ => unreachable!("owned resource shape"),
                }
            }
            body.instruction(&End);
            code.function(&body);
        }
    }

    /// Retire fresh opaque carriers held by an unclaimed imported result.
    /// Input is the existing recursively projected private value tree.
    pub fn emit_source_owned_cleanup(
        &self,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        ty: u32,
        base: u32,
        close: u32,
    ) {
        use Instruction::*;
        for (id, node) in self.nodes.iter().enumerate() {
            functions.function(ty);
            let locals = Locals::new(1);
            let mut body = Function::new(Locals::declarations());
            if self.contains_owned(id) {
                match &node.shape {
                    Shape::Resource { owned: true, .. } => {
                        emit(&mut body, &[LocalGet(0), Call(close)]);
                    }
                    Shape::Product { fields, .. } => {
                        for (index, (_, _, child)) in fields.iter().enumerate() {
                            if self.contains_owned(*child) {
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
                            if let Some(child) = child.filter(|child| self.contains_owned(*child)) {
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
                    _ => unreachable!("owned resource shape"),
                }
            }
            body.instruction(&End);
            code.function(&body);
        }
    }
}
