//! Original shared-ABI core cell initialization, reusable by native and AOT hosts.
use super::{
    Diagnostic,
    resolve::{Environment, Global, Phase},
};
use crate::runtime_abi;
use wasm_encoder::*;

const VALUE: ValType = ValType::Ref(RefType::EQREF);

#[derive(Clone)]
pub struct CoreBindings {
    pub wasm: Vec<u8>,
    pub cells: Vec<Global>,
}

/// Emit phase-qualified canonical binding cells and initialize them once at
/// instantiation. The host supplies only the shared runtime instance.
pub fn compile(phase: Phase) -> Result<CoreBindings, Diagnostic> {
    use std::sync::OnceLock;
    static RUNTIME: OnceLock<Result<CoreBindings, Diagnostic>> = OnceLock::new();
    static MACRO: OnceLock<Result<CoreBindings, Diagnostic>> = OnceLock::new();
    let cache = match phase { Phase::Runtime => &RUNTIME, Phase::Macro => &MACRO };
    cache.get_or_init(|| compile_with_cells(phase, &[])).clone()
}

/// Include the unbound cells discovered by portable source preparation. AOT
/// hosts instantiate this module before the source initializer fragments.
pub fn compile_with_cells(
    phase: Phase,
    source_cells: &[Global],
) -> Result<CoreBindings, Diagnostic> {
    if source_cells.iter().any(|cell| cell.phase() != phase) {
        return Err(error(
            "Core binding artifact cannot include a foreign phase cell",
        ));
    }
    let mut environment = Environment::new("suss.core")?;
    let mut bindings = environment.core_bindings(phase);
    for (cell, operator) in environment.arithmetic_bindings(phase) {
        use super::hir::Arithmetic;
        let name = match operator {
            Arithmetic::Add => "arithmetic-add",
            Arithmetic::Subtract => "arithmetic-subtract",
            Arithmetic::Multiply => "arithmetic-multiply",
            Arithmetic::Divide => "arithmetic-divide",
            Arithmetic::Negate => return Err(error("Unexpected negate core binding")),
        };
        bindings.push((cell, name));
    }
    let cells = bindings
        .iter()
        .map(|(cell, _)| cell.clone())
        .chain(
            bindings
                .iter()
                .map(|(cell, _)| Environment::bootstrap_link_global(cell)),
        )
        .chain(source_cells.iter().cloned())
        .collect();
    let mut exports = Vec::new();
    let mut ids = (0, 0);
    let mut analyze = |namespace, source: &'static str| {
        environment.enter_namespace(phase, namespace)?;
        let forms = super::read_forms(source).map_err(|e| error(e.message))?;
        exports.extend(declared_exports(&forms, &mut environment, phase, namespace)?);
        let (hir, next) = super::hir::prepare_fragment(
            &forms,
            0..source.len(),
            &environment,
            &environment,
            phase,
            &mut super::NoExpansion,
            Some(&super::SourceOrigin::privileged(source)),
            &mut ids,
        )?;
        environment = next;
        Ok::<_, Diagnostic>(hir)
    };
    let mut init = analyze("suss.core", include_str!("stdlib/exceptions.sus"))?;
    if phase == Phase::Runtime {
        let scheduler = analyze("suss.internal.scheduler", include_str!("stdlib/scheduler.sus"))?;
        init = super::hir::Hir {
            source: None,
            span: 0..0,
            metadata: vec![],
            ty: scheduler.ty.clone(),
            kind: super::hir::Expression::Do(vec![init, scheduler]).into(),
        };
    }
    let ir = super::ir::lower(&init)?;
    super::ir::verify(&ir)?;
    let mut plan = Plan {
        bindings,
        cells,
        exports,
    };
    let wasm = super::emit::emit_module(&ir, Some(&mut plan))?;
    let cells = plan.cells;
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&wasm)
        .map_err(|failure| error(failure.to_string()))?;
    let wasm =
        super::artifact_identity::annotate_source(&wasm, phase, None, Some(&[])).map_err(error)?;
    Ok(CoreBindings { wasm, cells })
}

fn self_cell(export: &str) -> bool {
    matches!(
        export,
        "primitive-bit-and-function"
            | "primitive-bit-or-function"
            | "primitive-bit-xor-function"
            | "primitive-bit-and-not-function"
    )
}
fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..0,
        message: message.into(),
    }
}

