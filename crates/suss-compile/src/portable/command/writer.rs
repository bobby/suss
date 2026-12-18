//! ABI glue for wasi:cli/stdout. Each call owns one stream and waits for
//! its completion. The writer and all printing policy live in Suss core.
use crate::{portable::resolve::Global, runtime_abi as abi};
use Instruction::*;
use std::borrow::Cow;
use wasm_encoder::*;

const VALUE: ValType = ValType::Ref(RefType::EQREF);
const WORD: ValType = ValType::I32;
// Canonical stream operations require fewer than 2^28 items per call.
// Send at most one memory page and advance by the actual count accepted.
const WRITE_LIMIT: i32 = 64 * 1024;
const MEM: MemArg = MemArg {
    offset: 0,
    align: 0,
    memory_index: 0,
};

fn emit(f: &mut Function, ops: &[Instruction<'_>]) {
    for op in ops {
        f.instruction(op);
    }
}

pub(super) fn module(cell: &Global) -> Vec<u8> {
    let mut types = abi::prelude();
    let mut imports = ImportSection::new();
    let mut imported = 0;
    let mut function = |module: &str, name: &str, args: &[ValType], results: &[ValType]| {
        let index = imported;
        imported += 1;
        types
            .ty()
            .function(args.iter().copied(), results.iter().copied());
        imports.import(module, name, EntityType::Function(abi::TYPE_COUNT + index));
        index
    };
    let set = function("suss.runtime", "binding-set", &[VALUE, VALUE], &[]);
    let closure = function(
        "suss.runtime",
        "closure-new",
        &[VALUE, abi::invoke_type(), WORD, WORD],
        &[VALUE],
    );
    let mut shim = |name, args: &[ValType], returns: &[ValType]| {
        function("suss.canonical", name, args, returns)
    };
    let realloc = shim("realloc", &[WORD; 4], &[WORD]);
    let release = shim("release", &[WORD; 2], &[]);
    let new_stream = shim("stdout-new", &[], &[ValType::I64]);
    let send = shim("stdout-send", &[WORD], &[WORD]);
    let write = shim("stdout-write", &[WORD; 3], &[WORD]);
    let close = shim("stdout-close", &[WORD], &[]);
    let read = shim("stdout-result", &[WORD; 2], &[WORD]);
    let drop_future = shim("stdout-drop", &[WORD], &[]);
    imports.import(
        "suss.memory",
        "memory",
        EntityType::Memory(MemoryType {
            minimum: 1,
            maximum: Some(65536),
            memory64: false,
            shared: false,
            page_size_log2: None,
        }),
    );
    for (module, name, ty) in [
        (
            cell.import_module(),
            cell.import_name(),
            abi::binding_cell_type(),
        ),
        (
            "suss.runtime",
            "sentinel-false".to_owned(),
            abi::sentinel_type(),
        ),
    ] {
        imports.import(
            module,
            &name,
            EntityType::Global(GlobalType {
                val_type: ty,
                mutable: false,
                shared: false,
            }),
        );
    }
    let sink = imported;
    let mut functions = FunctionSection::new();
    functions.function(abi::INVOKE);
    functions.function(abi::TYPE_COUNT + imported);
    types.ty().function([], []);
    let mut exports = ExportSection::new();
    exports.export("install", ExportKind::Func, sink + 1);

    // Parameters environment and arguments, then text, unit count, buffer,
    // allocation size, byte cursor, index, scalar, low surrogate, writer,
    // completion future, current offset, transfer result, success and pair.
    let mut f = Function::new([(1, VALUE), (12, WORD), (1, ValType::I64)]);
    emit(
        &mut f,
        &[
            LocalGet(1),
            I32Const(0),
            ArrayGet(abi::ARGS),
            LocalTee(2),
            RefTestNonNull(HeapType::Concrete(abi::STRING)),
            I32Eqz,
            If(BlockType::Empty),
            GlobalGet(1),
            Return,
            End,
            LocalGet(2),
            RefCastNonNull(HeapType::Concrete(abi::STRING)),
            ArrayLen,
            LocalTee(3),
            I32Eqz,
            If(BlockType::Empty),
            abi::sentinel_value(abi::NIL),
            Return,
            End,
            // Three bytes per UTF-16 unit suffice even for unpaired surrogates.
            LocalGet(3),
            I32Const(i32::MAX / 3),
            I32GtU,
            If(BlockType::Empty),
            GlobalGet(1),
            Return,
            End,
            I32Const(0),
            I32Const(0),
            I32Const(1),
            LocalGet(3),
            I32Const(3),
            I32Mul,
            LocalTee(5),
            Call(realloc),
            LocalTee(4),
            LocalSet(6),
        ],
    );
    encode_utf8(&mut f);
    emit(
        &mut f,
        &[
            Call(new_stream),
            LocalTee(15),
            I64Const(32),
            I64ShrU,
            I32WrapI64,
            LocalSet(10),
            LocalGet(15),
            I32WrapI64,
            Call(send),
            LocalSet(11),
            LocalGet(4),
            LocalSet(12),
            Block(BlockType::Empty),
            Loop(BlockType::Empty),
            LocalGet(10),
            LocalGet(12),
            LocalGet(6),
            LocalGet(12),
            I32Sub,
            LocalTee(13),
            I32Const(WRITE_LIMIT),
            I32GtU,
            If(BlockType::Result(WORD)),
            I32Const(WRITE_LIMIT),
            Else,
            LocalGet(13),
            End,
            Call(write),
            LocalTee(13),
            I32Const(15),
            I32And,
            BrIf(1),
            LocalGet(13),
            I32Eqz,
            BrIf(1),
            LocalGet(12),
            LocalGet(13),
            I32Const(4),
            I32ShrU,
            I32Add,
            LocalTee(12),
            LocalGet(6),
            I32LtU,
            BrIf(0),
            End,
            End,
            LocalGet(10),
            Call(close),
            // Reuse the drained buffer for result<_,error-code> (two bytes).
            LocalGet(11),
            LocalGet(4),
            Call(read),
            I32Eqz,
            LocalGet(12),
            LocalGet(6),
            I32Eq,
            I32And,
            LocalGet(4),
            I32Load8U(MEM),
            I32Eqz,
            I32And,
            LocalSet(14),
            LocalGet(11),
            Call(drop_future),
            LocalGet(4),
            LocalGet(5),
            Call(release),
            LocalGet(14),
            I32Eqz,
            If(BlockType::Empty),
            GlobalGet(1),
            Return,
            End,
            abi::sentinel_value(abi::NIL),
            End,
        ],
    );
    let mut install = Function::new([]);
    emit(
        &mut install,
        &[
            GlobalGet(0),
            abi::sentinel_value(abi::NIL),
            RefFunc(sink),
            I32Const(1),
            I32Const(1),
            Call(closure),
            Call(set),
            End,
        ],
    );
    let mut code = CodeSection::new();
    code.function(&f).function(&install);
    let mut elements = ElementSection::new();
    elements.declared(Elements::Functions(Cow::Borrowed(&[sink])));
    let mut module = Module::new();
    module
        .section(&abi::Manifest::default().section())
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&exports)
        .section(&elements)
        .section(&code);
    module.finish()
}

