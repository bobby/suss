use super::*;

use Instruction::*;

impl FunctionPlan<'_> {
    pub(super) fn closures(&self, function: &mut Function, inst: &ir::Instruction, block: &ir::Block, data: &mut LiteralData) -> Result<(), Diagnostic> {
        let Self { context, ir, entry, locals, offset, scratch, callee, known, linked, resumable, .. } = *self;
        let Context { layout, links, call_sites, wide_call_sites, literals, .. } = *context;
        let fail = |message: &str| Diagnostic { span: ir.span.clone(), message: message.into() };
        let index = |name: &str| context.index(name);
        let sentinels = context.sentinels;
        match &inst.operation {
            Operation::Call { operands, .. } => {
                let tail = !resumable && !matches!(entry, Entry::Primitive(_)) && block.instructions.last().is_some_and(|last| std::ptr::eq(last, inst))
                    && returns_unchanged(ir, &block.terminator, inst.result);
                let arguments = &operands[1..];
                let callee_local = operands[0].0 as u32 + offset;
                let direct = known.get(&(operands[0].0 as u32)).filter(|_| arguments.len() <= runtime_abi::MAX_FIXED as usize);
                let link = linked.get(&(operands[0].0 as u32)).filter(|_| arguments.len() <= runtime_abi::MAX_FIXED as usize);
                if let Some(link) = link {
                    // The var's slot holds its latest linked definition's
                    // closure, a capture-free closure (final type, so the
                    // cast is inline). While that is still the definition
                    // this call was compiled against, it calls the entry
                    // statically; after a redefinition, through the new
                    // closure's code struct, as Clojure's direct-linked
                    // calls reach the newest compiled function.
                    // Any other value, as `set!` can leave, takes the
                    // out-of-line path.
                    let definition = crate::portable::hir::link_parts(*link).1;
                    let k = arguments.len() as u32;
                    function
                        .instruction(&Block(BlockType::Result(VALUE)))
                        .instruction(&Block(BlockType::Result(VALUE)))
                        .instruction(&LocalGet(callee_local))
                        .instruction(&BrOnCastFail {
                            relative_depth: 0,
                            from_ref_type: RefType::EQREF,
                            to_ref_type: RefType { nullable: false, heap_type: HeapType::Concrete(links.link_type) },
                        })
                        .instruction(&LocalTee(callee))
                        .instruction(&StructGet { struct_type_index: runtime_abi::CLOSURE, field_index: runtime_abi::CLOSURE_CODE })
                        .instruction(&GlobalGet(links.codes[&definition]))
                        .instruction(&RefEq)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&LocalGet(callee))
                        .instruction(&RefAsNonNull);
                    for value in arguments {
                        function.instruction(&LocalGet(value.0 as u32 + offset));
                    }
                    let entry = links.entries[&definition][arguments.len()];
                    function
                        .instruction(&if tail { ReturnCall(entry) } else { Call(entry) })
                        .instruction(&Else)
                        .instruction(&LocalGet(callee))
                        .instruction(&RefAsNonNull);
                    for value in arguments {
                        function.instruction(&LocalGet(value.0 as u32 + offset));
                    }
                    function
                        .instruction(&LocalGet(callee))
                        .instruction(&StructGet { struct_type_index: runtime_abi::CLOSURE, field_index: runtime_abi::CLOSURE_CODE })
                        .instruction(&StructGet { struct_type_index: runtime_abi::CODE, field_index: runtime_abi::CODE_ENTRY + k })
                        .instruction(&if tail { ReturnCallRef(runtime_abi::CALL + k) } else { CallRef(runtime_abi::CALL + k) })
                        .instruction(&End)
                        .instruction(&Br(1))
                        .instruction(&End);
                    for value in arguments {
                        function.instruction(&LocalGet(value.0 as u32 + offset));
                    }
                    let call = index(runtime_abi::CALL_EXPORTS[k as usize]);
                    function
                        .instruction(&if tail { ReturnCall(call) } else { Call(call) })
                        .instruction(&End)
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                } else if let Some(&(definition, own)) = direct {
                    let definition = &layout.definitions[definition];
                    if own {
                        function.instruction(&LocalGet(0));
                    } else {
                        function
                            .instruction(&LocalGet(callee_local))
                            .instruction(&RefCastNonNull(HeapType::Concrete(definition.structure)));
                    }
                    for value in arguments {
                        function.instruction(&LocalGet(value.0 as u32 + offset));
                    }
                    let entry = definition.entries[arguments.len()];
                    if tail {
                        function.instruction(&ReturnCall(entry));
                    } else {
                        function.instruction(&Call(entry)).instruction(&LocalSet(inst.result.0 as u32 + offset));
                    }
                } else if arguments.len() <= runtime_abi::MAX_FIXED as usize {
                    // ADR-0004: a closure calls its code struct's entry for
                    // this many arguments, which the site caches with
                    // its last callee (#378). Any other callee caches its
                    // entry from `call-entry-k`: a closure's, or the
                    // fallback that calls the runtime's `call-k`.
                    let k = arguments.len() as u32;
                    let site = call_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                    if wide_call_sites.contains(&site) {
                        // A protocol method's site: a miss keeps the newer
                        // callee as the older (#801).
                        let entry = BlockType::Result(ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::CALL + k) }));
                        function.instruction(&LocalGet(callee_local));
                        for value in arguments {
                            function.instruction(&LocalGet(value.0 as u32 + offset));
                        }
                        function
                            .instruction(&GlobalGet(site))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&RefEq)
                            .instruction(&If(entry))
                            .instruction(&GlobalGet(site + 1))
                            .instruction(&Else)
                            .instruction(&GlobalGet(site + 2))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&RefEq)
                            .instruction(&If(entry))
                            .instruction(&GlobalGet(site + 3))
                            .instruction(&Else)
                            .instruction(&GlobalGet(site))
                            .instruction(&GlobalSet(site + 2))
                            .instruction(&GlobalGet(site + 1))
                            .instruction(&GlobalSet(site + 3))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&Call(index(runtime_abi::CALL_ENTRY_EXPORTS[k as usize])))
                            .instruction(&GlobalSet(site + 1))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&GlobalSet(site))
                            .instruction(&GlobalGet(site + 1))
                            .instruction(&End)
                            .instruction(&End);
                    } else {
                        function
                            .instruction(&GlobalGet(site))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&RefEq)
                            .instruction(&I32Eqz)
                            .instruction(&If(BlockType::Empty))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&Call(index(runtime_abi::CALL_ENTRY_EXPORTS[k as usize])))
                            .instruction(&GlobalSet(site + 1))
                            .instruction(&LocalGet(callee_local))
                            .instruction(&GlobalSet(site))
                            .instruction(&End)
                            .instruction(&LocalGet(callee_local));
                        for value in arguments {
                            function.instruction(&LocalGet(value.0 as u32 + offset));
                        }
                        function.instruction(&GlobalGet(site + 1));
                    }
                    function
                        .instruction(&if tail { ReturnCallRef(runtime_abi::CALL + k) } else { CallRef(runtime_abi::CALL + k) })
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                } else {
                    function.instruction(&LocalGet(callee_local));
                    for value in arguments {
                        function.instruction(&LocalGet(value.0 as u32 + offset));
                    }
                    let size = u32::try_from(arguments.len())
                        .map_err(|_| fail("Too many call arguments"))?;
                    function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: size });
                    if tail {
                        function.instruction(&ReturnCall(index("call-spread")));
                    } else {
                        function.instruction(&Call(index("call-spread")))
                            .instruction(&LocalSet(inst.result.0 as u32 + offset));
                    }
                }
            }
            Operation::MakeClosure { body, captures } => {
                let definition = layout.single(body);
                if let Some(name) = &body.display_name {
                    emit_utf16_literal(function, data, literals, name, scratch, &ir.span)?;
                }
                emit_closure(function, definition, body.display_name.as_ref().map(|_| scratch), captures.iter().zip(&definition.capture_reprs).map(|(value, repr)| if *repr == unboxed::Repr::Boxed { value.0 as u32 + offset } else { locals.raw(*value) }));
                function.instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::MakeGeneralClosure { body, captures } => {
                let definition = layout.general(body);
                if let Some(name) = &body.display_name {
                    emit_utf16_literal(function, data, literals, name, scratch, &ir.span)?;
                }
                emit_closure(function, definition, body.display_name.as_ref().map(|_| scratch), captures.iter().zip(&definition.capture_reprs).map(|(value, repr)| if *repr == unboxed::Repr::Boxed { value.0 as u32 + offset } else { locals.raw(*value) }));
                function.instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            Operation::ClearCapture { index } => {
                let (Entry::Method(body) | Entry::Primitive(body)) = entry else {
                    return Err(fail("A capture clear outside a closure body"));
                };
                let definition = &layout.definitions[layout.body_definitions[body]];
                function
                    .instruction(&LocalGet(0))
                    .instruction(&RefCastNonNull(HeapType::Concrete(definition.structure)))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&StructSet {
                        struct_type_index: definition.structure,
                        field_index: runtime_abi::CLOSURE_FIELDS + *index as u32,
                    })
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&LocalSet(inst.result.0 as u32 + offset));
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
