use super::*;

pub(super) fn driver(main: &Global, initializers: &[String]) -> Vec<u8> {
    driver_with_data(main, initializers, None, false)
}
pub(super) fn driver_with_data(
    main: &Global,
    initializers: &[String],
    data: Option<&async_data::Plan<'_>>,
    grouped: bool,
) -> Vec<u8> {
    driver_with_data_initialization(main, initializers, data, grouped, true, &[], false,false)
}
pub(super) fn driver_with_data_initialization(
    main: &Global,
    initializers: &[String],
    data: Option<&async_data::Plan<'_>>,
    grouped: bool,
    initialize: bool,
    extra_codecs: &[String],
    allow_plain_result: bool,
    writers:bool,
) -> Vec<u8> {
    use Instruction::*;
    let value = ValType::Ref(RefType::EQREF);
    let mut types = runtime_abi::prelude();
    let concurrent = data.is_some();
    let borrowed = data.is_some_and(|plan| plan.borrowed_export_parameters());
    if concurrent {
        async_invocations::types(&mut types, borrowed);
    }
    let mut next_type = runtime_abi::TYPE_COUNT + u32::from(concurrent);
    let mut imports = ImportSection::new();
    let mut index = 0;
    let mut add = |module: &str, name: &str, params: Vec<ValType>, results: Vec<ValType>| {
        let ty = next_type;
        next_type += 1;
        types.ty().function(params, results);
        imports.import(module, name, EntityType::Function(ty));
        let n = index;
        index += 1;
        n
    };
    let get = add("suss.runtime", "binding-get", vec![value], vec![value]);
    let invoke = add("suss.runtime", "invoke", vec![value, value], vec![value]);
    let plain_result = allow_plain_result.then(|| {
        (
            add("suss.bindings.runtime", "future-is", vec![value], vec![ValType::I32]),
            add("suss.bindings.runtime", "future-pending-new", vec![], vec![value]),
            add(
                "suss.bindings.runtime",
                "future-resolve",
                vec![value, value],
                vec![ValType::I32],
            ),
        )
    });
    let status = add(
        "suss.bindings.runtime",
        "future-status",
        vec![value],
        vec![ValType::I32],
    );
    let result = add(
        "suss.bindings.runtime",
        "async-invocation-result",
        vec![value, ValType::I32],
        vec![value],
    );
    let pump = add(
        "suss.bindings.runtime",
        "async-run-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let current_scope = add("suss.bindings.runtime", "async-current-invocation", vec![], vec![ValType::I32]);
    let enter_scope = add(
        "suss.bindings.runtime",
        "async-enter-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_scope = add(
        "suss.bindings.runtime",
        "async-cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_owned_results = add(
        "suss.bindings.runtime",
        "async-owned-result-cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let scope_counts = add(
        "suss.bindings.runtime",
        "async-invocation-counts",
        vec![ValType::I32],
        vec![ValType::I32; 3],
    );
    let retiring_count = add(
        "suss.bindings.runtime",
        "async-invocation-retiring-count",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let recover_runtime = add("suss.bindings.runtime", "async-scheduler-recover", vec![], vec![]);
    let install = add("suss.bridge", "install", vec![], vec![]);
    let binding_begin = data.map(|_| add("suss.bridge", "begin-initialization", vec![], vec![]));
    let binding_finish = data.map(|_| add("suss.bridge", "finish-initialization", vec![], vec![]));
    let event = add(
        "suss.bridge",
        "complete-event",
        vec![ValType::I32; 3],
        vec![ValType::I32],
    );
    let pending = add(
        "suss.bridge",
        "pending-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let write_hooks=writers.then(||["pending-writes","drain-writes"].map(|name|add("suss.bridge",name,vec![ValType::I32],vec![ValType::I32])));
    let poll_invocation = add(
        "suss.bridge",
        "poll-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let resume_invocation = add(
        "suss.bridge",
        "resume-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let cancel_invocation = add(
        "suss.bridge",
        "cancel-invocation",
        vec![ValType::I32],
        vec![ValType::I32],
    );
    let quarantine_bridge = add(
        "suss.bridge",
        "quarantine-invocation",
        vec![ValType::I32],
        vec![],
    );
    let wake = concurrent.then(|| {
        (
            add("suss.wake", "arm", vec![ValType::I32; 2], vec![]),
            add(
                "suss.wake",
                "complete-event",
                vec![ValType::I32; 4],
                vec![ValType::I32],
            ),
            add("suss.wake", "retire", vec![ValType::I32], vec![]),
        )
    });
    let initializers: Vec<_> = initializers
        .iter()
        .map(|name| add(name, "eval", vec![], vec![value]))
        .collect();
    let set_new = add("suss.canonical", "set-new", vec![], vec![ValType::I32]);
    let set_drop = add("suss.canonical", "set-drop", vec![ValType::I32], vec![]);
    let context_set = add("suss.canonical", "context-set", vec![ValType::I32], vec![]);
    let context_get =
        concurrent.then(|| add("suss.canonical", "context", vec![], vec![ValType::I32]));
    let next_key = concurrent.then(|| add("suss.context", "next-key", vec![], vec![ValType::I32]));
    let register_context = add("suss.context", "register", vec![ValType::I32; 2], vec![]);
    let retire_context = add("suss.context", "retire", vec![ValType::I32], vec![]);
    let ret = add(
        if data.is_some() {
            "suss.codecs"
        } else {
            "suss.canonical"
        },
        if data.is_some() {
            "return-result"
        } else {
            "return"
        },
        vec![if data.is_some() { value } else { ValType::I32 }],
        vec![],
    );
    let task_cancel = add("suss.canonical", "task-cancel", vec![], vec![]);
    let cancel_root = add(
        "suss.bindings.runtime",
        "async-task-cancel",
        vec![value],
        vec![ValType::I32],
    );
    let codec_init = data.map(|_| {
        add(
            if grouped {
                "suss.bridge"
            } else {
                "suss.codecs"
            },
            if grouped {
                "initialize-codecs"
            } else {
                "initialize"
            },
            vec![],
            vec![],
        )
    });
    let lift = data.map(|p| {
        add(
            "suss.codecs",
            "lift-parameters",
            p.export_core_params(),
            vec![value],
        )
    });
    let project_result =
        data.map(|_| add("suss.codecs", "project-result", vec![value], vec![value]));
    let borrow_scope = borrowed.then(|| (
        add("suss.codecs", "begin-borrow-scope", vec![], vec![value]),
        add("suss.codecs", "detach-borrow-scope", vec![value], vec![value]),
        add("suss.codecs", "retire-borrow-scope", vec![value], vec![]),
    ));
    let extra_initializers = extra_codecs
        .iter()
        .map(|module| add(module, "initialize", vec![], vec![]))
        .collect::<Vec<_>>();
    drop(add);
    let language_tag_type = next_type;
    next_type += 1;
    types.ty().function([value], []);
    imports.import(
        "suss.runtime",
        "language-exception",
        EntityType::Tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: language_tag_type,
        }),
    );
    imports.import(
        main.import_module(),
        &main.import_name(),
        EntityType::Global(GlobalType {
            val_type: runtime_abi::binding_cell_type(),
            mutable: false,
            shared: false,
        }),
    );
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: value,
            mutable: true,
            shared: false,
        },
        // the root future slot starts as nil.
        &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(i32::MAX),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // Previous scope and interrupted entry scope latch.
    for _ in 0..2 {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
    }
    // Permanent quarantine latch: never resume uncertain canonical operations.
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // External canonical cancellation intent outlives the source outcome: a
    // finally may succeed or fail, but neither may turn event 6 into task.return.
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    // Imported main=0, rooted task=1, set=2, monotonic invocation=3, active=4.
    // Previous scope=5, entry latch=6, quarantine=7, cancellation intent=8.
    if concurrent {
        async_invocations::globals(&mut globals);
    }
    if borrowed {
        // Scratch root 12 is saved in the private invocation row across yields.
        globals.global(GlobalType { val_type: value, mutable: true, shared: false },
            &ConstExpr::extended([runtime_abi::sentinel_value(runtime_abi::NIL)]));
    }
    let allocate_row = index + 7;
    let restore_row = index + 8;
    let save_row = index + 9;
    let retire_row = index + 10;
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    let init = index;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    let codec_initializers = codec_init
        .into_iter()
        .chain(extra_initializers)
        .collect::<Vec<_>>();
    let initialization = if initialize {
        async_initialization::body(
            install,
            binding_begin,
            binding_finish,
            &initializers,
            &codec_initializers,
        )
    } else {
        vec![End]
    };
    emit(&mut code, initialization);
    let step = index + 1;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], [ValType::I32]);
    functions.function(ty);
    // Arm before polling or pumping: either may publish the last runnable turn.
    // A later WAIT must already have a signal for that publication.
    let mut body = Vec::new();
    // Invocation word 8 is zero during execution, one on external cancel,
    // and two once the receipt has been issued with writes still outstanding.
    if writers {
        body.extend([GlobalGet(8),I32Const(2),I32Ne,If(BlockType::Empty)]);
    }
    if let Some((arm, _, _)) = wake {
        body.extend([GlobalGet(3), GlobalGet(2), Call(arm)]);
    }
    body.extend([
        GlobalGet(1),
        Call(status),
        I32Eqz,
        I32Eqz,
        GlobalGet(3),
        Call(retiring_count),
        I32Eqz,
        GlobalGet(3),
        Call(scope_counts),
        Drop,
        Drop,
        I32Eqz,
        I32Eqz,
        I32And,
        I32And,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_scope),
        Drop,
        End,
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(3),
        Call(pump),
        Drop,
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(1),
        Call(status),
        I32Eqz,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(pump),
        LocalSet(1),
        GlobalGet(3),
        Call(poll_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        LocalGet(1),
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Retain the parent's terminal outcome while descendants unwind.
        // Each wave waits for all cancellation-latched owners to retire.
        // This protects awaited cleanup children, then cancels unawaited
        // descendants left behind by completed cleanup. Retry after a trap
        // relies on the runtime's idempotent owner cancellation requests.
        GlobalGet(3),
        Call(retiring_count),
        I32Eqz,
        GlobalGet(3),
        Call(scope_counts),
        Drop,
        Drop,
        I32Eqz,
        I32Eqz,
        I32And,
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_scope),
        Drop,
        End,
        GlobalGet(3),
        Call(scope_counts),
        LocalSet(4),
        LocalSet(3),
        LocalSet(2),
        LocalGet(2),
        LocalGet(3),
        I32Or,
        LocalGet(4),
        I32Or,
        If(BlockType::Empty),
        LocalGet(3),
        LocalGet(4),
        I32Or,
        If(BlockType::Empty),
        I32Const(1),
        Return,
        End,
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Source cleanup is now terminal. External cancellation must also
        // retire unclaimed owned results created outside source tasks: no
        // pending descendant means the ordinary task-cancellation waves did
        // not visit their invocation. Keep normal retained futures unchanged.
        GlobalGet(8),
        If(BlockType::Empty),
        GlobalGet(3),
        Call(cancel_owned_results),
        Drop,
        End,
        // Only now cancel leftover canonical imports and drain receipts.
        GlobalGet(3),
        Call(cancel_invocation),
        Drop,
        GlobalGet(3),
        Call(resume_invocation),
        Drop,
        GlobalGet(3),
        Call(pending),
        If(BlockType::Empty),
        GlobalGet(2),
        I32Const(4),
        I32Shl,
        I32Const(2),
        I32Or,
        Return,
        End,
        // Preserve intent locally while retiring the driver. A cancelled
        // root's payload is not a normal result, including failed cleanup.
        GlobalGet(8),
        LocalSet(5),
        LocalGet(5),
        I32Eqz,
        If(BlockType::Empty),
        GlobalGet(1),
        Call(status),
        I32Const(1),
        I32Ne,
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(1),
        GlobalGet(3),
        Call(result),
    ]);
    body.extend([LocalSet(6)]);
    if let Some(project) = project_result {
        body.extend([LocalGet(6), Call(project), LocalSet(6), End]);
    } else {
        body.extend(runtime_abi::number_to_f64(6));
        body.extend([
            LocalSet(0),
            LocalGet(0),
            F64Const(0.0.into()),
            F64Ge,
            LocalGet(0),
            F64Const(4294967295.0.into()),
            F64Le,
            I32And,
            LocalGet(0),
            LocalGet(0),
            F64Trunc,
            F64Eq,
            I32And,
            I32Eqz,
            If(BlockType::Empty),
            Unreachable,
            End,
            LocalGet(0),
            I32TruncF64U,
            LocalSet(1),
            End,
        ]);
    }
    if let Some((_, _, retire)) = borrow_scope {
        // Source cleanup and all invocation import loans have drained above.
        // Expire incoming views and drop only borrowed canonical entries before
        // task.return or cancellation ACK can release the caller's owners.
        body.extend([GlobalGet(12), Call(retire), runtime_abi::sentinel_value(runtime_abi::NIL), GlobalSet(12)]);
    }
    if let Some((_, _, retire)) = wake {
        body.extend([GlobalGet(3), Call(retire)]);
    }
    let receipt = [LocalGet(5),If(BlockType::Empty),Call(task_cancel),Else,LocalGet(if data.is_some(){6}else{1}),Call(ret),End];
    if let Some([pending_writes,drain])=write_hooks {
        // Publish an escaping reader before waiting for its peer. Leave its
        // writer and allocation rooted in this invocation until the last ACK.
        body.extend([GlobalGet(3),Call(pending_writes),If(BlockType::Empty)]);
        body.extend(receipt.clone());
        body.extend([I32Const(2),GlobalSet(8),End,End,
                     GlobalGet(8),I32Const(2),I32Eq,If(BlockType::Empty),
                     GlobalGet(3),Call(drain),If(BlockType::Empty),
                     GlobalGet(2),I32Const(4),I32Shl,I32Const(2),I32Or,Return,
                     End,I32Const(2),LocalSet(5),End]);
    }
    body.extend([
        // Ordinary calls retire resources before the canonical receipt.
        // A retirement trap retains invocation roots for quarantine, and
        // cannot acknowledge twice on a subsequent recovery attempt.
        GlobalGet(2),
        Call(set_drop),
        GlobalGet(3),
        Call(retire_context),
        runtime_abi::sentinel_value(runtime_abi::NIL),
        GlobalSet(1),
        I32Const(0),
        GlobalSet(4),
        I32Const(0),
        GlobalSet(8),
    ]);
    if concurrent {
        body.push(Call(retire_row));
    }
    if writers {
        body.extend([LocalGet(5),I32Const(2),I32Eq,If(BlockType::Empty),I32Const(0),Return,End]);
    }
    body.extend(receipt);
    body.extend([I32Const(0),End]);
    emit_with_locals(
        &mut code,
        [
            (1, ValType::F64),
            (5, ValType::I32),
            (1, ValType::Ref(RefType::EQREF)),
        ],
        body,
    );
    let entry = index + 2;
    let ty = next_type;
    next_type += 1;
    let entry_params = data
        .map(|p| p.export_core_params())
        .unwrap_or_else(|| vec![ValType::I32]);
    let caught = entry_params.len() as u32;
    types.ty().function(entry_params, [ValType::I32]);
    functions.function(ty);
    let mut entry_body = vec![
        GlobalGet(7),
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(4),
        If(BlockType::Empty),
        Unreachable,
        End,
    ];
    if concurrent {
        entry_body.push(Call(allocate_row));
    } else {
        entry_body.extend([GlobalGet(3), I32Const(1), I32Add, GlobalSet(3)]);
    }
    entry_body.extend([
        I32Const(1),
        GlobalSet(4),
        GlobalGet(3),
        Call(context_set),
        Call(set_new),
        GlobalSet(2),
        GlobalGet(3),
        GlobalGet(2),
        Call(register_context),
        // Register recovery before entering. Even the return path of the
        // compiled setter can exhaust fuel after it publishes the new key.
        Call(current_scope),
        GlobalSet(5),
        I32Const(1),
        GlobalSet(6),
        GlobalGet(3),
        Call(enter_scope),
        Drop,
        Block(BlockType::Empty),
        Block(BlockType::Result(value)),
        TryTable(
            BlockType::Empty,
            std::borrow::Cow::Owned(vec![wasm_encoder::Catch::One { tag: 0, label: 0 }]),
        ),
        GlobalGet(0),
        Call(get),
    ]);
    if let Some(lift) = lift {
        if let Some((begin, _, _)) = borrow_scope {
            entry_body.extend([Call(begin), GlobalSet(12)]);
        }
        for argument in 0..caught {
            entry_body.push(LocalGet(argument));
        }
        entry_body.push(Call(lift));
        if let Some((_, detach, _)) = borrow_scope {
            entry_body.extend([GlobalGet(12), Call(detach), GlobalSet(12)]);
        }
    } else {
        entry_body.extend([
            // The u32 argument as a long.
            LocalGet(0),
            I32Const(1 << 30),
            I32LtU,
            If(BlockType::Result(value)),
            LocalGet(0),
            RefI31,
            Else,
            LocalGet(0),
            I64ExtendI32U,
            StructNew(runtime_abi::LONG),
            End,
            ArrayNewFixed {
                array_type_index: runtime_abi::ARGS,
                array_size: 1,
            },
        ]);
    }
    entry_body.push(Call(invoke));
    if let Some((is_future, new_future, resolve_future)) = plain_result {
        entry_body.extend([
            LocalSet(caught),
            LocalGet(caught),
            Call(is_future),
            If(BlockType::Result(value)),
            LocalGet(caught),
            Else,
            Call(new_future),
            LocalTee(caught + 1),
            LocalGet(caught),
            Call(resolve_future),
            Drop,
            LocalGet(caught + 1),
            End,
        ]);
    }
    entry_body.extend([
        GlobalSet(1),
        GlobalGet(5),
        Call(enter_scope),
        Drop,
        I32Const(0),
        GlobalSet(6),
        Br(2),
        End,
        Unreachable,
        End,
        LocalSet(caught),
        GlobalGet(5),
        Call(enter_scope),
        Drop,
        I32Const(0),
        GlobalSet(6),
        LocalGet(caught),
        Throw(0),
        End,
        Call(step),
    ]);
    if concurrent {
        entry_body.push(Call(save_row));
    }
    entry_body.push(End);
    emit_with_locals(
        &mut code,
        [(1 + u32::from(allow_plain_result), value)],
        entry_body,
    );
    let callback = index + 3;
    let ty = next_type;
    next_type += 1;
    types.ty().function([ValType::I32; 3], [ValType::I32]);
    functions.function(ty);
    let mut callback_body = Vec::new();
    if concurrent {
        callback_body.push(Call(restore_row));
    }
    if let Some((_, complete, _)) = wake {
        callback_body.extend([
            Block(BlockType::Empty),
            GlobalGet(3),
            LocalGet(0),
            LocalGet(1),
            LocalGet(2),
            Call(complete),
            BrIf(0),
        ]);
    }
    callback_body.extend([
        GlobalGet(7),
        If(BlockType::Empty),
        Unreachable,
        End,
        LocalGet(0),
        I32Const(1),
        I32Eq,
        // A private unit wake has already been recognized by its reader handle.
        // Other future.read events belong to a typed transfer journal.
        LocalGet(0),
        I32Const(4),
        I32Eq,
        I32Or,
        LocalGet(0),
        I32Const(5),
        I32Eq,
        I32Or,
        If(BlockType::Empty),
        LocalGet(0),
        LocalGet(1),
        LocalGet(2),
        Call(event),
        I32Eqz,
        If(BlockType::Empty),
        Unreachable,
        End,
        Else,
        LocalGet(0),
        I32Const(6),
        I32Eq,
        If(BlockType::Empty),
        // Publish intent before requesting source cancellation. Cancel only
        // the root here: an already-running finally may await a child that
        // must survive until the existing retirement waves can drain it.
        I32Const(1),
        GlobalSet(8),
        GlobalGet(1),
        Call(cancel_root),
        Drop,
        Else,
        LocalGet(0),
        If(BlockType::Empty),
        Unreachable,
        End,
        End,
        End,
    ]);
    if wake.is_some() {
        callback_body.push(End);
    }
    callback_body.push(Call(step));
    if concurrent {
        callback_body.push(Call(save_row));
    }
    callback_body.push(End);
    emit(&mut code, callback_body);
    // Host recovery is explicit after a core trap; it never replays entry.
    let recovery = index + 4;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    emit(
        &mut code,
        vec![
            GlobalGet(7),
            If(BlockType::Empty),
            Unreachable,
            End,
            Call(recover_runtime),
            GlobalGet(6),
            If(BlockType::Empty),
            GlobalGet(5),
            Call(enter_scope),
            Drop,
            I32Const(0),
            GlobalSet(6),
            End,
            End,
        ],
    );
    let quarantine = index + 5;
    let ty = next_type;
    next_type += 1;
    types.ty().function([], []);
    functions.function(ty);
    emit(
        &mut code,
        vec![
            I32Const(1),
            GlobalSet(7),
            GlobalGet(4),
            If(BlockType::Empty),
            GlobalGet(3),
            Call(quarantine_bridge),
            End,
            End,
        ],
    );
    let mut exports = ExportSection::new();
    // Private read-only retirement observation: a task root or any active,
    // interrupted-entry, quarantine or cancellation latch makes this nonzero.
    // This is a core export only, absent from the selected WIT world.
    let retirement_stats = index + functions.len();
    types.ty().function([], [ValType::I32]);
    functions.function(next_type);
    let mut stats_body = vec![
        GlobalGet(1),
        runtime_abi::sentinel_value(runtime_abi::NIL),
        RefEq,
        I32Eqz,
        GlobalGet(4),
        I32Or,
        GlobalGet(6),
        I32Or,
        GlobalGet(7),
        I32Or,
        GlobalGet(8),
        I32Or,
    ];
    if concurrent {
        stats_body.extend([async_invocations::live(), I32Or]);
    }
    if borrowed {
        stats_body.extend([GlobalGet(12), RefIsNull, I32Eqz, I32Or]);
    }
    stats_body.push(End);
    emit(&mut code, stats_body);
    next_type += 1;
    if let Some(context) = context_get {
        async_invocations::functions(
            &mut types,
            &mut functions,
            &mut code,
            &mut next_type,
            context,
            context_set,
            next_key.expect("concurrent invocation key allocator"),
            borrowed,
        );
    }
    exports.export(
        "suss.async.retirement-stats",
        ExportKind::Func,
        retirement_stats,
    );
    exports
        .export("quarantine", ExportKind::Func, quarantine)
        .export("entry", ExportKind::Func, entry)
        .export("callback", ExportKind::Func, callback)
        .export("recover", ExportKind::Func, recovery);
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
        .section(&code);
    module.finish()
}
