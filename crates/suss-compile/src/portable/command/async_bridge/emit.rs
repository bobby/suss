//! Journal slot access, checkpointing and bounded scans.
use super::*;

pub(super) fn scalar(resolve: &Resolve, mut ty: Type) -> Result<Type, Diagnostic> {
    for _ in 0..64 {
        match ty {
            Type::Id(id) => match resolve.types[id].kind {
                wit_parser::TypeDefKind::Type(next) => ty = next,
                _ => return Err(diagnostic("Async scalar bridge requires a scalar type")),
            },
            _ => return Ok(ty),
        }
    }
    Err(diagnostic("Cyclic scalar alias in async bridge"))
}
pub(super) fn emit<const N: usize>(
    code: &mut CodeSection,
    locals: [(u32, ValType); N],
    body: Vec<Instruction<'static>>,
) {
    let mut f = Function::new(locals);
    for i in body {
        f.instruction(&i);
    }
    code.function(&f);
}
pub(super) fn root(body: &mut Vec<Instruction<'static>>) {
    body.extend([
        Instruction::GlobalGet(ROOTS),
        Instruction::RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
    ]);
}
/// The u32 that `read` loads, without side effects, as a long: an i31 when
/// it fits, otherwise a boxed long.
pub(super) fn u32_long(read: &[Instruction<'static>]) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut code = read.to_vec();
    code.extend([I32Const(1 << 30), I32LtU, If(BlockType::Result(VALUE))]);
    code.extend_from_slice(read);
    code.extend([RefI31, Else]);
    code.extend_from_slice(read);
    code.extend([I64ExtendI32U, StructNew(runtime_abi::LONG), End]);
    code
}
pub(super) fn field(body: &mut Vec<Instruction<'static>>, local: u32, index: i32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(RECORD)),
        Instruction::StructGet {
            struct_type_index: RECORD,
            field_index: index as u32,
        },
    ]);
}
pub(super) fn field_set(
    body: &mut Vec<Instruction<'static>>,
    local: u32,
    index: i32,
    value: &[Instruction<'static>],
) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(RECORD)),
    ]);
    body.extend_from_slice(value);
    body.push(Instruction::StructSet {
        struct_type_index: RECORD,
        field_index: index as u32,
    });
}
pub(super) fn fail(body: &mut Vec<Instruction<'static>>) {
    // thrown language-exception payload is a general Value.
    body.extend([
        runtime_abi::sentinel_value(runtime_abi::NIL),
        Instruction::Throw(0),
    ]);
}
pub(super) fn mem() -> MemArg {
    MemArg {
        offset: 0,
        align: 2,
        memory_index: 0,
    }
}

pub(super) fn scan_prefix() -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut body = vec![
        I32Const(0),
        LocalSet(1),
        I32Const(0),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(1),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ];
    root(&mut body);
    body.extend([
        LocalGet(1),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(3),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    body
}
pub(super) fn scan_suffix(body: &mut Vec<Instruction<'static>>) {
    use Instruction::*;
    body.extend([
        End,
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalSet(1),
        Br(0),
        End,
        End,
        LocalGet(2),
        End,
    ]);
}
pub(super) fn progress_call(
    body: &mut Vec<Instruction<'static>>,
    record: u32,
    index: u32,
    value: i32,
    action: &[Instruction<'static>],
) {
    use Instruction::*;
    // Keep a validated record reference on the operand stack across the action.
    body.extend([LocalGet(record), RefCastNonNull(HeapType::Concrete(RECORD))]);
    body.extend_from_slice(action);
    body.extend([
        I32Const(value),
        StructSet {
            struct_type_index: RECORD,
            field_index: index,
        },
    ]);
}
