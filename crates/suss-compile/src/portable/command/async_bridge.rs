//! Canonical async-import transport for compiled source closures.
//!
//! Assembly supplies the resolved canonical functions; this module neither polls
//! host Rust futures nor treats native Session completion as canonical transport.
//! A canonical task context identifies the invocation. Every operation owns a
//! rooted completion, a result allocation, a subtask and its waitable membership.
use super::diagnostic;
mod context;
mod emit;
mod receipt;
mod retire;
mod streams;
mod writer;
use crate::portable::aot::endpoints::Transfer;
use crate::{
    portable::{Diagnostic, resolve::Global},
    runtime_abi,
};
pub use context::context_module;
use emit::*;
use std::borrow::Cow;
use wasm_encoder::*;
use wit_parser::{
    FunctionKind, Resolve, Type,
    abi::{AbiVariant, WasmType},
};

const VALUE: ValType = ValType::Ref(RefType::EQREF);
const CAPACITY: i32 = 64;
// Private typed record: invocation, generation, completion, subtask, pointer,
// phase, joined, dropped, released, acknowledgment, packed initial receipt.
// Phase 0 is starting, 1 pending, 2 cancellation intent, 9 quarantined.
// Acknowledgment 0 means no receipt; -1 is canonical Blocked; 2/3/4 terminal.
const ROOTS: u32 = 1; // binding cell is imported global 0
const GENERATION: u32 = 2;
const RECORD: u32 = runtime_abi::TYPE_COUNT;

/// Generate the closure and event transport for one resolved u32 async import.
///
/// Canonical shim imports: `call(i32,i32)->i32`, `context()->i32`,
/// `join(i32,i32)`, `subtask-drop(i32)`, `cancel(i32)->i32`.
/// `suss.context::waitable-set()` is supplied by context_module().
/// Memory shim exports memory, cabi_realloc, release. Assembly owns waitable
/// sets and must use a nonzero, never-reused invocation key in context slot 0.
/// `invoke` joins a pending subtask to the set returned by `waitable-set()`.
/// `complete-event(event,handle,status)->i32` queues settlement only; assembly's
/// callback subsequently pumps source work and chooses WAIT/YIELD/EXIT.
/// `cancel-invocation(key)->i32` requests cancellation of owned operations;
/// `pending-invocation(key)->i32` counts outstanding acknowledgments. Assembly
/// must drain acknowledgments before dropping that invocation's waitable set.
/// `poll-invocation(key)->i32` propagates source completion cancellation;
/// `resume-invocation(key)->i32` resumes acknowledged settlement/teardown.
/// Both are bounded by CAPACITY; their return value is work performed, not a
/// count of outstanding operations. Use pending-invocation for drain decisions.
/// `quarantine-invocation(key)` prevents retry after an uncertain builtin trap.
/// Caller retains the original error. An initial call without a receipt cannot
/// be replayed; ownership must be quarantined and the old Store retired explicitly.
/// Fuel/epoch retry safety requires executed sweeps of these progress boundaries;
/// the journal alone is not that proof.
pub fn module(
    resolve: &Resolve,
    import: &wit_parser::Function,
    cell: &Global,
) -> Result<Vec<u8>, Diagnostic> {
    build(
        resolve,
        import,
        cell,
        false,
        "suss.async.ownership-stats",
        false,
        false,
        None,
    )
}