// Convert the runtime's packed UTF-16 string into the canonical u8 stream.
fn encode_utf8(f: &mut Function) {
    let unit = |f: &mut Function, local| {
        emit(
            f,
            &[
                LocalGet(2),
                RefCastNonNull(HeapType::Concrete(abi::STRING)),
                LocalGet(7),
                ArrayGetU(abi::STRING),
                LocalSet(local),
            ],
        )
    };
    let advance = [LocalGet(7), I32Const(1), I32Add, LocalSet(7)];
    emit(f, &[Loop(BlockType::Empty)]);
    unit(f, 8);
    emit(f, &advance);
    emit(
        f,
        &[
            LocalGet(8),
            I32Const(0xd800),
            I32Sub,
            I32Const(0x800),
            I32LtU,
            If(BlockType::Empty),
            LocalGet(8),
            I32Const(0xdc00),
            I32LtU,
            LocalGet(7),
            LocalGet(3),
            I32LtU,
            I32And,
            If(BlockType::Empty),
        ],
    );
    unit(f, 9);
    emit(
        f,
        &[
            LocalGet(9),
            I32Const(0xdc00),
            I32Sub,
            I32Const(1024),
            I32LtU,
            If(BlockType::Empty),
            LocalGet(8),
            I32Const(0xd800),
            I32Sub,
            I32Const(10),
            I32Shl,
            LocalGet(9),
            I32Add,
            I32Const(0x10000 - 0xdc00),
            I32Add,
            LocalSet(8),
        ],
    );
    emit(f, &advance);
    emit(
        f,
        &[
            Else,
            I32Const(0xfffd),
            LocalSet(8),
            End,
            Else,
            I32Const(0xfffd),
            LocalSet(8),
            End,
            End,
        ],
    );
    for (limit, width, prefix) in [
        (0x80, 1, 0),
        (0x800, 2, 0xc0),
        (0x10000, 3, 0xe0),
        (0x110000, 4, 0xf0),
    ] {
        emit(
            f,
            &[LocalGet(8), I32Const(limit), I32LtU, If(BlockType::Empty)],
        );
        for i in 0..width {
            emit(
                f,
                &[
                    LocalGet(6),
                    LocalGet(8),
                    I32Const(6 * (width - 1 - i)),
                    I32ShrU,
                ],
            );
            if i == 0 {
                emit(f, &[I32Const(prefix), I32Or]);
            } else {
                emit(f, &[I32Const(63), I32And, I32Const(128), I32Or]);
            }
            emit(
                f,
                &[
                    I32Store8(MEM),
                    LocalGet(6),
                    I32Const(1),
                    I32Add,
                    LocalSet(6),
                ],
            );
        }
        emit(f, &[Else]);
    }
    emit(
        f,
        &[
            Unreachable,
            End,
            End,
            End,
            End,
            LocalGet(7),
            LocalGet(3),
            I32LtU,
            BrIf(0),
            End,
        ],
    );
}
