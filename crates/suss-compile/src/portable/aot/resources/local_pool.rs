//! Explicit roots and source destructors for locally defined WIT resources.
//! Instantiated before resource declarations; imports only the shared Runtime.
use super::*;

/// The free list stores only i31 links. Active entries root [type, state, drop].
/// Remove these roots before invoking user cleanup, including on language errors.
pub(in crate::portable::aot) fn module(ordinals: &[u32]) -> Vec<u8> {
    use Instruction::*;
    let mut types = runtime_abi::prelude();
    let mut imports = ImportSection::new();
    let invoke = next_type(&types);
    types.ty().function([VALUE; 2], [VALUE]);
    imports.import("suss.runtime", "invoke", EntityType::Function(invoke));
    let entry = next_type(&types);
    types.ty().function([ValType::I32; 2], [VALUE]);
    let add = next_type(&types);
    types
        .ty()
        .function([ValType::I32, VALUE, VALUE], [ValType::I32]);
    let drop = next_type(&types);
    types.ty().function([ValType::I32; 2], []);
    let destructor = next_type(&types);
    types.ty().function([ValType::I32], []);
    let mut functions = FunctionSection::new();
    for ty in [entry, add, entry, drop] {
        functions.function(ty);
    }
    for _ in ordinals {
        functions.function(destructor);
    }
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: true,
            shared: false,
        },
        &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
    );
    for initial in [-1, 0, 0] {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(initial),
        );
    }
    let mut public = ExportSection::new();
    for (name, index) in [("add", 2), ("get", 3), ("drop", 4)] {
        public.export(name, ExportKind::Func, index);
    }
    public.export("suss.resource.backing.live", ExportKind::Global, 3);
    public.export("suss.resource.backing.slots", ExportKind::Global, 2);
    for (local, ordinal) in ordinals.iter().enumerate() {
        public.export(
            &format!("destructor.{ordinal}"),
            ExportKind::Func,
            5 + local as u32,
        );
    }
    let mut code = CodeSection::new();
    // entry(type, rep): validate internal nominal identity and active slot.
    let mut f = Function::new([(1, VALUE)]);
    emit(
        &mut f,
        &[
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            LocalGet(1),
            ArrayGet(runtime_abi::ARGS),
            LocalTee(2),
            RefTestNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Eqz,
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(0),
            ArrayGet(runtime_abi::ARGS),
            RefCastNonNull(HeapType::I31),
            I31GetU,
            LocalGet(0),
            I32Ne,
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(2),
            End,
        ],
    );
    code.function(&f);
    // add(type, state, destructor): reuse a free slot or grow bounded GC storage.
    let mut f = Function::new([(2, ValType::I32), (1, VALUE)]);
    emit(
        &mut f,
        &[
            GlobalGet(0),
            RefIsNull,
            If(BlockType::Empty),
            I32Const(16),
            ArrayNewDefault(runtime_abi::ARGS),
            GlobalSet(0),
            End,
            GlobalGet(1),
            I32Const(-1),
            I32Ne,
            If(BlockType::Empty),
            GlobalGet(1),
            LocalSet(3),
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            LocalGet(3),
            ArrayGet(runtime_abi::ARGS),
            RefCastNonNull(HeapType::I31),
            I31GetS,
            GlobalSet(1),
            Else,
            GlobalGet(2),
            LocalSet(3),
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            ArrayLen,
            LocalTee(4),
            LocalGet(3),
            I32Eq,
            If(BlockType::Empty),
            // i31 free-list links and doubling must not overflow.
            LocalGet(4),
            I32Const(1 << 29),
            I32GeU,
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(4),
            I32Const(2),
            I32Mul,
            ArrayNewDefault(runtime_abi::ARGS),
            LocalSet(5),
            LocalGet(5),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(0),
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(0),
            LocalGet(4),
            ArrayCopy {
                array_type_index_dst: runtime_abi::ARGS,
                array_type_index_src: runtime_abi::ARGS,
            },
            LocalGet(5),
            GlobalSet(0),
            End,
            GlobalGet(2),
            I32Const(1),
            I32Add,
            GlobalSet(2),
            End,
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            LocalGet(3),
            LocalGet(0),
            RefI31,
            LocalGet(1),
            LocalGet(2),
            ArrayNewFixed {
                array_type_index: runtime_abi::ARGS,
                array_size: 3,
            },
            ArraySet(runtime_abi::ARGS),
            GlobalGet(3),
            I32Const(1),
            I32Add,
            GlobalSet(3),
            LocalGet(3),
            End,
        ],
    );
    code.function(&f);
    let mut f = Function::new([]);
    emit(
        &mut f,
        &[
            LocalGet(0),
            LocalGet(1),
            Call(1),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(1),
            ArrayGet(runtime_abi::ARGS),
            End,
        ],
    );
    code.function(&f);
    let mut f = Function::new([(1, VALUE)]);
    emit(
        &mut f,
        &[
            LocalGet(0),
            LocalGet(1),
            Call(1),
            LocalSet(2),
            GlobalGet(0),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            LocalGet(1),
            GlobalGet(1),
            RefI31,
            ArraySet(runtime_abi::ARGS),
            LocalGet(1),
            GlobalSet(1),
            GlobalGet(3),
            I32Const(1),
            I32Sub,
            GlobalSet(3),
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(2),
            ArrayGet(runtime_abi::ARGS),
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
            I32Const(1),
            ArrayGet(runtime_abi::ARGS),
            ArrayNewFixed {
                array_type_index: runtime_abi::ARGS,
                array_size: 1,
            },
            Call(0),
            Drop,
            End,
        ],
    );
    code.function(&f);
    for ordinal in ordinals {
        let mut f = Function::new([]);
        emit(
            &mut f,
            &[I32Const(*ordinal as i32), LocalGet(0), Call(4), End],
        );
        code.function(&f);
    }
    let mut module = Module::new();
    module
        .section(&runtime_abi::Manifest::default().section())
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&globals)
        .section(&public)
        .section(&code);
    module.finish()
}
