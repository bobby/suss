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
    compile_selected(phase, source_cells, false)
}

/// Only synchronous worlds without host bindings can use the closed profile.
/// Keep the complete scheduler for any surviving service or adapter request.
pub(super) fn synchronous_aot(
    source_cells: &[Global],
    fragments: &[super::PreparedFragment],
) -> Result<CoreBindings, Diagnostic> {
    use wasmparser::{Parser, Payload};
    let full = || compile_with_cells(Phase::Runtime, source_cells);
    if source_cells.iter().any(scheduler_binding) {return full()}
    for fragment in fragments {
        for payload in Parser::new(0).parse_all(&fragment.wasm) {
            if let Payload::ImportSection(section) = payload.map_err(|e|error(e.to_string()))? {
                for import in section.into_imports() {
                    let import = import.map_err(|e|error(e.to_string()))?;
                    if import.module=="suss.bindings.runtime" && !import.name.contains('/')
                        && !matches!(import.name,"value-display-text"|"core-exception-info"|"core-exception-info-class") {
                        return full()
                    }
                }
                break;
            }
        }
    }
    compile_selected(Phase::Runtime, source_cells, true)
}

fn compile_selected(phase:Phase, source_cells:&[Global], synchronous:bool)->Result<CoreBindings,Diagnostic>{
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
    let mut exports = Vec::new();
    let mut ids = (0, 0);
    let mut analyze = |namespace, source: &'static str| {
        environment.enter_namespace(phase, namespace)?;
        let forms = super::memory::read_forms(source, None).map_err(|e| error(e.message))?;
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
            if namespace == "suss.internal.scheduler" {
                private_slots(&forms)?
            } else {
                Default::default()
            },
            &mut Vec::new(),
        )?;
        environment = next;
        Ok::<_, Diagnostic>(hir)
    };
    let mut init = analyze("suss.core", include_str!("stdlib/exceptions.sus"))?;
    if phase == Phase::Runtime {
        let scheduler = analyze("suss.internal.scheduler", if synchronous {
            include_str!("stdlib/synchronous-display.sus")
        } else { concat!(
            include_str!("stdlib/scheduler.sus"),
            include_str!("stdlib/task-scopes.sus"),
            include_str!("stdlib/scheduler-ownership.sus"),
            include_str!("stdlib/scheduler-service.sus"),
        ) })?;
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
    if synchronous {
        let mut needed = source_cells.iter().map(Global::import_name).collect();
        super::ir::world::referenced_cells(&ir, &mut needed);
        bindings.retain(|(global,_)| needed.contains(&global.import_name()) ||
            needed.contains(&Environment::bootstrap_link_global(global).import_name()));
        if bindings.iter().any(|(g,_)|scheduler_binding(g)) {
            return compile_with_cells(phase,source_cells)
        }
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
    let mut plan = Plan {
        bindings,
        cells,
        exports,
    };
    let wasm = super::emit::emit_module(&ir, Some(&mut plan), None)?;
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

enum ExportResult { Value, Boolean, I31, I32, Void, Args, PackedCounts, Counts(u32) }

enum ExportParam { Value, I32, Snapshot }

struct Export {
    result: ExportResult,
    name: String,
    cell: Global,
    params: Vec<ExportParam>,
}

// All field accesses in the closed scheduler source are on its own
// private types. Reject ambiguous layouts instead of guessing an offset.
// User code, including other privileged sources, keeps named access.
fn private_slots(forms: &[suss_reader::forms::Form]) -> Result<super::hir::PrivateLayout, Diagnostic> {
    use suss_reader::forms::Kind;
    let mut slots = super::hir::PrivateLayout::default();
    for form in forms {
        let Kind::List(items) = &form.kind else { continue };
        if !matches!(items.first().map(|f| &f.kind), Some(Kind::Symbol(s)) if s.name == "deftype") {
            continue;
        }
        let Some(Kind::Vector(fields)) = items.get(2).map(|f| &f.kind) else {
            return Err(error("Expected scheduler fields"));
        };
        let Kind::Symbol(ty) = &items[1].kind else { return Err(error("Expected private type")) };
        slots.constructors.insert(ty.name.clone(), fields.len());
        for (slot, field) in fields.iter().enumerate() {
            let Kind::Symbol(name) = &field.kind else { return Err(error("Expected field name")) };
            let layout = (slot, super::hir::Analyzer::field_mutable(field)?);
            if slots.fields.insert(name.name.clone(), layout).is_some_and(|old| old != layout) {
                return Err(error(format!("Ambiguous scheduler field {}", name.name)));
            }
        }
    }
    Ok(slots)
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
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "counts" => ExportResult::Counts(2),
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "packed-counts" => ExportResult::PackedCounts,
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "invocation-counts" => ExportResult::Counts(3),
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "i32" => ExportResult::I32,
                Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "args" => ExportResult::Args,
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
                    let has = |name: &str| arg.metadata.iter().any(|meta| matches!(&meta.kind,
                        Kind::Keyword(k) if k.namespace.is_none() && k.name == name));
                    if has("wasm-i32") { ExportParam::I32 }
                    else if has("wasm-snapshot") { ExportParam::Snapshot }
                    else { ExportParam::Value }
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

fn scheduler_binding(global: &Global) -> bool {
    global.phase() == Phase::Runtime && global.namespace() == "suss.internal.async"
}

impl Plan {
    pub fn imports(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.bindings
            .iter()
            .filter(|(global, _)| !scheduler_binding(global))
            .map(|(_, name)| *name)
            .chain(["binding-set", "binding-get"])
            .chain(self.exports.iter().any(|e| e.params.iter().any(|p| matches!(p, ExportParam::Snapshot)))
                .then_some("async-snapshot-check"))
            .chain(self.exports.iter().any(|e| matches!(e.result, ExportResult::I32))
                .then_some("number-unbox"))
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
            if scheduler_binding(public) { continue; }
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
        for (public, _) in self.bindings.iter().filter(|(global, _)| scheduler_binding(global)) {
            let name = format!("source-{}", public.name());
            let source = cells.iter().find(|g| g.namespace() == "suss.internal.scheduler" && g.name() == name)
                .ok_or_else(|| error(format!("Missing scheduler adapter {name}")))?;
            start.instruction(&GlobalGet(cell(public)))
                .instruction(&GlobalGet(cell(source)))
                .instruction(&Call(import("binding-get")))
                .instruction(&LocalTee(0))
                .instruction(&Call(import("binding-set")))
                .instruction(&GlobalGet(cell(&Environment::bootstrap_link_global(public))))
                .instruction(&LocalGet(0))
                .instruction(&Call(import("binding-set")));
        }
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
            let result: &[ValType] = match export.result {
                ExportResult::Value | ExportResult::Args => &[VALUE],
                ExportResult::Void => &[],
                ExportResult::PackedCounts => &[ValType::I64],
                ExportResult::Counts(n) => &[ValType::I32; 3][..n as usize],
                ExportResult::Boolean | ExportResult::I31 | ExportResult::I32 => &[ValType::I32],
            };
            types.ty().function(export.params.iter().map(|p| match p {
                ExportParam::I32 => ValType::I32,
                ExportParam::Snapshot | ExportParam::Value => VALUE,
            }), result.iter().copied());
            exports.export(&export.name, ExportKind::Func, eval + functions.len());
            functions.function(next_type);
            let mut body = Function::new_with_locals_types(
                matches!(export.result, ExportResult::Counts(_) | ExportResult::PackedCounts).then_some(VALUE));
            let closure = first_export + index as u32;
            body.instruction(&GlobalGet(closure)).instruction(&RefAsNonNull);
            for (i, param) in export.params.iter().enumerate() {
                body.instruction(&LocalGet(i as u32));
                match param {
                    ExportParam::Value => {}
                    ExportParam::Snapshot => {
                        body.instruction(&Call(import("async-snapshot-check")))
                            .instruction(&LocalGet(i as u32))
                            .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)))
                            .instruction(&I32Const(0)).instruction(&RefI31)
                            .instruction(&StructNew(runtime_abi::PACKED));
                    }
                    ExportParam::I32 => {
                        // Preserve all 32 bits until the source bounds check.
                        body.instruction(&I64ExtendI32S).instruction(&StructNew(runtime_abi::LONG));
                    }
                }
            }
            body.instruction(&GlobalGet(closure))
                .instruction(&StructGet { struct_type_index: runtime_abi::CLOSURE, field_index: runtime_abi::CLOSURE_CODE })
                .instruction(&StructGet { struct_type_index: runtime_abi::CODE, field_index: runtime_abi::CODE_ENTRY + export.params.len() as u32 });
            let signature = runtime_abi::CALL + export.params.len() as u32;
            match export.result {
                ExportResult::Value => body.instruction(&ReturnCallRef(signature)),
                ExportResult::Counts(_) | ExportResult::PackedCounts => {
                    let n = match export.result { ExportResult::Counts(n) => n, _ => 2 };
                    let temp = export.params.len() as u32;
                    body.instruction(&CallRef(signature))
                        .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                        .instruction(&StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 })
                        .instruction(&LocalSet(temp));
                    for i in 0..n {
                        body.instruction(&LocalGet(temp))
                            .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)))
                            .instruction(&I32Const(i as i32)).instruction(&ArrayGet(runtime_abi::ARGS))
                            .instruction(&RefCastNonNull(HeapType::I31)).instruction(&I31GetU);
                        if matches!(export.result, ExportResult::PackedCounts) {
                            body.instruction(&I64ExtendI32U);
                            if i == 0 {
                                body.instruction(&I64Const(32)).instruction(&I64Shl);
                            } else {
                                body.instruction(&I64Or);
                            }
                        }
                    }
                    &mut body
                }
                ExportResult::Args => body.instruction(&CallRef(signature))
                    .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                    .instruction(&StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 }),
                ExportResult::Void => body.instruction(&CallRef(signature)).instruction(&Drop),
                ExportResult::Boolean => body.instruction(&CallRef(signature))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                    .instruction(&RefEq),
                ExportResult::I32 => body.instruction(&CallRef(signature))
                    .instruction(&Call(import("number-unbox")))
                    .instruction(&I32TruncF64S),
                ExportResult::I31 => body.instruction(&CallRef(signature))
                    .instruction(&RefCastNonNull(HeapType::I31))
                    .instruction(&I31GetU),
            };
            body.instruction(&End);
            code.function(&body);
        }
        Ok(StartSection {
            function_index: start_index,
        })
    }
}
