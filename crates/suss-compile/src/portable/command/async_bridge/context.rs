//! Canonical task contexts and their waitable sets.
use super::*;

/// Canonical task-context registry using the pinned runtime's public slot 0.
/// Waitable ownership stays in rooted guest data; next-key is shared by every
/// exported driver, so distinct exports cannot reuse an invocation key.
/// Instantiate before the import bridge. Driver registers (key,set) at entry and
/// retires key only after all operation acknowledgments and set teardown.
pub fn context_module() -> Vec<u8> {
    use Instruction::*;
    let mut types = runtime_abi::prelude();
    types.ty().struct_(
        [FieldType {
            element_type: StorageType::Val(ValType::I32),
            mutable: false,
        }; 2],
    );
    types.ty().function([], [ValType::I32]);
    types.ty().function([ValType::I32; 2], []);
    types.ty().function([ValType::I32], []);
    let mut imports = ImportSection::new();
    imports.import(
        "suss.canonical",
        "context",
        EntityType::Function(runtime_abi::TYPE_COUNT + 1),
    );
    let mut functions = FunctionSection::new();
    functions
        .function(runtime_abi::TYPE_COUNT + 2)
        .function(runtime_abi::TYPE_COUNT + 1)
        .function(runtime_abi::TYPE_COUNT + 3)
        .function(runtime_abi::TYPE_COUNT + 1);
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([I32Const(CAPACITY), ArrayNewDefault(runtime_abi::ARGS)]),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(i32::MAX),
    );
    let mut code = CodeSection::new();
    let registry = |body: &mut Vec<Instruction<'static>>| {
        body.extend([
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
        ])
    };
    let mut body = vec![
        LocalGet(0),
        I32Const(0),
        I32Eq,
        If(BlockType::Empty),
        Unreachable,
        End,
        I32Const(-1),
        LocalSet(3),
        I32Const(0),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ];
    registry(&mut body);
    body.extend([
        LocalGet(2),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(4),
        RefIsNull,
        If(BlockType::Empty),
        LocalGet(2),
        LocalSet(3),
        Else,
    ]);
    context_field(&mut body, 4, 0);
    body.extend([
        LocalGet(0),
        I32Eq,
        If(BlockType::Empty),
        Unreachable,
        End,
        End,
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
        LocalGet(3),
        I32Const(-1),
        I32Eq,
        If(BlockType::Empty),
        Unreachable,
        End,
    ]);
    registry(&mut body);
    body.extend([
        LocalGet(3),
        LocalGet(0),
        LocalGet(1),
        StructNew(RECORD),
        ArraySet(runtime_abi::ARGS),
        End,
    ]);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let mut body = vec![
        Call(0),
        LocalSet(1),
        I32Const(0),
        LocalSet(0),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(0),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ];
    registry(&mut body);
    body.extend([
        LocalGet(0),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(2),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    context_field(&mut body, 2, 0);
    body.extend([LocalGet(1), I32Eq, If(BlockType::Empty)]);
    context_field(&mut body, 2, 1);
    body.extend([
        Return,
        End,
        End,
        LocalGet(0),
        I32Const(1),
        I32Add,
        LocalSet(0),
        Br(0),
        End,
        End,
        Unreachable,
        End,
    ]);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let mut body = vec![
        I32Const(0),
        LocalSet(1),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(1),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ];
    registry(&mut body);
    body.extend([
        LocalGet(1),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(2),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    context_field(&mut body, 2, 0);
    body.extend([LocalGet(0), I32Eq, If(BlockType::Empty)]);
    registry(&mut body);
    body.extend([
        LocalGet(1),
        RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }),
        ArraySet(runtime_abi::ARGS),
        Return,
        End,
        End,
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalSet(1),
        Br(0),
        End,
        End,
        Unreachable,
        End,
    ]);
    emit(&mut code, [(1, ValType::I32), (1, VALUE)], body);
    emit(
        &mut code,
        [],
        vec![
            GlobalGet(1),
            I32Const(1),
            I32Add,
            GlobalSet(1),
            GlobalGet(1),
            I32Eqz,
            If(BlockType::Empty),
            Unreachable,
            End,
            GlobalGet(1),
            End,
        ],
    );
    let mut exports = ExportSection::new();
    exports
        .export("register", ExportKind::Func, 1)
        .export("waitable-set", ExportKind::Func, 2)
        .export("retire", ExportKind::Func, 3)
        .export("next-key", ExportKind::Func, 4);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&globals)
        .section(&exports)
        .section(&code);
    module.finish()
}

fn context_field(body: &mut Vec<Instruction<'static>>, local: u32, index: i32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(RECORD)),
        Instruction::StructGet {
            struct_type_index: RECORD,
            field_index: index as u32,
        },
    ]);
}