enum ExportResult { Value, Boolean, I31, Void }

struct Export {
    result: ExportResult,
    name: String,
    cell: Global,
    params: Vec<ValType>,
}

// Only compiler-owned, private, fixed-arity functions may introduce Wasm
// entry points. Infer the boxed parameter list from the source vector.
fn declared_exports(
    forms: &[suss_reader::forms::Form],
    env: &mut Environment,
    phase: Phase,
    namespace: &str,
) -> Result<Vec<Export>, Diagnostic> {
    use suss_reader::forms::Kind;
    let mut exports = Vec::new();
    for form in forms {
        let Kind::List(items) = &form.kind else {
            continue;
        };
        let [op, target, init] = items.as_slice() else {
            continue;
        };
        if !matches!(&op.kind, Kind::Symbol(s) if s.name == "def") {
            continue;
        }
        for meta in &target.metadata {
            let Kind::Map(entries) = &meta.kind else {
                continue;
            };
            let attr = |name: &str| {
                entries.chunks_exact(2).find_map(|pair|
                matches!(&pair[0].kind, Kind::Keyword(k) if k.namespace.is_none() && k.name == name)
                    .then_some(&pair[1].kind))
            };
            let Some(export) = attr("wasm-export") else {
                continue;
            };
            let (
                Kind::String(name),
                Kind::Symbol(var),
                Kind::List(function),
                Some(Kind::Bool(true)),
            ) = (export, &target.kind, &init.kind, attr("private"))
            else {
                return Err(error(
                    "A Wasm export requires a private function and a string name",
                ));
            };
            let Some(Kind::Vector(args)) = function.get(1).map(|f| &f.kind) else {
                return Err(error("A Wasm export requires one parameter vector"));
            };
            if !matches!(&function[0].kind, Kind::Symbol(s) if s.name == "fn")
                || args.len() > runtime_abi::MAX_FIXED as usize
                || args
                    .iter()
                    .any(|arg| matches!(&arg.kind, Kind::Symbol(s) if s.name == "&"))
            {
                return Err(error("Unsupported Wasm export signature"));
            }
            let global = env.declare_cell(phase, namespace, &var.name)?;
            let result = match attr("wasm-result") {
                None => ExportResult::Value,
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "boolean" => ExportResult::Boolean,
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "i31" => ExportResult::I31,
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "void" => ExportResult::Void,
                _ => return Err(error("Unsupported Wasm export result")),
            };
            exports.push(Export {
                result,
                name: String::from_utf16(name).map_err(|_| error("Invalid export name"))?,
                cell: if namespace == "suss.core" { env.core_link_cell(&global) } else { global },
                params: args.iter().map(|arg| {
                    if arg.metadata.iter().any(|meta| matches!(&meta.kind, Kind::Keyword(k)
                        if k.namespace.is_none() && k.name == "wasm-i32")) {
                        ValType::I32
                    } else {
                        VALUE
                    }
                }).collect(),
            });
        }
    }
    Ok(exports)
}

pub(super) struct Plan {
    pub cells: Vec<Global>,
    bindings: Vec<(Global, &'static str)>,
    exports: Vec<Export>,
}

pub(super) fn define_cells(
    cells: &[Global],
    base: u32,
    globals: &mut GlobalSection,
    exports: &mut ExportSection,
) {
    for (index, cell) in cells.iter().enumerate() {
        globals.global(
            GlobalType {
                val_type: runtime_abi::binding_cell_type(),
                mutable: false,
                shared: false,
            },
            &ConstExpr::extended([
                runtime_abi::sentinel_value(runtime_abi::NIL),
                Instruction::I32Const(0),
                runtime_abi::sentinel_value(runtime_abi::NIL),
                Instruction::StructNew(runtime_abi::BINDING),
            ]),
        );
        exports.export(&cell.import_name(), ExportKind::Global, base + index as u32);
    }
}

impl Plan {
    pub fn imports(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.bindings
            .iter()
            .map(|(_, name)| *name)
            .chain(["binding-set", "binding-get"])

    }

