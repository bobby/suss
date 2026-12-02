//! Source construction/state access for selected local resource definitions.
use super::*;

pub(in crate::portable::aot) struct Wiring {
    pub add: u32,
    pub get: u32,
    /// (nominal ordinal, resource.new, resource.rep)
    pub calls: Vec<(u32, u32, u32)>,
}
pub(super) fn wire(
    types: &mut TypeSection,
    imports: &mut ImportSection,
    first: u32,
    plan: &Plan,
) -> Option<Wiring> {
    let locals = plan.local_ordinals();
    if locals.is_empty() {
        return None;
    }
    let mut add = |module: &str, name: &str, params: Vec<ValType>, results: Vec<ValType>| {
        let ty = next_type(types);
        types.ty().function(params, results);
        imports.import(module, name, EntityType::Function(ty));
    };
    add(
        "suss.resource.backing",
        "add",
        vec![ValType::I32, VALUE, VALUE],
        vec![ValType::I32],
    );
    add(
        "suss.resource.backing",
        "get",
        vec![ValType::I32; 2],
        vec![VALUE],
    );
    let mut calls = Vec::new();
    for (index, ordinal) in locals.into_iter().enumerate() {
        add(
            "suss.host",
            &new_name(ordinal),
            vec![ValType::I32],
            vec![ValType::I32],
        );
        add(
            "suss.host",
            &rep_name(ordinal),
            vec![ValType::I32],
            vec![ValType::I32],
        );
        calls.push((
            ordinal,
            first + 2 + 2 * index as u32,
            first + 3 + 2 * index as u32,
        ));
    }
    Some(Wiring {
        add: first,
        get: first + 1,
        calls,
    })
}
fn argument(body: &mut Function, index: i32) {
    use Instruction::*;
    super::emit(
        body,
        &[
            LocalGet(1),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(index),
            ArrayGet(runtime_abi::ARGS),
        ],
    );
}
fn field(body: &mut Function, carrier: &Carrier, index: u32) {
    super::emit(
        body,
        &[
            Instruction::LocalGet(3),
            Instruction::RefCastNonNull(HeapType::Concrete(carrier.types.state)),
            Instruction::StructGet {
                struct_type_index: carrier.types.state,
                field_index: index,
            },
        ],
    );
}
pub(in crate::portable::aot) fn emit(
    functions: &mut FunctionSection,
    code: &mut CodeSection,
    carrier: &Carrier,
    plan: &Plan,
    wiring: &Wiring,
    resource_base: u32,
    drops: &[u32],
) {
    use Instruction::*;
    let mut noop = Function::new([]);
    noop.instruction(&End);
    functions.function(carrier.types.drop);
    code.function(&noop);
    // create(exact selected local resource path, state, destructor-function).
    let mut body = Function::new([(4, VALUE)]);
    for (index, local) in [(0, 2), (1, 3), (2, 4)] {
        argument(&mut body, index);
        body.instruction(&LocalSet(local));
    }
    super::emit(
        &mut body,
        &[
            LocalGet(2),
            RefTestNonNull(HeapType::Concrete(runtime_abi::STRING)),
        ],
    );
    carrier.require(
        &mut body,
        "Local WIT resource type requires its selected path string",
    );
    super::emit(
        &mut body,
        &[
            LocalGet(4),
            RefTestNonNull(HeapType::Concrete(runtime_abi::CLOSURE)),
        ],
    );
    carrier.require(
        &mut body,
        "Local WIT resource destructor must be a function",
    );
    for (ordinal, new, _) in &wiring.calls {
        let units = plan.resources[*ordinal as usize]
            .name
            .encode_utf16()
            .collect::<Vec<_>>();
        super::emit(
            &mut body,
            &[
                LocalGet(2),
                RefCastNonNull(HeapType::Concrete(runtime_abi::STRING)),
                ArrayLen,
                I32Const(units.len() as i32),
                I32Eq,
                If(BlockType::Empty),
                I32Const(1),
            ],
        );
        for (index, unit) in units.into_iter().enumerate() {
            super::emit(
                &mut body,
                &[
                    LocalGet(2),
                    RefCastNonNull(HeapType::Concrete(runtime_abi::STRING)),
                    I32Const(index as i32),
                    ArrayGetU(runtime_abi::STRING),
                    I32Const(unit as i32),
                    I32Eq,
                    I32And,
                ],
            );
        }
        super::emit(
            &mut body,
            &[
                If(BlockType::Empty),
                I32Const(*ordinal as i32),
                LocalGet(3),
                LocalGet(4),
                Call(wiring.add),
                Call(*new),
                I32Const(*ordinal as i32),
                RefFunc(drops[*ordinal as usize]),
                Call(resource_base),
                Return,
                End,
                End,
            ],
        );
    }
    carrier.fail(
        &mut body,
        "WIT resource path is not a selected local definition",
    );
    body.instruction(&End);
    functions.function(runtime_abi::INVOKE);
    code.function(&body);
    // state(handle): ownership and expired-borrow checks precede representation access.
    let mut body = Function::new([(4, VALUE), (1, ValType::I32)]);
    argument(&mut body, 0);
    super::emit(
        &mut body,
        &[
            I32Const(-1),
            I32Const(0),
            Call(carrier.check_function),
            LocalSet(3),
        ],
    );
    for (ordinal, _, rep) in &wiring.calls {
        field(&mut body, carrier, TYPE);
        super::emit(
            &mut body,
            &[I32Const(*ordinal as i32), I32Eq, If(BlockType::Empty)],
        );
        field(&mut body, carrier, HANDLE);
        body.instruction(&LocalSet(6));
        field(&mut body, carrier, OWNED);
        super::emit(
            &mut body,
            &[
                If(BlockType::Empty),
                LocalGet(6),
                Call(*rep),
                LocalSet(6),
                End,
                I32Const(*ordinal as i32),
                LocalGet(6),
                Call(wiring.get),
                Return,
                End,
            ],
        );
    }
    carrier.fail(
        &mut body,
        "WIT resource state belongs to an imported provider",
    );
    body.instruction(&End);
    functions.function(runtime_abi::INVOKE);
    code.function(&body);
}
