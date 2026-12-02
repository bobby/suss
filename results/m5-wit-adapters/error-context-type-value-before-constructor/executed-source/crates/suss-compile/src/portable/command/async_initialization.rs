//! Shared initialization for pending-import worlds with and without a driver.
use wasm_encoder::*;

pub(super) fn body(
    install: u32,
    begin: Option<u32>,
    finish: Option<u32>,
    initializers: &[u32],
    codecs: &[u32],
) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let mut result = vec![Call(install)];
    if let Some(begin) = begin {
        result.push(Call(begin));
    }
    for (ordinal, eval) in initializers.iter().enumerate() {
        result.extend([Call(*eval), Drop]);
        // Capture private codecs after core and before user initialization.
        if ordinal == 0 {
            result.extend(codecs.iter().map(|codec| Call(*codec)));
        }
    }
    if let Some(finish) = finish {
        result.push(Call(finish));
    }
    result.push(End);
    result
}

/// When public exports are synchronous, a start module owns initialization;
/// neither a task nor a source-function binding is fabricated for that purpose.
pub(super) fn module(initializers: &[String], grouped: bool) -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([], []);
    types.ty().function([], [ValType::Ref(RefType::EQREF)]);
    let mut imports = ImportSection::new();
    for name in ["install", "begin-initialization", "finish-initialization"] {
        imports.import("suss.bridge", name, EntityType::Function(0));
    }
    imports.import(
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
        EntityType::Function(0),
    );
    for name in initializers {
        imports.import(name, "eval", EntityType::Function(1));
    }
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut code = CodeSection::new();
    let mut function = Function::new([]);
    for instruction in body(
        0,
        Some(1),
        Some(2),
        &(4..4 + initializers.len() as u32).collect::<Vec<_>>(),
        &[3],
    ) {
        function.instruction(&instruction);
    }
    code.function(&function);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&StartSection {
            function_index: 4 + initializers.len() as u32,
        })
        .section(&code);
    module.finish()
}
