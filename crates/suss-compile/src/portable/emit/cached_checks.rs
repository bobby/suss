//! Sites that remember what they last admitted or tested (#801): the callee
//! check before a call's arguments, and `instance?`.
use super::*;

use Instruction::*;

/// The values that are a protocol method lookup's result, or nil, on every
/// path to them: the callees of protocol method calls. A block parameter
/// qualifies when every jump to its block passes such a value.
pub(super) fn method_callees(function: &IrFunction) -> std::collections::HashSet<ir::ValueId> {
    let mut found = std::collections::HashSet::new();
    let mut nil = std::collections::HashSet::new();
    for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
        match &inst.operation {
            Operation::Nominal { operation: Nominal::MethodGet | Nominal::NativeMethodGet, .. } => { found.insert(inst.result); }
            Operation::Literal(Literal::Nil) => { nil.insert(inst.result); }
            _ => {}
        }
    }
    if found.is_empty() { return found; }
    // Each parameter's incoming values. The entry block's have none.
    let mut incoming = std::collections::HashMap::<ir::ValueId, Vec<ir::ValueId>>::new();
    for block in &function.blocks {
        if let Terminator::Jump { target, arguments } = &block.terminator {
            for (parameter, argument) in function.blocks[*target].parameters.iter().zip(arguments) {
                incoming.entry(*parameter).or_default().push(*argument);
            }
        }
    }
    // Assume every joined value qualifies, then drop those a path refutes.
    found.extend(incoming.keys().copied());
    loop {
        let refuted = incoming.iter()
            .filter(|(parameter, values)| found.contains(*parameter)
                && values.iter().any(|value| !found.contains(value) && !nil.contains(value)))
            .map(|(parameter, _)| *parameter)
            .collect::<Vec<_>>();
        if refuted.is_empty() { return found; }
        for parameter in refuted { found.remove(&parameter); }
    }
}

