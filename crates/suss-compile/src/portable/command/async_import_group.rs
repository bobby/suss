//! Delegation over ordinary-data journals sharing one canonical invocation.
//! A completion probe returns zero without mutation unless its journal owns the
//! current invocation and live canonical subtask. Stop at the first owner.
use wasm_encoder::*;

pub(super) fn module(count: u32) -> Vec<u8> {
    use Instruction::*;
    let signatures = [
        ("install", 0, false),
        ("complete-event", 3, true),
        ("pending-invocation", 1, true),
        ("poll-invocation", 1, true),
        ("resume-invocation", 1, true),
        ("cancel-invocation", 1, true),
        ("quarantine-invocation", 1, false),
    ];
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    for (name, parameters, result) in signatures {
        let ty = types.len();
        types.ty().function(
            vec![ValType::I32; parameters],
            if result { vec![ValType::I32] } else { vec![] },
        );
        for index in 0..count {
            imports.import(
                &format!("suss.bridge.{index}"),
                name,
                EntityType::Function(ty),
            );
        }
    }
    let stats_ty = types.len();
    types.ty().function([], [ValType::I64]);
    for index in 0..count {
        imports.import(
            &format!("suss.bridge.{index}"),
            "ownership-stats",
            EntityType::Function(stats_ty),
        );
    }
    let initialize_ty = types.len();
    types.ty().function([], []);
    for index in 0..count {
        imports.import(
            &format!("suss.codecs.{index}"),
            "initialize",
            EntityType::Function(initialize_ty),
        );
    }
    let imported = 9 * count;
    let mut functions = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();
    for (ordinal, (name, parameters, result)) in signatures.into_iter().enumerate() {
        functions.function(ordinal as u32);
        exports.export(name, ExportKind::Func, imported + ordinal as u32);
        let mut body = Function::new(if result {
            vec![(1, ValType::I32)]
        } else {
            vec![]
        });
        if result && name != "complete-event" {
            body.instruction(&I32Const(0));
        }
        for index in 0..count {
            for argument in 0..parameters as u32 {
                body.instruction(&LocalGet(argument));
            }
            body.instruction(&Call(ordinal as u32 * count + index));
            if name == "complete-event" {
                body.instruction(&LocalTee(parameters as u32));
                body.instruction(&If(BlockType::Empty));
                body.instruction(&LocalGet(parameters as u32));
                body.instruction(&Return);
                body.instruction(&End);
            } else if result {
                body.instruction(&I32Add);
            }
        }
        if name == "complete-event" {
            body.instruction(&I32Const(0));
        }
        body.instruction(&End);
        code.function(&body);
    }
    // Each journal's packed capacity/root count is bounded independently. The
    // assembler bounds their sum, so addition cannot carry between the words.
    functions.function(stats_ty);
    exports.export("suss.async.ownership-stats", ExportKind::Func, imported + 7);
    let mut body = Function::new([]);
    body.instruction(&I64Const(0));
    for index in 0..count {
        body.instruction(&Call(7 * count + index));
        body.instruction(&I64Add);
    }
    body.instruction(&End);
    code.function(&body);
    functions.function(initialize_ty);
    exports.export("initialize-codecs", ExportKind::Func, imported + 8);
    let mut body = Function::new([]);
    for index in 0..count {
        body.instruction(&Call(8 * count + index));
    }
    body.instruction(&End);
    code.function(&body);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&exports)
        .section(&code);
    module.finish()
}