pub(crate) fn data_module(
    resolve: &Resolve,
    import: &wit_parser::Function,
    cell: &Global,
) -> Result<Vec<u8>, Diagnostic> {
    super::super::aot::async_data::check(resolve, import)?;
    build(
        resolve,
        import,
        cell,
        true,
        "suss.async.ownership-stats",
        false,
        false,
        None,
    )
}
pub(crate) fn data_module_with_observer(
    resolve: &Resolve,
    import: &wit_parser::Function,
    cell: &Global,
    observer: &str,
    validated: &super::super::aot::async_data::Plan<'_>,
) -> Result<Vec<u8>, Diagnostic> {
    // Selected-world codecs already validate nominal resource identities.
    // Rechecking with the ordinary-only registry would reject owned handles.
    build(
        resolve,
        import,
        cell,
        true,
        observer,
        validated.owned_import_result(),
        validated.borrowed_import_parameters(),
        validated.transfer,
    )
}
fn build(
    resolve: &Resolve,
    import: &wit_parser::Function,
    cell: &Global,
    data: bool,
    observer: &str,
    owned: bool,
    borrowed: bool,
    transfer: Option<Transfer>,
) -> Result<Vec<u8>, Diagnostic> {
    if !data
        && (import.kind != FunctionKind::AsyncFreestanding
            || import.params.len() != 1
            || scalar(resolve, import.params[0].ty)? != Type::U32
            || scalar(
                resolve,
                import
                    .result
                    .ok_or_else(|| diagnostic("Async scalar import requires a result"))?,
            )? != Type::U32)
    {
        return Err(diagnostic(
            "Async bridge currently requires resolved async func(u32) -> u32",
        ));
    }
    let abi = resolve.wasm_signature(AbiVariant::GuestImportAsync, import);
    if !data && (abi.params != [WasmType::I32, WasmType::Pointer] || abi.results != [WasmType::I32])
    {
        return Err(diagnostic(format!(
            "Unsupported resolved scalar async ABI: {abi:?}"
        )));
    }
    let writing = transfer.is_some_and(|op| op.writer);
    let mut types = runtime_abi::prelude();
    // TypeSection::len counts recursive groups, not their constituent types.
    types.ty().struct_(
        (0..11 + usize::from(borrowed || writing)).map(|index| FieldType {
            element_type: StorageType::Val(if index == 2 || index == 11 {
                VALUE
            } else {
                ValType::I32
            }),
            mutable: true,
        }),
    );
    let mut next_type = runtime_abi::TYPE_COUNT + 1;
    let mut imports = ImportSection::new();
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    let mut n = 0;
    let mut add_import = |module: &str, name: &str, params: Vec<ValType>, results: Vec<ValType>| {
        let ty = next_type;
        next_type += 1;
        types.ty().function(params, results);
        imports.import(module, name, EntityType::Function(ty));
        let index = n;
        n += 1;
        index
    };
    let pending = add_import(
        "suss.bindings.runtime",
        if owned && transfer.is_some() {
            "future-owned-read-pending-new"
        } else if owned {
            "future-owned-pending-new"
        } else if transfer.is_some() {
            "future-transfer-pending-new"
        } else {
            "future-pending-new"
        },
        vec![],
        vec![VALUE],
    );
    let resolve_future = add_import(
        "suss.bindings.runtime",
        if owned {
            "future-owned-resolve"
        } else {
            "future-resolve"
        },
        vec![VALUE, VALUE],
        vec![ValType::I32],
    );
    let cancel_future = add_import(
        "suss.bindings.runtime",
        "future-cancel",
        vec![VALUE],
        vec![ValType::I32],
    );
    let status = add_import(
        "suss.bindings.runtime",
        "future-status",
        vec![VALUE],
        vec![ValType::I32],
    );
    let set_binding = add_import("suss.runtime", "binding-set", vec![VALUE, VALUE], vec![]);
    let closure = add_import(
        "suss.runtime",
        "closure-new",
        vec![
            VALUE,
            ValType::Ref(RefType {
                nullable: false,
                heap_type: HeapType::Concrete(runtime_abi::INVOKE),
            }),
            ValType::I32,
            ValType::I32,
        ],
        vec![VALUE],
    );
    let host = add_import(
        if data {
            "suss.codecs"
        } else {
            "suss.canonical"
        },
        "call",
        vec![ValType::I32; if data { 1 } else { 2 }],
        vec![ValType::I32],
    );
    let context = add_import("suss.canonical", "context", vec![], vec![ValType::I32]);
    let set = add_import("suss.context", "waitable-set", vec![], vec![ValType::I32]);
    let join = add_import("suss.canonical", "join", vec![ValType::I32; 2], vec![]);
    let drop_task = add_import("suss.canonical", "subtask-drop", vec![ValType::I32], vec![]);
    let cancel_task = add_import(
        "suss.canonical",
        "cancel",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let realloc = add_import(
        if data { "suss.codecs" } else { "suss.memory" },
        if data {
            "allocate-arguments"
        } else {
            "cabi_realloc"
        },
        if data {
            vec![VALUE]
        } else {
            vec![ValType::I32; 4]
        },
        vec![ValType::I32],
    );
    let release = add_import(
        if data { "suss.codecs" } else { "suss.memory" },
        "release",
        vec![ValType::I32; 2],
        vec![],
    );
    let project =
        data.then(|| add_import("suss.codecs", "project-arguments", vec![VALUE], vec![VALUE]));
    let read = data.then(|| {
        add_import(
            "suss.codecs",
            "read-result",
            vec![ValType::I32],
            vec![VALUE],
        )
    });
    let release_borrows =
        borrowed.then(|| add_import("suss.codecs", "release-borrows", vec![VALUE], vec![]));
    let binding_initialization = data.then(|| {
        add_import(
            "suss.runtime",
            "binding-import-initialization",
            vec![VALUE, ValType::I32],
            vec![],
        )
    });
    let stream = transfer.filter(|t| t.stream).map(|_| {
        add_import("suss.codecs", "stream-receipt", vec![ValType::I32;2 + usize::from(writing)], vec![ValType::I32])
    });
    let writer = writing.then(|| writer::imports(&mut add_import, stream.is_some()));
    drop(add_import);
    let previous = transfer.filter(|r| r.previous).map(|_| {
        imports.import(
            "suss.overload",
            "invoke",
            EntityType::Function(runtime_abi::INVOKE),
        );
        let index = n;
        n += 1;
        index
    });
    let install_binding = transfer.is_none_or(|r| r.install);
    let tag = next_type;
    next_type += 1;
    types.ty().function([VALUE], []);
    imports.import(
        "suss.runtime",
        "language-exception",
        EntityType::Tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: tag,
        }),
    );
    imports.import(
        cell.import_module(),
        &cell.import_name(),
        EntityType::Global(GlobalType {
            val_type: runtime_abi::binding_cell_type(),
            mutable: false,
            shared: false,
        }),
    );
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
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: VALUE,
            mutable: false,
            shared: false,
        },
        &ConstExpr::extended([
            Instruction::I32Const(CAPACITY),
            Instruction::ArrayNewDefault(runtime_abi::ARGS),
        ]),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(1),
    );
    let teardown = n + 5;
    let request = n + 6;
    let invoke = n;
    functions.function(runtime_abi::INVOKE);
    // Params env/args; locals slot/key/pointer/packed/state/generation, record,
    // completion and checked numeric value. Publish roots before calling host.
    let mut body = Vec::new();
    use Instruction::*;
    body.extend([
        LocalGet(1),
        ArrayLen,
        I32Const(import.params.len() as i32),
        I32Ne,
        If(BlockType::Empty),
    ]);
    fail(&mut body);
    body.push(End);
    if let Some(project) = project {
        body.extend([LocalGet(1), Call(project), LocalSet(11)]);
        if let Some(previous) = previous {
            body.extend([
                LocalGet(11),
                RefIsNull,
                If(BlockType::Empty),
                LocalGet(0),
                LocalGet(1),
                ReturnCall(previous),
                End,
            ]);
        }
    } else {
        body.extend([
            LocalGet(1),
            I32Const(0),
            ArrayGet(runtime_abi::ARGS),
            LocalSet(11),
        ]);
        body.extend(runtime_abi::number_test(11));
        body.extend([I32Eqz, If(BlockType::Empty)]);
        fail(&mut body);
        body.push(End);
        body.extend([
            LocalGet(1),
            I32Const(0),
            ArrayGet(runtime_abi::ARGS),
            LocalSet(11),
        ]);
        body.extend(runtime_abi::number_to_f64(11));
        body.extend([
            LocalSet(10),
            LocalGet(10),
            F64Const(0.0.into()),
            F64Ge,
            LocalGet(10),
            F64Const(4294967295.0.into()),
            F64Le,
            I32And,
            LocalGet(10),
            LocalGet(10),
            F64Trunc,
            F64Eq,
            I32And,
            I32Eqz,
            If(BlockType::Empty),
        ]);
        fail(&mut body);
        body.push(End);
    }
    body.extend([Call(context), LocalTee(3), I32Eqz, If(BlockType::Empty)]);
    fail(&mut body);
    body.push(End);
    body.extend([
        GlobalGet(GENERATION),
        LocalTee(7),
        I32Const(-1),
        I32Eq,
        If(BlockType::Empty),
    ]);
    fail(&mut body);
    body.push(End);
    body.extend([
        I32Const(0),
        LocalSet(2),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(2),
        I32Const(CAPACITY),
        I32GeU,
        If(BlockType::Empty),
    ]);
    fail(&mut body);
    body.push(End);
    root(&mut body);
    body.extend([
        LocalGet(2),
        ArrayGet(runtime_abi::ARGS),
        RefIsNull,
        BrIf(1),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        Br(0),
        End,
        End,
    ]);
    // Allocate and publish GC ownership before taking any linear-memory or
    // canonical resource. Progress stores following resource calls cannot allocate.
    body.extend([
        Call(pending),
        LocalSet(9),
        LocalGet(3),
        LocalGet(7),
        LocalGet(9),
        I32Const(0),
        I32Const(0),
        I32Const(0),
        I32Const(0),
        I32Const(1), // no subtask exists yet
        I32Const(1), // no result allocation exists yet
        I32Const(0), // acknowledgment
        I32Const(0), // packed initial-call receipt
    ]);
    if borrowed || writing {
        body.push(LocalGet(11));
    }
    body.extend([StructNew(RECORD), LocalSet(8)]);
    root(&mut body);
    body.extend([
        LocalGet(2),
        LocalGet(8),
        ArraySet(runtime_abi::ARGS),
        LocalGet(7),
        I32Const(1),
        I32Add,
        GlobalSet(GENERATION),
        LocalGet(8),
        RefCastNonNull(HeapType::Concrete(RECORD)),
    ]);
    if data {
        body.push(LocalGet(11));
    } else {
        body.extend([I32Const(0), I32Const(0), I32Const(4), I32Const(4)]);
    }
    body.extend([
        Call(realloc),
        LocalTee(4),
        StructSet {
            struct_type_index: RECORD,
            field_index: 4,
        },
    ]);
    field_set(&mut body, 8, 8, &[I32Const(0)]);
    body.extend([LocalGet(8), RefCastNonNull(HeapType::Concrete(RECORD))]);
    if !data {
        body.extend([LocalGet(10), I32TruncF64U]);
    }
    body.extend([
        LocalGet(4),
        Call(host),
        LocalTee(5),
        StructSet {
            struct_type_index: RECORD,
            field_index: 10,
        },
    ]);
    if let Some(writer) = &writer {
        writer.publish(&mut body);
    } else if let Some(accept) = stream {
        streams::initial(&mut body, accept);
    } else {
        receipt::initial(&mut body, transfer, drop_task);
    }
    body.extend([LocalGet(6), I32Const(2), I32Eq, If(BlockType::Empty)]);
    // No handle exists for immediate RETURNED. Journal before allocating payload.
    field_set(&mut body, 8, 7, &[I32Const(1)]);
    field_set(&mut body, 8, 9, &[I32Const(2)]);
    if let Some(writer) = &writer {
        writer.empty(&mut body, drop_task);
    } else {
        body.push(LocalGet(9));
        if let Some(read) = read {
            body.extend([LocalGet(4), Call(read)]);
        } else {
            body.extend(u32_long(&[LocalGet(4), I32Load(mem())]));
        }
    }
    body.extend([
        Call(resolve_future),
        Drop,
        LocalGet(8),
        LocalGet(2),
        Call(teardown),
        Else,
    ]);
    // Starting/Started retain a live handle; cancellation-at-start is terminal.
    body.extend([LocalGet(6), I32Const(4), I32GtU, If(BlockType::Empty)]);
    fail(&mut body);
    body.push(End);
    body.extend([LocalGet(6), I32Const(3), I32GeU, If(BlockType::Empty)]);
    field_set(&mut body, 8, 7, &[I32Const(i32::from(stream.is_some() && !writing))]);
    field_set(&mut body, 8, 3, &receipt::handle(transfer));
    field_set(&mut body, 8, 9, &[LocalGet(6)]);
    body.extend([
        LocalGet(9),
        Call(cancel_future),
        Drop,
        LocalGet(8),
        LocalGet(2),
        Call(teardown),
        Else,
    ]);
    field_set(&mut body, 8, 7, &[I32Const(i32::from(stream.is_some() && !writing))]);
    field_set(&mut body, 8, 3, &receipt::handle(transfer));
    field_set(&mut body, 8, 5, &[I32Const(1)]);
    body.extend([LocalGet(8), RefCastNonNull(HeapType::Concrete(RECORD))]);
    body.extend(receipt::handle(transfer));
    body.extend([
        Call(set),
        Call(join),
        I32Const(1),
        StructSet {
            struct_type_index: RECORD,
            field_index: 6,
        },
    ]);
    body.extend([End, End, LocalGet(9), End]);
    emit(
        &mut code,
        // Local 11 holds the requested count while it is checked.
        [(6, ValType::I32), (2, VALUE), (1, ValType::F64), (1, VALUE)],
        body,
    );
    let install = n + 1;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    emit(
        &mut code,
        [],
        if !install_binding {
            vec![End]
        } else {
            vec![
                GlobalGet(0),
                runtime_abi::sentinel_value(runtime_abi::NIL),
                RefFunc(invoke),
                I32Const(import.params.len() as i32),
                I32Const(import.params.len() as i32),
                Call(closure),
                Call(set_binding),
                End,
            ]
        },
    );
    let complete = n + 2;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32; 3], [ValType::I32]);
    functions.function(ty);
    // Params event/handle/status; locals slot/key/record. Context and generation
    // belong to the enclosing canonical task, not caller-provided host payload.
    let mut body = vec![
        LocalGet(0),
        I32Const(receipt::event(transfer)),
        I32Ne,
        If(BlockType::Empty),
        I32Const(0),
        Return,
        End,
    ];
    if transfer.is_some() && stream.is_none() {
        body.push(LocalGet(2));
        receipt::terminal(&mut body, writing);
        body.push(LocalSet(2));
    }
    body.extend([
        Call(context),
        LocalSet(4),
        I32Const(0),
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ]);
    root(&mut body);
    body.extend([
        LocalGet(3),
        ArrayGet(runtime_abi::ARGS),
        LocalTee(5),
        RefIsNull,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    field(&mut body, 5, 0);
    body.extend([LocalGet(4), I32Eq]);
    field(&mut body, 5, 3);
    body.extend([
        LocalGet(1),
        I32Eq,
        I32And,
        If(BlockType::Empty),
    ]);
    if let Some(accept) = stream {
        streams::complete(&mut body, accept, join, set, status, writing);
    }
    body.extend([
        LocalGet(2),
        I32Const(1),
        I32LeU,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
    ]);
    field_set(&mut body, 5, 9, &[LocalGet(2)]);
    if writing {
        body.extend([
            LocalGet(2),
            I32Const(4),
            I32Eq,
            If(BlockType::Empty),
            LocalGet(5),
            LocalGet(3),
            Call(request),
            I32Const(1),
            Return,
            End,
        ]);
    }
    field(&mut body, 5, 5);
    body.extend([I32Const(9), I32Eq, If(BlockType::Empty)]);
    fail(&mut body);
    body.push(End);
    field(&mut body, 5, 5);
    body.extend([I32Const(2), I32Eq]);
    field(&mut body, 5, 2);
    body.extend([
        Call(status),
        I32Const(3),
        I32Eq,
        I32Or,
        If(BlockType::Empty),
    ]);
    // Intent wins even if the transport delivers a racing successful result.
    field_set(&mut body, 5, 5, &[I32Const(2)]);
    field(&mut body, 5, 2);
    body.extend([
        Call(cancel_future),
        Drop,
        Else,
        LocalGet(2),
        I32Const(if writing { 3 } else { 2 }),
        I32LeU,
        If(BlockType::Empty),
    ]);
    field(&mut body, 5, 2);
    body.extend([Call(status), I32Eqz, If(BlockType::Empty)]);
    field(&mut body, 5, 2);
    if let Some(writer) = &writer {
        writer.outcome(&mut body);
    } else if let Some(read) = read {
        field(&mut body, 5, 4);
        body.push(Call(read));
    } else {
        let mut word = Vec::new();
        field(&mut word, 5, 4);
        word.push(I32Load(mem()));
        body.extend(u32_long(&word));
    }
    body.extend([
        Call(resolve_future),
        Drop,
        End,
        Else,
        LocalGet(2),
        I32Const(3),
        I32Eq,
        LocalGet(2),
        I32Const(4),
        I32Eq,
        I32Or,
        If(BlockType::Empty),
    ]);
    field(&mut body, 5, 2);
    body.extend([Call(cancel_future), Drop, Else]);
    fail(&mut body);
    body.extend([
        End,
        End,
        End,
        LocalGet(5),
        LocalGet(3),
        Call(teardown),
        I32Const(1),
        Return,
        End,
        End,
        LocalGet(3),
        I32Const(1),
        I32Add,
        LocalSet(3),
        Br(0),
        End,
        End,
        I32Const(0),
        End,
    ]);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let count = n + 3;
    let ty_of_count = next_type;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32], [ValType::I32]);
    functions.function(ty);
    let mut body = scan_prefix();
    field(&mut body, 3, 0);
    body.extend([LocalGet(0), I32Eq, LocalGet(2), I32Add, LocalSet(2)]);
    scan_suffix(&mut body);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let cancel = n + 4;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32], [ValType::I32]);
    functions.function(ty);
    let mut body = scan_prefix();
    field(&mut body, 3, 0);
    body.extend([LocalGet(0), I32Eq, If(BlockType::Empty)]);
    field(&mut body, 3, 5);
    body.extend([
        I32Const(1),
        I32Eq,
        If(BlockType::Empty),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        End,
    ]);
    body.extend([LocalGet(3), LocalGet(1), Call(request), End]);
    scan_suffix(&mut body);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);

    retire::append(
        &mut types,
        &mut functions,
        &mut code,
        &mut next_type,
        retire::Hooks {
            teardown,
            join,
            set,
            drop_task,
            cancel_task,
            cancel_future,
            release,
            release_borrows: release_borrows.or_else(|| writer.as_ref().map(|w| w.release)),
            stream,
            fallback: writer.as_ref().and_then(|w| w.fallback),
        },
        data,
        transfer,
    );

    let poll = n + 7;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32], [ValType::I32]);
    functions.function(ty);
    let mut body = scan_prefix();
    field(&mut body, 3, 0);
    body.extend([LocalGet(0), I32Eq]);
    field(&mut body, 3, 2);
    body.extend([
        Call(status),
        I32Const(3),
        I32Eq,
        I32And,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(1),
        Call(request),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        End,
    ]);
    scan_suffix(&mut body);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let resume = n + 8;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32], [ValType::I32]);
    functions.function(ty);
    let mut body = scan_prefix();
    field(&mut body, 3, 0);
    body.extend([LocalGet(0), I32Eq]);
    field(&mut body, 3, 9);
    body.extend([I32Const(2), I32GeU, I32And]);
    field(&mut body, 3, 9);
    body.extend([
        I32Const(-1),
        I32Ne,
        I32And,
        If(BlockType::Empty),
        I32Const(receipt::event(transfer)),
    ]);
    field(&mut body, 3, 3);
    field(&mut body, 3, 9);
    if transfer.is_some() {
        body.extend([I32Const(2), I32Sub]);
    }
    body.extend([
        Call(complete),
        Drop,
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        End,
    ]);
    scan_suffix(&mut body);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    let quarantine = n + 9;
    let ty = next_type;
    types.ty().function([ValType::I32], []);
    functions.function(ty);
    let mut body = scan_prefix();
    field(&mut body, 3, 0);
    body.extend([LocalGet(0), I32Eq, If(BlockType::Empty)]);
    field_set(&mut body, 3, 5, &[I32Const(9)]);
    body.push(End);
    scan_suffix(&mut body);
    body.pop();
    body.pop();
    body.push(End);
    emit(&mut code, [(2, ValType::I32), (1, VALUE)], body);
    // Private read-only ownership observation. The high word records the fixed
    // slot capacity; the low word counts actual rooted operation records.
    // Component assembly does not expose this as a selected-world function.
    let ownership_stats = n + functions.len();
    types.ty().function([], [ValType::I64]);
    functions.function(next_type + 1);
    let mut body = vec![
        I32Const(0),
        LocalSet(0),
        I32Const(0),
        LocalSet(1),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(0),
        I32Const(CAPACITY),
        I32GeU,
        BrIf(1),
    ];
    root(&mut body);
    body.extend([
        LocalGet(0),
        ArrayGet(runtime_abi::ARGS),
        RefIsNull,
        I32Eqz,
        LocalGet(1),
        I32Add,
        LocalSet(1),
        LocalGet(0),
        I32Const(1),
        I32Add,
        LocalSet(0),
        Br(0),
        End,
        End,
        I64Const(i64::from(CAPACITY) << 32),
        LocalGet(1),
        I64ExtendI32U,
        I64Or,
        End,
    ]);
    emit(&mut code, [(2, ValType::I32)], body);
    let initialization = binding_initialization.map(|set| {
        let ty = next_type + 2;
        types.ty().function([], []);
        let begin = n + functions.len();
        functions.function(ty);
        emit(
            &mut code,
            [],
            if install_binding {
                vec![GlobalGet(0), I32Const(1), Call(set), End]
            } else {
                vec![End]
            },
        );
        let finish = n + functions.len();
        functions.function(ty);
        emit(
            &mut code,
            [],
            if install_binding {
                vec![GlobalGet(0), I32Const(0), Call(set), End]
            } else {
                vec![End]
            },
        );
        (begin, finish)
    });
    let mut exports = ExportSection::new();
    if let Some(writer) = &writer {
        exports.export("drain-writes", ExportKind::Func, n + functions.len());
        functions.function(ty_of_count);
        emit(&mut code, [(2, ValType::I32), (1, VALUE)], writer.drain());
    }
    if transfer.is_some() {
        exports.export("invoke", ExportKind::Func, invoke);
    }
    exports.export(observer, ExportKind::Func, ownership_stats);
    for (name, index) in [
        ("install", install),
        ("complete-event", complete),
        ("pending-invocation", count),
        ("cancel-invocation", cancel),
        ("poll-invocation", poll),
        ("resume-invocation", resume),
        ("quarantine-invocation", quarantine),
    ] {
        exports.export(name, ExportKind::Func, index);
    }
    if let Some((begin, finish)) = initialization {
        exports.export("begin-initialization", ExportKind::Func, begin);
        exports.export("finish-initialization", ExportKind::Func, finish);
    }
    let mut elements = ElementSection::new();
    elements.declared(Elements::Functions(Cow::Owned(vec![invoke])));
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&globals)
        .section(&exports)
        .section(&elements)
        .section(&code);
    let bytes = module.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .map_err(|e| diagnostic(format!("Invalid generated async-import bridge: {e}")))?;
    Ok(bytes)
}