impl FunctionPlan<'_> {
    pub(super) fn callee_check(&self, function: &mut Function, inst: &ir::Instruction, callee: ir::ValueId) {
        let Self { context, ir, offset, .. } = *self;
        let Context { links, literals, callee_sites, wide_call_sites, sentinels, .. } = *context;
        let index = |name: &str| context.index(name);
        let operand = callee.0 as u32;
        let callee = operand + offset;
        // A JVM checkcast permits nil, and an unbound Var supplies
        // a callable marker. Both fail at invocation, after arguments.
        // A wrong arity also fails there, so check only IFn membership.
        //
        // What is callable stays callable, so a check passes any
        // callee its call's site holds (#801): the site kept it
        // after an earlier check passed it. A var's linked
        // definition is known by its final closure type. Anything
        // else, and so every rejection, takes the full test.
        let message: Vec<_> = "Not callable".encode_utf16().collect();
        function.instruction(&LocalGet(callee));
        if self.linked.contains_key(&operand) {
            function.instruction(&RefTestNonNull(HeapType::Concrete(links.link_type)));
        } else if let Some(&site) = callee_sites.get(&(ir as *const IrFunction as usize, inst.result.0 as u32)) {
            function.instruction(&GlobalGet(site)).instruction(&RefEq);
            if wide_call_sites.contains(&site) {
                for way in 1..PROTOCOL_SITE_WAYS {
                    function.instruction(&LocalGet(callee)).instruction(&GlobalGet(site + 2 * way)).instruction(&RefEq)
                        .instruction(&I32Or);
                }
            }
        } else {
            function.instruction(&Drop).instruction(&I32Const(0));
        }
        function
            .instruction(&I32Eqz)
            .instruction(&If(BlockType::Empty))
            .instruction(&LocalGet(callee))
            .instruction(&RefTestNullable(HeapType::Concrete(runtime_abi::CLOSURE)))
            .instruction(&If(BlockType::Empty))
            .instruction(&Else)
            .instruction(&LocalGet(callee))
            .instruction(&runtime_abi::sentinel_in(runtime_abi::UNDEFINED, sentinels))
            .instruction(&RefEq)
            .instruction(&LocalGet(callee))
            .instruction(&Call(index("callable-marker-test")))
            .instruction(&I32Or)
            .instruction(&I32Eqz)
            .instruction(&If(BlockType::Empty))
            .instruction(&GlobalGet(context.not_callable_global.expect("collected error descriptor")))
            .instruction(&GlobalGet(literals[&message]))
            .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
            .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
            .instruction(&I32Const(0)).instruction(&RefI31)
            .instruction(&StructNew(runtime_abi::LANGUAGE_ERROR))
            .instruction(&Call(index("throw-value"))).instruction(&Unreachable).instruction(&End)
            .instruction(&End)
            .instruction(&End)
            .instruction(&LocalGet(callee));
    }

    pub(super) fn instance_site(&self, function: &mut Function, inst: &ir::Instruction, class: ir::ValueId, value: ir::ValueId) {
        let Self { context, ir, offset, .. } = *self;
        let site = context.instance_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
        let index = |name: &str| context.index(name);
        // The site keeps the last source class it tested against
        // and that class's descriptor (#801), as construction
        // sites do. A constructor's descriptor never changes, and
        // only an object or error carries one, so for that class a
        // small integer is answered inline, an object with that
        // descriptor is an instance, and any other value takes the
        // runtime's descriptor test, which also knows the classes
        // that admit other descriptors: Exception and Throwable
        // admit an ExceptionInfo. For an object that answer depends
        // only on the two descriptors, so the site also keeps the
        // last descriptor the runtime refused for its class and
        // answers that one inline. nil is no class, and a
        // numeric class or a rejected operand is never stored:
        // those take the complete test, which decides and throws
        // as before.
        let (class, value) = (class.0 as u32 + offset, value.0 as u32 + offset);
        function
            .instruction(&LocalGet(class))
            .instruction(&GlobalGet(site))
            .instruction(&RefEq)
            .instruction(&LocalGet(class))
            .instruction(&RefIsNull)
            .instruction(&I32Eqz)
            .instruction(&I32And)
            .instruction(&If(BlockType::Result(ValType::I32)))
            .instruction(&LocalGet(value))
            .instruction(&RefTestNonNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 }))
            .instruction(&If(BlockType::Result(ValType::I32)))
            .instruction(&I32Const(0))
            .instruction(&Else)
            .instruction(&LocalGet(value))
            .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::OBJECT)))
            .instruction(&If(BlockType::Result(ValType::I32)));
        let descriptor = |function: &mut Function| {
            function
                .instruction(&LocalGet(value))
                .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::OBJECT)))
                .instruction(&StructGet { struct_type_index: runtime_abi::OBJECT, field_index: 0 });
        };
        descriptor(function);
        function
            .instruction(&GlobalGet(site + 1))
            .instruction(&RefEq)
            .instruction(&If(BlockType::Result(ValType::I32)))
            .instruction(&I32Const(1))
            .instruction(&Else);
        descriptor(function);
        function
            .instruction(&GlobalGet(site + 2))
            .instruction(&RefEq)
            .instruction(&If(BlockType::Result(ValType::I32)))
            .instruction(&I32Const(0))
            .instruction(&Else)
            .instruction(&GlobalGet(site + 1))
            .instruction(&LocalGet(value))
            .instruction(&Call(index("object-instance")))
            .instruction(&If(BlockType::Result(ValType::I32)))
            .instruction(&I32Const(1))
            .instruction(&Else);
        descriptor(function);
        function
            .instruction(&GlobalSet(site + 2))
            .instruction(&I32Const(0))
            .instruction(&End)
            .instruction(&End)
            .instruction(&End)
            .instruction(&Else)
            .instruction(&GlobalGet(site + 1))
            .instruction(&LocalGet(value))
            .instruction(&Call(index("object-instance")))
            .instruction(&End)
            .instruction(&End)
            .instruction(&Else)
            .instruction(&LocalGet(class))
            .instruction(&LocalGet(value))
            .instruction(&Call(index("instance-site-test")))
            .instruction(&LocalGet(class))
            .instruction(&Call(index("numeric-class-index")))
            .instruction(&I32Const(0))
            .instruction(&I32LtS)
            .instruction(&If(BlockType::Empty))
            .instruction(&LocalGet(class))
            .instruction(&Call(index("constructor-descriptor")))
            .instruction(&GlobalSet(site + 1))
            .instruction(&RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }))
            .instruction(&GlobalSet(site + 2))
            .instruction(&LocalGet(class))
            .instruction(&GlobalSet(site))
            .instruction(&End)
            .instruction(&End);
    }
}