    pub fn initialize(
        &self,
        names: &[&str],
        cells: &[Global],
        base: u32,
        sentinels: u32,
        globals: &mut GlobalSection,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        exports: &mut ExportSection,
        code: &mut CodeSection,
    ) -> Result<StartSection, Diagnostic> {
        use Instruction::*;
        let import = |name: &str| names.binary_search(&name).expect("core import") as u32;
        let cell = |global: &Global| base + cells.binary_search(global).expect("core cell") as u32;
        let mut next_type = runtime_abi::TYPE_COUNT + types.len() - runtime_abi::prelude().len();
        let eval = names.len() as u32;
        let start_index = eval + functions.len();
        types.ty().function([], []);
        functions.function(next_type);
        let mut start = Function::new([(1, VALUE)]);
        for (public, factory) in &self.bindings {
            let link = cell(&Environment::bootstrap_link_global(public));
            if self_cell(factory) {
                start
                    .instruction(&GlobalGet(link))
                    .instruction(&runtime_abi::sentinel_value(runtime_abi::NIL))
                    .instruction(&Call(import("binding-set")));
            }
            start.instruction(&GlobalGet(cell(public)));
            if self_cell(factory) {
                start.instruction(&GlobalGet(link));
            }
            start
                .instruction(&Call(import(factory)))
                .instruction(&LocalTee(0))
                .instruction(&Call(import("binding-set")))
                .instruction(&GlobalGet(link))
                .instruction(&LocalGet(0))
                .instruction(&Call(import("binding-set")));
        }
        start.instruction(&Call(eval)).instruction(&Drop);
        // Only private, compiler-owned functions can be exported. Capture
        // their fixed entry points once at startup to avoid Var lookup on
        // every call across the host boundary.
        let first_export = base + globals.len();
        for (index, export) in self.exports.iter().enumerate() {
            globals.global(
                GlobalType {
                    val_type: ValType::Ref(RefType {
                        nullable: true,
                        heap_type: HeapType::Concrete(runtime_abi::CLOSURE),
                    }),
                    mutable: true,
                    shared: false,
                },
                &ConstExpr::ref_null(HeapType::Concrete(runtime_abi::CLOSURE)),
            );
            start.instruction(&GlobalGet(cell(&export.cell)))
                .instruction(&Call(import("binding-get")))
                .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::CLOSURE)))
                .instruction(&GlobalSet(first_export + index as u32));
        }
        start.instruction(&End);
        code.function(&start);
        for (index, export) in self.exports.iter().enumerate() {
            next_type += 1;
            let result = match export.result {
                ExportResult::Value => Some(VALUE),
                ExportResult::Void => None,
                ExportResult::Boolean | ExportResult::I31 => Some(ValType::I32),
            };
            types.ty().function(export.params.iter().copied(), result);
            exports.export(&export.name, ExportKind::Func, eval + functions.len());
            functions.function(next_type);
            let mut body = Function::new([]);
            let closure = first_export + index as u32;
            body.instruction(&GlobalGet(closure)).instruction(&RefAsNonNull);
            for (i, param) in export.params.iter().enumerate() {
                body.instruction(&LocalGet(i as u32));
                if *param == ValType::I32 {
                    // Preserve out-of-range values until the source bounds check.
                    body.instruction(&I64ExtendI32S).instruction(&StructNew(runtime_abi::LONG));
                }
            }
            body.instruction(&GlobalGet(closure))
                .instruction(&StructGet { struct_type_index: runtime_abi::CLOSURE, field_index: runtime_abi::CLOSURE_CODE })
                .instruction(&StructGet { struct_type_index: runtime_abi::CODE, field_index: runtime_abi::CODE_ENTRY + export.params.len() as u32 });
            let signature = runtime_abi::CALL + export.params.len() as u32;
            match export.result {
                ExportResult::Value => body.instruction(&ReturnCallRef(signature)),
                ExportResult::Void => body.instruction(&CallRef(signature)).instruction(&Drop),
                ExportResult::Boolean => body.instruction(&CallRef(signature))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                    .instruction(&RefEq),
                ExportResult::I31 => body.instruction(&CallRef(signature))
                    .instruction(&RefCastNonNull(HeapType::I31))
                    .instruction(&I31GetS),
            };
            body.instruction(&End);
            code.function(&body);
        }
        Ok(StartSection {
            function_index: start_index,
        })
    }
}
