//! Private canonical wake signals for source-only suspension. No host import or
//! public WIT future is introduced. Settlement only signals: continuations still
//! run on a later driver callback. A bounded broadcast also handles a completion
//! returned directly as the root, without a source await registration.
use super::{emit, emit_with_locals};
use crate::runtime_abi;
use wasm_encoder::*;
const ROW: u32 = runtime_abi::TYPE_COUNT;
const VALUE: ValType = ValType::Ref(RefType::EQREF);
const CAPACITY: i32 = 64;
fn rows(body: &mut Vec<Instruction<'static>>) {
    body.extend([
        Instruction::GlobalGet(0),
        Instruction::RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)),
    ]);
}
fn field(body: &mut Vec<Instruction<'static>>, local: u32, field: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ROW)),
        Instruction::StructGet {
            struct_type_index: ROW,
            field_index: field,
        },
    ]);
}
fn clear(body: &mut Vec<Instruction<'static>>, slot: u32) {
    use Instruction::*;
    rows(body);
    body.extend([
        LocalGet(slot),
        RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }),
        ArraySet(runtime_abi::ARGS),
        GlobalGet(1),
        I32Const(1),
        I32Sub,
        GlobalSet(1),
    ]);
}
// Fixed-size scan. `row` and `slot` are caller locals; break(1) exits the scan.
fn scan(body: &mut Vec<Instruction<'static>>, slot: u32, row: u32) {
    use Instruction::*;
    body.extend([
        I32Const(0),
        LocalSet(slot),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(slot),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ]);
    rows(body);
    body.extend([
        LocalGet(slot),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(row),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
}
fn scan_end(body: &mut Vec<Instruction<'static>>, slot: u32) {
    use Instruction::*;
    body.extend([
        End,
        LocalGet(slot),
        I32Const(1),
        I32Add,
        LocalSet(slot),
        Br(0),
        End,
        End,
    ]);
}
pub(super) fn module() -> Vec<u8> {
    use Instruction::*;
    let mut types = runtime_abi::prelude();
    // key, reader, writer, written. Rows are rooted until both ends retire.
    types.ty().struct_((0..4).map(|_| FieldType {
        element_type: StorageType::Val(ValType::I32),
        mutable: true,
    }));
    let mut next_type = ROW + 1;
    let mut imports = ImportSection::new();
    let mut n = 0;
    let mut add = |module: &str, name: &str, params: Vec<ValType>, results: Vec<ValType>| {
        let ty = next_type;
        next_type += 1;
        types.ty().function(params, results);
        imports.import(module, name, EntityType::Function(ty));
        let index = n;
        n += 1;
        index
    };
    let new = add("suss.canonical", "wake-new", vec![], vec![ValType::I64]);
    let read = add(
        "suss.canonical",
        "wake-read",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let write = add(
        "suss.canonical",
        "wake-write",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let cancel = add(
        "suss.canonical",
        "wake-cancel-read",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let drop_read = add(
        "suss.canonical",
        "wake-drop-readable",
        vec![ValType::I32],
        vec![],
    );
    let drop_write = add(
        "suss.canonical",
        "wake-drop-writable",
        vec![ValType::I32],
        vec![],
    );
    let join = add("suss.canonical", "join", vec![ValType::I32; 2], vec![]);
    let install = add(
        "suss.runtime",
        "async-wake-install",
        vec![ValType::FUNCREF],
        vec![],
    );
    drop(add);
    let arm = n;
    let notify = n + 1;
    let event = n + 2;
    let retire = n + 3;
    let init = n + 4;
    let stats = n + 5;
    let mut functions = FunctionSection::new();
    for (params, results) in [
        (vec![ValType::I32; 2], vec![]),
        (vec![], vec![]),
        (vec![ValType::I32; 4], vec![ValType::I32]),
        (vec![ValType::I32], vec![]),
        (vec![], vec![]),
        (vec![], vec![ValType::I32]),
    ] {
        types.ty().function(params, results);
        functions.function(next_type);
        next_type += 1;
    }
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
        &ConstExpr::i32_const(0),
    );
    let mut code = CodeSection::new();
    // arm(key,set). Existing signals remain armed until their event is consumed.
    // key0,set1; slot2,free3,reader4,writer5,row6,pair7.
    let mut body = vec![I32Const(-1), LocalSet(3)];
    scan(&mut body, 2, 6);
    field(&mut body, 6, 0);
    body.extend([
        LocalGet(0),
        I32Eq,
        If(BlockType::Empty),
        Return,
        End,
        Else,
        LocalGet(2),
        LocalSet(3),
    ]);
    scan_end(&mut body, 2);
    body.extend([
        LocalGet(3),
        I32Const(-1),
        I32Eq,
        If(BlockType::Empty),
        Unreachable,
        End,
        Call(new),
        LocalTee(7),
        I32WrapI64,
        LocalSet(4),
        LocalGet(7),
        I64Const(32),
        I64ShrU,
        I32WrapI64,
        LocalSet(5),
    ]);
    rows(&mut body);
    body.extend([
        LocalGet(3),
        LocalGet(0),
        LocalGet(4),
        LocalGet(5),
        I32Const(0),
        StructNew(ROW),
        ArraySet(runtime_abi::ARGS),
        GlobalGet(1),
        I32Const(1),
        I32Add,
        GlobalSet(1),
        LocalGet(4),
        I32Const(0),
        Call(read),
        I32Const(-1),
        I32Ne,
        If(BlockType::Empty),
        Unreachable,
        End,
        LocalGet(4),
        LocalGet(1),
        Call(join),
        End,
    ]);
    emit_with_locals(
        &mut code,
        [(4, ValType::I32), (1, VALUE), (1, ValType::I64)],
        body,
    );
    // Notify all armed invocations once. No source evaluation or nested pump.
    let mut body = vec![GlobalGet(1), I32Eqz, If(BlockType::Empty), Return, End];
    scan(&mut body, 0, 1);
    field(&mut body, 1, 3);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    field(&mut body, 1, 2);
    body.extend([
        I32Const(0),
        Call(write),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        Unreachable,
        End,
        LocalGet(1),
        RefCastNonNull(HeapType::Concrete(ROW)),
        I32Const(1),
        StructSet {
            struct_type_index: ROW,
            field_index: 3,
        },
        End,
    ]);
    scan_end(&mut body, 0);
    body.push(End);
    emit_with_locals(&mut code, [(1, ValType::I32), (1, VALUE)], body);
    // event(key,event,handle,status) recognizes only this invocation's reader.
    let mut body = vec![
        LocalGet(1),
        I32Const(4),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ];
    scan(&mut body, 4, 5);
    field(&mut body, 5, 0);
    body.extend([LocalGet(0), I32Eq]);
    field(&mut body, 5, 1);
    body.extend([LocalGet(2), I32Eq, I32And, If(BlockType::Empty)]);
    field(&mut body, 5, 3);
    body.extend([
        I32Eqz,
        LocalGet(3),
        I32Or,
        If(BlockType::Empty),
        Unreachable,
        End,
    ]);
    field(&mut body, 5, 1);
    body.push(Call(drop_read));
    field(&mut body, 5, 2);
    body.push(Call(drop_write));
    clear(&mut body, 4);
    body.extend([I32Const(1), Return, End]);
    scan_end(&mut body, 4);
    body.extend([I32Const(0), End]);
    emit_with_locals(&mut code, [(1, ValType::I32), (1, VALUE)], body);
    // Retire before dropping the invocation waitable set. Synchronous cancel
    // consumes the completed unit read; no guest payload buffers exist.
    let mut body = vec![];
    scan(&mut body, 1, 2);
    field(&mut body, 2, 0);
    body.extend([LocalGet(0), I32Eq, If(BlockType::Empty)]);
    // A future writer owes a value even when its wake was never needed. Finish
    // this private unit transfer while its read is still pending; no source
    // continuation is evaluated and no guest payload buffer exists.
    field(&mut body, 2, 3);
    body.extend([I32Eqz, If(BlockType::Empty)]);
    field(&mut body, 2, 2);
    body.extend([
        I32Const(0),
        Call(write),
        I32Eqz,
        I32Eqz,
        If(BlockType::Empty),
        Unreachable,
        End,
        End,
    ]);
    // Synchronous cancellation is forbidden for a joined waitable, including
    // an already completed read. Detach before consuming/cancelling its event.
    field(&mut body, 2, 1);
    body.extend([I32Const(0), Call(join)]);
    field(&mut body, 2, 1);
    body.extend([
        Call(cancel),
        I32Const(-1),
        I32Eq,
        If(BlockType::Empty),
        Unreachable,
        End,
    ]);
    field(&mut body, 2, 1);
    body.push(Call(drop_read));
    field(&mut body, 2, 2);
    body.push(Call(drop_write));
    clear(&mut body, 1);
    body.extend([Return, End]);
    scan_end(&mut body, 1);
    body.push(End);
    emit_with_locals(&mut code, [(1, ValType::I32), (1, VALUE)], body);
    emit(&mut code, vec![RefFunc(notify), Call(install), End]);
    emit(&mut code, vec![GlobalGet(1), End]);
    let mut exports = ExportSection::new();
    for (name, index) in [
        ("arm", arm),
        ("complete-event", event),
        ("retire", retire),
        ("suss.async.wake-stats", stats),
    ] {
        exports.export(name, ExportKind::Func, index);
    }
    let mut elements = ElementSection::new();
    elements.declared(Elements::Functions(std::borrow::Cow::Owned(vec![notify])));
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&globals)
        .section(&exports)
        .section(&StartSection {
            function_index: init,
        })
        .section(&elements)
        .section(&code);
    module.finish()
}
