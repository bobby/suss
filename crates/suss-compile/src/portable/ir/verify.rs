use super::*;

/// Check graph integrity, unique definitions, dominance, edge arities and types.
/// Calls have ordered operands, verified closure/capture shape and known arities.
/// General exception/effect/suspension and tail-position analysis remain incomplete.
pub fn verify(function: &Function) -> Result<(), Diagnostic> {
    verify_with_entry(function, &[])
}
pub(super) fn verify_with_entry(function: &Function, entry: &[Type]) -> Result<(), Diagnostic> {
    let mut remaining = super::super::DEFAULT_OPERATION_FUEL;
    verify_function(function, entry, &mut |work| {
        remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
            span: function.span.clone(),
            message: "IR verification fuel exhausted".into(),
        })?;
        Ok(())
    })
}
/// Verify using the caller's cumulative computation budget. No source nesting
/// limit is imposed; recursive closure checks grow the native stack as needed.
pub fn verify_metered(
    function: &Function,
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    verify_function(function, &[], meter)
}
pub(super) fn verification_work(
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
    amount: usize,
    span: &Range<usize>,
) -> Result<(), Diagnostic> {
    meter(u64::try_from(amount).unwrap_or(u64::MAX)).map_err(|mut error| {
        error.span = span.clone();
        error
    })
}
pub(super) fn verify_function(
    function: &Function,
    entry_types: &[Type],
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
        verify_function_inner(function, entry_types, meter)
    })
}
pub(super) fn verify_function_inner(
    function: &Function,
    entry_types: &[Type],
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let fail = |message: &str| Diagnostic {
        span: function.span.clone(),
        message: message.into(),
    };
    let n = function.blocks.len();
    verification_work(meter, 1, &function.span)?;
    if n == 0 || function.blocks[0].parameters.len() != entry_types.len() {
        return Err(fail("IR entry parameter shape mismatch"));
    }
    verification_work(meter, entry_types.len(), &function.span)?;
    for (id, expected) in function.blocks[0].parameters.iter().zip(entry_types) {
        if !function
            .values
            .get(id.0)
            .is_some_and(|value| value.ty == *expected)
        {
            return Err(fail("IR entry parameter type mismatch"));
        }
    }
    verification_work(meter, function.values.len(), &function.span)?;
    verification_work(meter, n.saturating_mul(2), &function.span)?;
    let mut definitions = vec![None; function.values.len()];
    let mut predecessors = vec![Vec::new(); n];
    let mut successors = vec![Vec::new(); n];
    for (block_id, block) in function.blocks.iter().enumerate() {
        verification_work(meter, 1, &function.span)?;
        for (position, value) in block
            .parameters
            .iter()
            .chain(block.instructions.iter().map(|inst| &inst.result))
            .enumerate()
        {
            verification_work(meter, 1, &function.span)?;
            let Some(definition) = definitions.get_mut(value.0) else {
                return Err(fail("IR definition is out of range"));
            };
            if definition.replace((block_id, position)).is_some() {
                return Err(fail("IR value is defined twice"));
            }
        }
        let targets = match &block.terminator {
            Terminator::Return(_) | Terminator::Throw(_) => Vec::new(),
            Terminator::Jump { target, .. } => vec![*target],
            Terminator::Branch {
                consequent,
                alternative,
                ..
            } => vec![*consequent, *alternative],
        };
        for target in targets {
            verification_work(meter, 1, &function.span)?;
            if target >= n {
                return Err(fail("IR edge is out of range"));
            }
            predecessors[target].push(block_id);
            successors[block_id].push(target);
        }
    }
    verification_work(meter, definitions.len(), &function.span)?;
    if definitions.iter().any(Option::is_none) {
        return Err(fail("IR value has no definition"));
    }
    let mut reachable = HashSet::new();
    let mut work = vec![0];
    while let Some(id) = work.pop() {
        verification_work(meter, 1, &function.span)?;
        if reachable.insert(id) {
            verification_work(meter, successors[id].len(), &function.span)?;
            work.extend(&successors[id]);
        }
    }
    if reachable.len() != n {
        return Err(fail("IR contains unreachable blocks"));
    }
    // Dense block IDs permit word-wise intersections. Charge actual word work
    // rather than repeatedly allocating/hashing one entry per possible dominator.
    let words = n.div_ceil(64);
    verification_work(meter, n.saturating_mul(words), &function.span)?;
    let mut dominators = vec![vec![u64::MAX; words]; n];
    dominators[0].fill(0);
    dominators[0][0] = 1;
    loop {
        let mut changed = false;
        for block in 1..n {
            verification_work(meter, words, &function.span)?;
            let mut next = vec![u64::MAX; words];
            for pred in &predecessors[block] {
                verification_work(meter, words, &function.span)?;
                for (word, parent) in next.iter_mut().zip(&dominators[*pred]) {
                    *word &= parent;
                }
            }
            next[block / 64] |= 1 << (block % 64);
            verification_work(meter, words, &function.span)?;
            if next != dominators[block] {
                dominators[block] = next;
                changed = true;
            }
        }
        if !changed { break; }
    }
    let ty = |value: ValueId| {
        function
            .values
            .get(value.0)
            .map(|value| value.ty)
            .ok_or_else(|| fail("IR operand is out of range"))
    };
    let check_use = |value: ValueId, block: usize, position: usize| -> Result<(), Diagnostic> {
        let Some(Some((owner, definition_position))) = definitions.get(value.0) else {
            return Err(fail("IR operand has no definition"));
        };
        if dominators[block][owner / 64] & (1 << (owner % 64)) == 0
            || (*owner == block && *definition_position >= position)
        {
            return Err(fail("IR definition does not dominate its use"));
        }
        Ok(())
    };
    for (block_id, block) in function.blocks.iter().enumerate() {
        for (index, inst) in block.instructions.iter().enumerate() {
            verification_work(meter, 1, &inst.span)?;
            for value in operands(&inst.operation) {
                verification_work(meter, 1, &inst.span)?;
                check_use(*value, block_id, block.parameters.len() + index)?;
            }
            let result_ty = ty(inst.result)?;
            match &inst.operation {
                Operation::RegionPush { handler, cleanup, end, dynamic } => {
                    if result_ty != Type::Bool || dynamic.len() > 1
                        || handler.iter().chain(cleanup.iter()).chain(std::iter::once(end)).any(|id| *id >= n || !function.blocks[*id].parameters.is_empty()) {
                        return Err(fail("IR resumable region shape mismatch"));
                    }
                }
                Operation::RegionExit { .. } | Operation::RegionValue => {
                    if result_ty != Type::Value { return Err(fail("IR region outcome must be dynamic Value")); }
                }
                Operation::AsyncDynamicEnter { roots, globals, operands } => {
                    if result_ty != Type::Value || operands.len() != globals.len() * 2 {
                        return Err(fail("IR async dynamic entry shape mismatch"));
                    }
                    for value in &operands[..globals.len()] {
                        if ty(*value)? != if *roots { Type::Nil } else { Type::Value } {
                            return Err(fail("IR async dynamic snapshot kind mismatch"));
                        }
                    }
                }
                Operation::DynamicScope { roots, globals, operands } => {
                    if globals.len() > i32::MAX as usize / 3
                        || operands.len() != globals.len() * 2 + 1
                        || result_ty != Type::Value
                        || ty(*operands
                            .last()
                            .ok_or_else(|| fail("IR dynamic scope missing body"))?)?
                            != Type::Closure(0)
                    {
                        return Err(fail("IR dynamic scope shape mismatch"));
                    }
                    for value in &operands[..globals.len()] {
                        // Root leases capture the actual roots on entry; these
                        // unused slots must be explicit nil placeholders.
                        let expected = if *roots { Type::Nil } else { Type::Value };
                        if ty(*value)? != expected {
                            return Err(fail(if *roots { "IR root lease placeholder must be Nil" } else { "IR dynamic snapshot must be Value" }));
                        }
                    }
                }
                Operation::Try { regions } => {
                    if result_ty != Type::Value
                        || ty(regions[0])? != Type::Closure(0)
                        || !matches!(ty(regions[1])?, Type::Nil | Type::Closure(1))
                        || !matches!(ty(regions[2])?, Type::Nil | Type::Closure(0))
                    {
                        return Err(fail("IR handler region shape mismatch"));
                    }
                }
                Operation::Literal(value) if result_ty != value.ty() => {
                    return Err(fail("IR literal result type mismatch"));
                }
                Operation::GlobalRead(_) | Operation::GlobalCell(_) if result_ty != Type::Value => {
                    return Err(fail("IR global reads require dynamic Value type"));
                }
                Operation::GlobalBound(_) if result_ty != Type::Bool => {
                    return Err(fail("IR bound checks require Bool result"));
                }
                Operation::GlobalWrite { .. } if result_ty != Type::Value => {
                    return Err(fail("IR global writes require dynamic Value result"));
                }
                Operation::MakeClosure { body, captures } => {
                    if body.variadic { return Err(fail("IR fixed closure cannot have variadic entry")); }
                    if body.display_name.as_ref().is_some_and(|name| name.len() > i32::MAX as usize)
                        || body.arity > i32::MAX as usize
                        || body.capture_types.len() != captures.len()
                        || result_ty != Type::Closure(body.arity)
                    {
                        return Err(fail("IR closure shape mismatch"));
                    }
                    // A capture a once fn clears is held as a Value (#660).
                    for (value, expected) in captures.iter().zip(&body.capture_types) {
                        if !expected.accepts(ty(*value)?) {
                            return Err(fail("IR capture type mismatch"));
                        }
                    }
                    let expected = body
                        .capture_types
                        .len()
                        .checked_add(body.arity)
                        .ok_or_else(|| fail("IR closure entry count overflow"))?;
                    if body.primitive.as_ref().is_some_and(|signature| signature.parameters.len() != body.arity) {
                        return Err(fail("IR primitive entry arity mismatch"));
                    }
                    if !body
                        .function
                        .blocks
                        .first()
                        .is_some_and(|block| block.parameters.len() == expected)
                    {
                        return Err(fail("IR closure entry shape mismatch"));
                    }
                    verification_work(meter, expected, &inst.span)?;
                    let mut entry = body.capture_types.clone();
                    entry.extend(std::iter::repeat_n(Type::Value, body.arity));
                    verify_function(&body.function, &entry, meter)?;
                }
                Operation::MakeFuture { body, captures } => {
                    if result_ty != Type::Value || body.capture_types.len() != captures.len()
                        || !body.continuation.function.blocks.first().is_some_and(|block| block.parameters.len() == captures.len()) {
                        return Err(fail("IR future capture shape mismatch"));
                    }
                    for (value, expected) in captures.iter().zip(&body.capture_types) {
                        if ty(*value)? != *expected { return Err(fail("IR future capture type mismatch")); }
                    }
                    verify_function(&body.continuation.function, &body.capture_types, meter)?;
                    r#async::verify_metered(&body.continuation, meter)?;
                }
                Operation::MakeGeneralClosure { body, captures } => {
                    if body.display_name.as_ref().is_some_and(|name| name.len() > i32::MAX as usize) || body.methods.is_empty()
                        || body.capture_types.len() != captures.len()
                        || result_ty != Type::Value
                    {
                        return Err(fail("IR general closure shape mismatch"));
                    }
                    // A capture a once fn clears is held as a Value (#660).
                    for (value, expected) in captures.iter().zip(&body.capture_types) {
                        if !expected.accepts(ty(*value)?) {
                            return Err(fail("IR capture type mismatch"));
                        }
                    }
                    verification_work(meter, body.capture_types.len().saturating_add(body.methods.len()), &inst.span)?;
                    let mut environment = body.capture_types.clone();
                    if body.self_capture {
                        environment.push(Type::Value);
                    }
                    let mut arities = HashSet::new();
                    let variadic: Vec<_> = body.methods.iter().filter(|method| method.variadic).collect();
                    if variadic.len() > 1 || body.rest_class.is_some() != (variadic.len() == 1) || variadic.first().is_some_and(|method| method.arity == 0 || body.methods.iter().any(|fixed| !fixed.variadic && fixed.arity > method.arity - 1)) {
                        return Err(fail("IR variadic closure shape mismatch"));
                    }
                    for method in &body.methods {
                        verification_work(meter, environment.len().saturating_add(1), &inst.span)?;
                        if method.arity > i32::MAX as usize
                            || method.capture_types != environment
                            || !arities.insert((method.arity, method.variadic))
                        {
                            return Err(fail("IR general closure method shape mismatch"));
                        }
                        let expected = environment
                            .len()
                            .checked_add(method.arity)
                            .ok_or_else(|| fail("IR closure entry count overflow"))?;
                        if method.primitive.as_ref().is_some_and(|signature| signature.parameters.len() != method.arity) {
                            return Err(fail("IR primitive entry arity mismatch"));
                        }
                        if !method
                            .function
                            .blocks
                            .first()
                            .is_some_and(|block| block.parameters.len() == expected)
                        {
                            return Err(fail("IR closure entry shape mismatch"));
                        }
                        verification_work(meter, expected, &inst.span)?;
                        let mut entry = environment.clone();
                        entry.extend(std::iter::repeat_n(Type::Value, method.arity));
                        verify_function(&method.function, &entry, meter)?;
                    }
                }
                Operation::Call { operands, primitive } => {
                    if operands.is_empty() || result_ty != Type::Value {
                        return Err(fail("IR call requires callee and dynamic result"));
                    }
                    if let Some(shape) = primitive {
                        let mut previous = None;
                        for method in &shape.0 {
                            verification_work(meter, method.signature.parameters.len().saturating_add(1), &inst.span)?;
                            let key = (method.signature.parameters.len(), method.variadic);
                            if method.variadic { return Err(fail("IR primitive calls require fixed adapter signatures")); }
                            if previous.is_some_and(|last| last >= key) {
                                return Err(fail("IR primitive call methods must have unique canonical arities"));
                            }
                            previous = Some(key);
                        }
                    }
                }
                Operation::Await { .. } => {
                    if result_ty != Type::Value {
                        return Err(fail("IR await result must be dynamic Value"));
                    }
                }
                Operation::NilTest(_) => {
                    if result_ty != Type::Bool {
                        return Err(fail("IR nil-test result must be Boolean"));
                    }
                }
                Operation::ClearCapture { .. } => {
                    if result_ty != Type::Nil {
                        return Err(fail("IR capture clear result must be nil"));
                    }
                }
                Operation::Bitwise {
                    operation,
                    arguments,
                } => {
                    if arguments.len() != operation.arity() || result_ty != operation.result() {
                        return Err(fail("Invalid bitwise IR shape"));
                    }
                }
                Operation::Comparison { arguments, .. } => {
                    if arguments.len() != 2 || result_ty != Type::Bool {
                        return Err(fail("Invalid comparison IR shape"));
                    }
                }
                Operation::Array {
                    operation,
                    arguments,
                } => {
                    if !operation.valid(arguments.len()) || result_ty != Type::Value {
                        return Err(fail("Invalid array IR shape"));
                    }
                }
                Operation::Nominal {
                    operation,
                    arguments,
                } => {
                    let types = arguments
                        .iter()
                        .map(|argument| ty(*argument))
                        .collect::<Result<Vec<_>, _>>()?;
                    if !operation.valid(&types) || result_ty != operation.result() {
                        return Err(fail("Invalid nominal IR shape"));
                    }
                }
                Operation::Arithmetic {
                    operator,
                    arguments,
                    coercing,
                    primitive_overload,
                } => {
                    if *primitive_overload && (!matches!(operator, Arithmetic::Divide | Arithmetic::Subtract) || *coercing) {
                        return Err(fail("IR source numeric overload mismatch"));
                    }
                    let arity = match operator {
                        Arithmetic::Negate => 1..=1,
                        // Unary + and * check a non-Number operand.
                        Arithmetic::Add | Arithmetic::Multiply if !coercing => 1..=2,
                        _ => 2..=2,
                    };
                    if !arity.contains(&arguments.len()) {
                        return Err(fail("IR intrinsic arity mismatch"));
                    }
                    let operand_types = arguments
                        .iter()
                        .map(|arg| ty(*arg))
                        .collect::<Result<Vec<_>, _>>()?;
                    if arithmetic_type(*operator, &operand_types, *coercing) != Some(result_ty) {
                        return Err(fail("IR arithmetic operand/result type mismatch"));
                    }
                }
                _ => {}
            }
        }
        verification_work(meter, 1, &function.span)?;
        let position = block.parameters.len() + block.instructions.len();
        match &block.terminator {
            Terminator::Return(value) | Terminator::Throw(value) => {
                check_use(*value, block_id, position)?
            }
            Terminator::Jump { target, arguments } => {
                let parameters = &function.blocks[*target].parameters;
                if parameters.len() != arguments.len() {
                    return Err(fail("IR edge arity mismatch"));
                }
                verification_work(meter, arguments.len(), &function.span)?;
                for (value, param) in arguments.iter().zip(parameters) {
                    check_use(*value, block_id, position)?;
                    if !ty(*param)?.accepts(ty(*value)?) {
                        return Err(fail("IR edge type mismatch"));
                    }
                }
            }
            Terminator::Branch {
                condition,
                consequent,
                alternative,
            } => {
                check_use(*condition, block_id, position)?;
                if !function.blocks[*consequent].parameters.is_empty()
                    || !function.blocks[*alternative].parameters.is_empty()
                {
                    return Err(fail("IR branch cannot omit edge arguments"));
                }
            }
        }
    }
    Ok(())
}
