//! Explicit values, blocks and edge parameters. Verification precedes emission.
pub use verify::{verify, verify_metered};
use verify::*;
mod verify;
pub mod liveness;
mod escape;
mod once;
mod aggregates;
pub mod r#async;
use super::{
    hir::{
        arithmetic_type, Arithmetic, ArrayOperation, BindingId, Bitwise, Comparison, Expression,
        Hir, Literal, LoopId, Nominal, Type,
    },
    resolve::Global,
    Diagnostic,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueId(pub usize);
#[derive(Debug, Clone)]
pub struct Value {
    pub ty: Type,
    pub span: Range<usize>,
}
#[derive(Debug, Clone)]
pub enum Operation {
    /// Set capture `index` of the running once closure to nil, after its last
    /// use on this path (#660). Its value stays in the function's local.
    ClearCapture { index: usize },
    /// An evaluated future operand. Its result exists only on successful resume;
    /// continuation normalization removes this instruction at a state boundary.
    Await { future: ValueId },
    MakeFuture { body: Box<FutureBody>, captures: Vec<ValueId> },
    /// Compiled region entry. Exceptional successors are represented by latent
    /// CFG branches; emission always enters the body on the normal path.
    RegionPush { handler: Option<usize>, cleanup: Option<usize>, end: usize, dynamic: Vec<ValueId> },
    RegionExit { value: ValueId, cleanup: bool },
    RegionValue,
    AsyncDynamicEnter { roots: bool, globals: Vec<Global>, operands: Vec<ValueId> },
    Bitwise {
        operation: Bitwise,
        arguments: Vec<ValueId>,
    },
    Comparison {
        operation: Comparison,
        arguments: Vec<ValueId>,
    },
    Array {
        operation: ArrayOperation,
        arguments: Vec<ValueId>,
    },
    /// Nil or internal undefined, applied to one already evaluated value.
    NilTest(ValueId),
    /// Snapshot operands, initializer operands and compiled body, in that order.
    DynamicScope {
        roots: bool,
        globals: Vec<Global>,
        operands: Vec<ValueId>,
    },
    /// Evaluated compiled regions, in body/handler/cleanup order.
    Try {
        regions: [ValueId; 3],
    },
    Nominal {
        operation: Nominal,
        arguments: Vec<ValueId>,
    },
    Literal(Literal),
    GlobalRead(Global),
    GlobalCell(Global),
    GlobalBound(Global),
    /// Publish only an already evaluated value; result is that same dynamic value.
    GlobalWrite {
        global: Global,
        value: ValueId,
    },
    MakeClosure {
        body: Box<ClosureBody>,
        captures: Vec<ValueId>,
    },
    MakeGeneralClosure {
        body: Box<GeneralClosureBody>,
        captures: Vec<ValueId>,
    },
    /// Callee is the first operand; all arguments are already evaluated values.
    Call {
        operands: Vec<ValueId>,
        /// Known entry layout, guarded against arbitrary var replacements.
        primitive: Option<super::primitive::Shape>,
    },
    Arithmetic {
        operator: Arithmetic,
        arguments: Vec<ValueId>,
        /// JavaScript coercion for shipped core; checked Numbers otherwise.
        coercing: bool,
        /// A source numeric overload, never inferred from physical storage.
        primitive_overload: bool,
    },
}
#[derive(Debug, Clone)]
pub struct Instruction {
    /// Identity of an immutable source constant's allocation site. IR cloning
    /// (including closure inlining and continuation splitting) preserves it.
    /// This is compiler-local lifetime information, never serialized authority.
    pub literal_site: Option<std::sync::Arc<()>>,
    pub result: ValueId,
    pub operation: Operation,
    pub span: Range<usize>,
}
#[derive(Debug, Clone)]
pub enum Terminator {
    Throw(ValueId),
    Return(ValueId),
    Jump {
        target: usize,
        arguments: Vec<ValueId>,
    },
    Branch {
        condition: ValueId,
        consequent: usize,
        alternative: usize,
    },
}
#[derive(Debug, Clone)]
pub struct Block {
    pub parameters: Vec<ValueId>,
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
}
pub struct Function {
    pub values: Vec<Value>,
    pub blocks: Vec<Block>,
    pub span: Range<usize>,
}
impl Clone for Function {
    fn clone(&self) -> Self {
        stacker::maybe_grow(64 * 1024, 1024 * 1024, || Self {
            values: self.values.clone(), blocks: self.blocks.clone(), span: self.span.clone(),
        })
    }
}
impl Drop for Function {
    fn drop(&mut self) {
        fn detach(blocks: Vec<Block>, pending: &mut Vec<Function>) {
            for block in blocks {
                for instruction in block.instructions {
                    match instruction.operation {
                        Operation::MakeClosure { body, .. } => pending.push(body.function),
                        Operation::MakeFuture { body, .. } => pending.push(body.continuation.function),
                        Operation::MakeGeneralClosure { body, .. } => {
                            pending.extend(body.methods.into_iter().map(|method| method.function));
                        }
                        _ => {}
                    }
                }
            }
        }
        if self.blocks.is_empty() { return; }
        let mut pending = Vec::new();
        detach(std::mem::take(&mut self.blocks), &mut pending);
        while let Some(mut function) = pending.pop() {
            detach(std::mem::take(&mut function.blocks), &mut pending);
        }
    }
}
impl std::fmt::Debug for Function {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
            f.debug_struct("Function").field("values", &self.values)
                .field("blocks", &self.blocks).field("span", &self.span).finish()
        })
    }
}
#[derive(Debug, Clone)]
pub struct FutureBody {
    pub capture_types: Vec<Type>,
    pub continuation: r#async::Continuation,
}
#[derive(Debug, Clone)]
pub struct ClosureBody {
    pub display_name: Option<Vec<u16>>,
    /// The name Clojure's arity error reports, such as `user/f` (ADR-0004).
    pub arity_name: Option<Vec<u16>>,
    pub variadic: bool,
    pub capture_types: Vec<Type>,
    pub arity: usize,
    /// The raw entry, when source parameters or the return have primitive tags.
    pub primitive: Option<super::primitive::Signature>,
    pub function: Function,
    /// A `^:once` fn: its body clears captures with `ClearCapture` (#660).
    pub once: bool,
}
#[derive(Debug, Clone)]
pub struct GeneralClosureBody {
    pub display_name: Option<Vec<u16>>,
    pub arity_name: Option<Vec<u16>>,
    pub capture_types: Vec<Type>,
    pub methods: Vec<ClosureBody>,
    pub self_capture: bool,
    pub rest_class: Option<Global>,
}
type SymbolicNumberSites = HashMap<u64, std::sync::Arc<()>>;

/// A once fn body's clear sites over its clearable captures, by capture index.
fn once_sites(body: &Hir, captures: &[BindingId], once: &super::hir::Once) -> HashMap<usize, Vec<usize>> {
    let clearable = captures.iter().enumerate()
        .filter(|(_, id)| !once.kept.contains(id))
        .map(|(index, id)| (*id, index)).collect();
    once::clear_sites(body, &clearable)
}

#[derive(Clone, Copy)]
enum LiteralPool {
    NewFunction,
    EnclosingFunction,
}

struct Lowerer<'a> {
    suspendable: bool,
    function: Function,
    current: usize,
    bindings: HashMap<BindingId, ValueId>,
    recursive: HashMap<BindingId, (ValueId, usize)>,
    callables: HashMap<ValueId, super::primitive::Shape>,
    closures: HashSet<ValueId>,
    /// Symbolic reader doubles share objects only within this original function.
    symbolic_number_sites: SymbolicNumberSites,
    targets: HashMap<LoopId, (usize, usize)>,
    /// In a once fn's body, the captures to clear after each HIR node (#660).
    clear_sites: HashMap<usize, Vec<usize>>,
    meter: &'a mut dyn FnMut(u64) -> Result<(), Diagnostic>,
}
impl<'a> Lowerer<'a> {
    fn new(
        span: Range<usize>,
        meter: &'a mut dyn FnMut(u64) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        lower_charge(meter, 6, &span)?;
        let mut lowerer = Self {
            suspendable: false,
            function: Function {
                values: Vec::new(),
                blocks: Vec::new(),
                span,
            },
            current: 0,
            bindings: HashMap::new(),
            recursive: HashMap::new(),
            callables: HashMap::new(),
            closures: HashSet::new(),
            symbolic_number_sites: HashMap::new(),
            targets: HashMap::new(),
            clear_sites: HashMap::new(),
            meter,
        };
        lowerer.function.blocks.push(Block {
            parameters: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(ValueId(usize::MAX)),
        });
        Ok(lowerer)
    }
    fn parameter(&mut self, id: BindingId, ty: Type, span: Range<usize>) -> Result<(), Diagnostic> {
        self.charge(2, &span)?;
        let value = self.value(ty, span.clone())?;
        if self.bindings.insert(id, value).is_some() {
            return Err(Diagnostic {
                span,
                message: "HIR capture/parameter identity defined twice".into(),
            });
        }
        self.function.blocks[0].parameters.push(value);
        Ok(())
    }
    fn finish(self, hir: &Hir) -> Result<Function, Diagnostic> {
        self.finish_with_sites(hir).map(|(function, _)| function)
    }
    fn finish_with_sites(mut self, hir: &Hir) -> Result<(Function, SymbolicNumberSites), Diagnostic> {
        let value = self.expression(hir)?;
        if let Some(value) = value {
            self.charge(1, &hir.span)?;
            self.function.blocks[self.current].terminator = Terminator::Return(value);
        }
        Ok((self.function, self.symbolic_number_sites))
    }
    fn value(&mut self, ty: Type, span: Range<usize>) -> Result<ValueId, Diagnostic> {
        self.charge(1, &span)?;
        let id = ValueId(self.function.values.len());
        self.function.values.push(Value { ty, span });
        Ok(id)
    }
    fn block(&mut self, parameters: Vec<ValueId>) -> Result<usize, Diagnostic> {
        self.charge(1usize.saturating_add(parameters.len()), &self.function.span.clone())?;
        let id = self.function.blocks.len();
        self.function.blocks.push(Block {
            parameters,
            instructions: Vec::new(),
            terminator: Terminator::Return(ValueId(usize::MAX)),
        });
        Ok(id)
    }
    fn charge(&mut self, work: usize, span: &Range<usize>) -> Result<(), Diagnostic> {
        lower_charge(self.meter, work, span)
    }
    fn clone_global(&mut self, global: &Global, span: &Range<usize>) -> Result<Global, Diagnostic> {
        self.charge(
            1usize
                .saturating_add(global.namespace().len())
                .saturating_add(global.name().len()),
            span,
        )?;
        Ok(global.clone())
    }
    /// Also store a shipped core definition in its direct-link cell.
    fn write_link(&mut self, linked: &Option<Global>, value: ValueId, span: &Range<usize>) -> Result<(), Diagnostic> {
        if let Some(linked) = linked {
            let global = self.clone_global(linked, span)?;
            self.emit(Operation::GlobalWrite { global, value }, Type::Value, span.clone())?;
        }
        Ok(())
    }
    fn display_name(&mut self, hir: &Hir) -> Result<Option<Vec<u16>>, Diagnostic> {
        if let Some(scope) = hir
            .source
            .as_ref()
            .and_then(|source| source.callable.as_ref())
            .and_then(|callable| callable.name.as_ref())
        {
            // Munging can expand one source character into a longer spelling
            // (for example, `-` becomes `_`). Charge an upper bound before the
            // helper allocates its intermediate strings and UTF-16 result.
            let expansion = |bytes: usize| bytes.saturating_mul(16);
            self.charge(expansion(scope.namespace.len()), &hir.span)?;
            for parent in scope.parents.iter().chain(std::iter::once(scope)) {
                self.charge(1, &hir.span)?;
                if let suss_reader::forms::Kind::Symbol(symbol) = &parent.declaration.kind {
                    self.charge(expansion(symbol.name.len()), &hir.span)?;
                    if let Some(namespace) = &symbol.namespace {
                        self.charge(expansion(namespace.len()), &hir.span)?;
                    }
                }
            }
        }
        Ok(super::function_names::display_name(hir))
    }
    fn emit(&mut self, operation: Operation, ty: Type, span: Range<usize>) -> Result<ValueId, Diagnostic> {
        self.charge(1usize.saturating_add(operands(&operation).len()), &span)?;
        let result = self.value(ty, span.clone())?;
        if matches!(&operation, Operation::MakeClosure { .. } | Operation::MakeGeneralClosure { .. }) {
            self.charge(1, &span)?;
            self.closures.insert(result);
        }
        let signatures: Vec<_> = match &operation {
            Operation::MakeClosure { body, .. } => body.primitive.iter().map(|signature| (false, signature)).collect(),
            Operation::MakeGeneralClosure { body, .. } => body.methods.iter().filter(|method| !method.variadic).filter_map(|method|
                method.primitive.as_ref().map(|signature| (method.variadic, signature))).collect(),
            _ => Vec::new(),
        };
        if !signatures.is_empty() {
            self.charge(signatures.iter().map(|(_, signature)| signature.parameters.len() + 1).sum(), &span)?;
            let mut methods = signatures.into_iter().map(|(variadic, signature)|
                super::primitive::Method { variadic, signature: signature.clone() }).collect::<Vec<_>>();
            methods.sort_by_key(|method| (method.signature.parameters.len(), method.variadic));
            self.callables.insert(result, super::primitive::Shape(methods));
        }
        self.function.blocks[self.current]
            .instructions
            .push(Instruction {
                literal_site: None,
                result,
                operation,
                span,
            });
        Ok(result)
    }
    fn literal(&mut self, value: Literal, span: Range<usize>) -> Result<ValueId, Diagnostic> {
        let ty = value.ty();
        self.emit(Operation::Literal(value), ty, span)
    }
    fn closure(
        &mut self, hir: &Hir, parameters: &[super::hir::Parameter],
        captures: &[BindingId], body: &Hir, once: Option<&super::hir::Once>, pool: LiteralPool,
    ) -> Result<ValueId, Diagnostic> {
        self.charge(captures.len().saturating_mul(2), &hir.span)?;
        let mut captured = Vec::new();
        let mut capture_types = Vec::new();
        let mut inner_parameters = Vec::with_capacity(captures.len() + parameters.len());
        for id in captures {
            let value = self.recursive.get(id).map(|(group, _)| *group).or_else(|| self.bindings.get(id).copied()).ok_or_else(|| Diagnostic {
                span: hir.span.clone(),
                message: "Undefined HIR capture".into(),
            })?;
            // A capture a once fn clears may later be nil (#660).
            let ty = if once.is_some_and(|once| !once.kept.contains(id)) { Type::Value }
                else { self.function.values[value.0].ty };
            captured.push(value);
            capture_types.push(ty);
            inner_parameters.push((*id, ty, hir.span.clone()));
        }
        for parameter in parameters {
            inner_parameters.push((parameter.id, Type::Value, parameter.span.clone()));
        }
        let inherited = matches!(pool, LiteralPool::EnclosingFunction)
            .then(|| std::mem::take(&mut self.symbolic_number_sites));
        let mut inner = Lowerer::new(body.span.clone(), &mut *self.meter)?;
        if let Some(sites) = inherited { inner.symbolic_number_sites = sites; }
        if let Some(once) = once { inner.clear_sites = once_sites(body, captures, once); }
        for (id, ty, span) in inner_parameters {
            inner.parameter(id, ty, span)?;
            if let Some((_, slot)) = self.recursive.get(&id) {
                inner.recursive.insert(id, (inner.bindings[&id], *slot));
            }
        }
        let (function, sites) = inner.finish_with_sites(body)?;
        if matches!(pool, LiteralPool::EnclosingFunction) {
            self.symbolic_number_sites = sites;
        }
        let display_name = self.display_name(hir)?;
        let primitive = super::primitive::signature(parameters, body, &mut *self.meter)?;
        self.emit(
            Operation::MakeClosure {
                body: Box::new(ClosureBody {
                    display_name,
                    arity_name: super::function_names::arity_name(hir),
                    variadic: false,
                    capture_types,
                    arity: parameters.len(),
                    primitive,
                    function,
                    once: once.is_some(),
                }),
                captures: captured,
            },
            Type::Closure(parameters.len()),
            hir.span.clone(),
        )
    }
    fn expression(&mut self, hir: &Hir) -> Result<Option<ValueId>, Diagnostic> {
        self.expression_in(hir, LiteralPool::NewFunction)
    }
    fn expression_in(&mut self, hir: &Hir, pool: LiteralPool) -> Result<Option<ValueId>, Diagnostic> {
        self.charge(expression_preallocation_work(hir), &hir.span)?;
        let value = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || self.expression_inner(hir, pool))?;
        if value.is_some() && let Some(indices) = self.clear_sites.get(&(hir as *const Hir as usize)).cloned() {
            for index in indices {
                self.emit(Operation::ClearCapture { index }, Type::Nil, hir.span.clone())?;
            }
        }
        Ok(value)
    }
    fn expression_inner(&mut self, hir: &Hir, pool: LiteralPool) -> Result<Option<ValueId>, Diagnostic> {
        // Divergent operands stop lowering following effects, including publication.
        macro_rules! operand {
            ($value:expr) => {
                match self.expression($value)? {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }

        // These are compiler-created control regions, not source function
        // definitions. Their constants belong to the enclosing function.
        macro_rules! region {
            ($value:expr) => {
                match self.expression_in($value, LiteralPool::EnclosingFunction)? {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }

        Ok(Some(match &*hir.kind {
            Expression::Await { value } if self.suspendable => {
                let future = operand!(value);
                self.emit(Operation::Await { future }, Type::Value, hir.span.clone())?
            }
            Expression::Future { captures, body } => {
                let mut captured = Vec::new();
                let mut typed = Vec::new();
                for id in captures {
                    let value = self.recursive.get(id).map(|(group, _)| *group).or_else(|| self.bindings.get(id).copied()).ok_or_else(|| Diagnostic {
                        span: hir.span.clone(), message: "Undefined HIR future capture".into(),
                    })?;
                    captured.push(value);
                    typed.push((*id, self.function.values[value.0].ty));
                }
                let continuation =
                    r#async::lower_recursive_metered(body, &typed, &self.recursive, &mut *self.meter)?;
                self.emit(Operation::MakeFuture {
                    body: Box::new(FutureBody {
                        capture_types: typed.iter().map(|(_, ty)| *ty).collect(), continuation,
                    }), captures: captured,
                }, Type::Value, hir.span.clone())?
            }
            Expression::AsyncTry { body, handler, cleanup, payload } if self.suspendable => {
                return self.async_region(hir, body, handler.as_deref(), cleanup.as_deref(), payload.as_ref(), Vec::new());
            }
            Expression::AsyncDynamicScope { roots, bindings, body } if self.suspendable => {
                // Initializers run in the existing frame. Save its selected
                // values afterward so cleanup preserves initializer effects,
                // including effects before an initializer suspends.
                let mut values = Vec::new();
                for (_, value) in bindings { values.push(operand!(value)); }
                let mut globals = Vec::new();
                let mut operands = Vec::new();
                for (global, _) in bindings {
                    globals.push(self.clone_global(global, &hir.span)?);
                    let global = self.clone_global(global, &hir.span)?;
                    let cell = self.emit(Operation::GlobalCell(global), Type::Value, hir.span.clone())?;
                    operands.push(if *roots { self.literal(Literal::Nil, hir.span.clone())? } else { self.emit(Operation::Nominal { operation: Nominal::BindingSnapshot, arguments: vec![cell] }, Type::Value, hir.span.clone())? });
                }
                operands.extend(values);
                let frame = self.emit(Operation::AsyncDynamicEnter { roots: *roots, globals, operands }, Type::Value, hir.span.clone())?;
                return self.async_region(hir, body, None, None, None, vec![frame]);
            }
            Expression::Await { .. }
            | Expression::AsyncTry { .. } | Expression::AsyncDynamicScope { .. } => {
                return Err(Diagnostic { span: hir.span.clone(),
                    message: "Async continuation lowering is not implemented".into() });
            }
            Expression::Assign { global, value, linked } => {
                let value = operand!(value);
                let global = self.clone_global(global, &hir.span)?;
                let written = self.emit(
                    Operation::GlobalWrite {
                        global,
                        value,
                    },
                    Type::Value,
                    hir.span.clone(),
                )?;
                self.write_link(linked, written, &hir.span)?;
                written
            }
            Expression::DynamicScope { roots, bindings, body } => {
                // Clojure evaluates every initializer before installing the
                // frame. Snapshot after those effects, not before them.
                let mut values = Vec::new();
                for (_, value) in bindings { values.push(operand!(value)); }
                let globals = bindings
                    .iter()
                    .map(|(global, _)| self.clone_global(global, &hir.span))
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let mut operands = globals
                    .iter()
                    .map(|global| {
                        let global = self.clone_global(global, &hir.span)?;
                        // Saving a frame is not a source read of the binding:
                        // an overridden deferred value must remain unforced.
                        let cell = self.emit(Operation::GlobalCell(global), Type::Value, hir.span.clone())?;
                        if *roots { self.literal(Literal::Nil, hir.span.clone()) } else {
                            self.emit(Operation::Nominal { operation: Nominal::BindingSnapshot, arguments: vec![cell] }, Type::Value, hir.span.clone())
                        }
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                operands.extend(values);
                // with-redefs introduces a source function; thread binding
                // remains a control region of the enclosing source function.
                operands.push(if *roots { operand!(body) } else { region!(body) });
                self.emit(
                    Operation::DynamicScope { roots: *roots, globals, operands },
                    Type::Value,
                    hir.span.clone(),
                )?
            }
            Expression::Throw(value) => {
                let value = operand!(value);
                self.function.blocks[self.current].terminator = Terminator::Throw(value);
                return Ok(None);
            }
            Expression::Try { regions } => {
                let regions = [
                    region!(&regions[0]),
                    region!(&regions[1]),
                    region!(&regions[2]),
                ];
                self.emit(Operation::Try { regions }, Type::Value, hir.span.clone())?
            }
            Expression::Literal(value) => {
                let result = self.literal(value.clone(), hir.span.clone())?;
                if matches!(value, Literal::ObjectNumber(_) | Literal::BigInt { .. } | Literal::Ratio { .. } | Literal::Decimal { .. }) {
                    self.charge(1, &hir.span)?;
                    let site = if let Literal::ObjectNumber(number) = value && !number.is_finite() {
                        self.symbolic_number_sites.entry(number.to_bits()).or_insert_with(|| std::sync::Arc::new(())).clone()
                    } else { std::sync::Arc::new(()) };
                    self.function.blocks[self.current].instructions.last_mut()
                        .expect("just emitted a source literal").literal_site = Some(site);
                }
                result
            },
            Expression::GlobalCell(global) => {
                if hir.ty != Type::Value {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid cell-reference HIR type".into(),
                    });
                }
                let global = self.clone_global(global, &hir.span)?;
                self.emit(
                    Operation::GlobalCell(global),
                    Type::Value,
                    hir.span.clone(),
                )?
            }
            Expression::Global(global) => {
                let global = self.clone_global(global, &hir.span)?;
                self.emit(
                    Operation::GlobalRead(global),
                    Type::Value,
                    hir.span.clone(),
                )?
            }
            Expression::GlobalOrFallback { global, fallback } => {
                let global_cell = self.clone_global(global, &hir.span)?;
                let condition = self.emit(Operation::GlobalBound(global_cell), Type::Bool, hir.span.clone())?;
                let result = self.value(Type::Value, hir.span.clone())?;
                let bound = self.block(Vec::new())?;
                let unbound = self.block(Vec::new())?;
                let join = self.block(vec![result])?;
                self.function.blocks[self.current].terminator = Terminator::Branch {
                    condition, consequent: bound, alternative: unbound,
                };
                for (block, cell) in [(bound, global), (unbound, fallback)] {
                    self.current = block;
                    let cell = self.clone_global(cell, &hir.span)?;
                    let value = self.emit(Operation::GlobalRead(cell), Type::Value, hir.span.clone())?;
                    self.function.blocks[self.current].terminator = Terminator::Jump { target: join, arguments: vec![value] };
                }
                self.current = join;
                result
            }
            Expression::Definition {
                compiler_root,
                global,
                result: var,
                initializer,
                once,
                linked,
                constant,
                ..
            } => {
                // Record execution independently of initialization. Native eval
                // also admits Vars during analysis, including untaken defs.
                if var.is_some() {
                    let declared = self.clone_global(global, &hir.span)?;
                    let cell = self.emit(Operation::GlobalCell(declared), Type::Value, hir.span.clone())?;
                    self.emit(Operation::Bitwise {
                        operation: super::hir::Bitwise::DeclareBinding,
                        arguments: vec![cell],
                    }, Type::Value, hir.span.clone())?;
                }
                if let Some(initializer) = initializer {
                    if *once {
                        let global_for_test = self.clone_global(global, &hir.span)?;
                        let condition = self.emit(
                            Operation::GlobalBound(global_for_test),
                            Type::Bool,
                            hir.span.clone(),
                        )?;
                        let result = self.value(Type::Value, hir.span.clone())?;
                        let bound = self.block(Vec::new())?;
                        let unbound = self.block(Vec::new())?;
                        let join = self.block(vec![result])?;
                        self.function.blocks[self.current].terminator = Terminator::Branch {
                            condition,
                            consequent: bound,
                            alternative: unbound,
                        };
                        self.current = bound;
                        let nil = self.literal(Literal::Nil, hir.span.clone())?;
                        self.function.blocks[self.current].terminator = Terminator::Jump {
                            target: join,
                            arguments: vec![nil],
                        };
                        self.current = unbound;
                        if let Some(value) = self.expression(initializer)? {
                            let global_for_write = self.clone_global(global, &hir.span)?;
                            let cell = self.emit(Operation::GlobalCell(global_for_write), Type::Value, hir.span.clone())?;
                            let value = self.emit(
                                Operation::Nominal {
                                    operation: if *compiler_root { Nominal::BindingRootDefine } else { Nominal::BindingRootSet },
                                    arguments: vec![cell, value],
                                },
                                Type::Value,
                                hir.span.clone(),
                            )?;
                            self.write_link(linked, value, &hir.span)?;
                            self.write_link(constant, value, &hir.span)?;
                            let value = if let Some(var) = var { operand!(var) } else { value };
                            self.function.blocks[self.current].terminator = Terminator::Jump {
                                target: join,
                                arguments: vec![value],
                            };
                        }
                        self.current = join;
                        result
                    } else {
                        let value = operand!(initializer);
                        let global = self.clone_global(global, &hir.span)?;
                        let cell = self.emit(Operation::GlobalCell(global), Type::Value, hir.span.clone())?;
                        let written = self.emit(
                            Operation::Nominal {
                                operation: if *compiler_root { Nominal::BindingRootDefine } else { Nominal::BindingRootSet },
                                arguments: vec![cell, value],
                            },
                            Type::Value,
                            hir.span.clone(),
                        )?;
                        self.write_link(linked, written, &hir.span)?;
                        self.write_link(constant, written, &hir.span)?;
                        if let Some(var) = var { operand!(var) } else { written }
                    }
                } else {
                    // A declaration does not reset an existing cell or bind an unbound one.
                    if *once {
                        return Err(Diagnostic {
                            span: hir.span.clone(),
                            message: "HIR defonce requires initializer".into(),
                        });
                    }
                    if let Some(var) = var { operand!(var) } else { self.literal(Literal::Nil, hir.span.clone())? }
                }
            }
            Expression::Local(id) => {
                if let Some((group, slot)) = self.recursive.get(id).copied() {
                    let index = self.literal(Literal::Long(slot as i64), hir.span.clone())?;
                    self.emit(Operation::Array { operation: ArrayOperation::Get, arguments: vec![group, index] }, Type::Value, hir.span.clone())?
                } else {
                    *self.bindings.get(id).ok_or_else(|| Diagnostic {
                        span: hir.span.clone(), message: "HIR references an undefined binding".into(),
                    })?
                }
            },
            Expression::Call { callee, arguments } => {
                let mut primitive = super::primitive::call_shape(hir, callee, &mut *self.meter)?;
                let mut operands = vec![operand!(callee)];
                // JVM casts a Class callee to IFn before evaluating arguments.
                // Keep the original SSA callee so primitive/call-shape facts survive.
                if !self.closures.contains(&operands[0]) {
                    self.emit(Operation::Nominal {
                        operation: Nominal::CheckNumericCallee,
                        arguments: vec![operands[0]],
                    }, Type::Value, callee.span.clone())?;
                }
                for argument in arguments {
                    operands.push(operand!(argument));
                }
                if primitive.is_none() && let Some(shape) = self.callables.get(&operands[0]) {
                    lower_charge(&mut *self.meter, shape.0.iter().map(|method| method.signature.parameters.len() + 1).sum(), &hir.span)?;
                    primitive = Some(shape.clone());
                }
                self.emit(Operation::Call { operands, primitive }, Type::Value, hir.span.clone())?
            }
            Expression::Function { parameters, captures, body, once } => {
                self.closure(hir, parameters, captures, body, once.as_ref(), pool)?
            }
            Expression::GeneralFunction {
                methods,
                captures,
                self_binding,
                rest_class,
                once,
            } => {
                self.charge(captures.len().saturating_mul(2), &hir.span)?;
                let mut captured = Vec::new();
                let mut capture_types = Vec::new();
                for id in captures {
                    let value = self.recursive.get(id).map(|(group, _)| *group).or_else(|| self.bindings.get(id).copied()).ok_or_else(|| Diagnostic {
                        span: hir.span.clone(),
                        message: "Undefined HIR capture".into(),
                    })?;
                    captured.push(value);
                    // A capture a once fn clears may later be nil (#660).
                    capture_types.push(if once.as_ref().is_some_and(|once| !once.kept.contains(id)) { Type::Value }
                        else { self.function.values[value.0].ty });
                }
                self.charge(methods.len(), &hir.span)?;
                let mut lowered = Vec::new();
                // Clojure's original function owns the symbolic constant pool
                // across all its methods. Nested function definitions start
                // their own pools; ordinary literal occurrences stay distinct.
                let mut symbolic_number_sites = HashMap::new();
                for method in methods {
                    self.charge(
                        captures
                            .len()
                            .saturating_add(method.parameters.len())
                            .saturating_add(usize::from(self_binding.is_some())),
                        &method.body.span,
                    )?;
                    let primitive = super::primitive::signature(&method.parameters, &method.body, &mut *self.meter)?;
                    let mut inner =
                        Lowerer::new(method.body.span.clone(), &mut *self.meter)?;
                    inner.symbolic_number_sites = symbolic_number_sites;
                    if let Some(once) = once { inner.clear_sites = once_sites(&method.body, captures, once); }
                    for (id, ty) in captures.iter().zip(&capture_types) {
                        inner.parameter(*id, *ty, hir.span.clone())?;
                        if let Some((_, slot)) = self.recursive.get(id) {
                            inner.recursive.insert(*id, (inner.bindings[id], *slot));
                        }
                    }
                    inner.charge(capture_types.len(), &method.body.span)?;
                    let mut environment_types = capture_types.clone();
                    if let Some(parameter) = self_binding {
                        inner.parameter(parameter.id, Type::Value, parameter.span.clone())?;
                        environment_types.push(Type::Value);
                    }
                    for parameter in &method.parameters {
                        inner.parameter(parameter.id, Type::Value, parameter.span.clone())?;
                    }
                    let (function, sites) = inner.finish_with_sites(&method.body)?;
                    symbolic_number_sites = sites;
                    lowered.push(ClosureBody {
                        display_name: None,
                        arity_name: None,
                        variadic: method.variadic,
                        capture_types: environment_types,
                        arity: method.parameters.len(),
                        primitive,
                        function,
                        once: once.is_some(),
                    });
                }
                let display_name = self.display_name(hir)?;
                let rest_class = rest_class
                    .as_ref()
                    .map(|global| self.clone_global(global, &hir.span))
                    .transpose()?;
                self.emit(
                    Operation::MakeGeneralClosure {
                        body: Box::new(GeneralClosureBody {
                            display_name,
                            arity_name: super::function_names::arity_name(hir),
                            capture_types,
                            methods: lowered,
                            self_capture: self_binding.is_some(),
                            rest_class,
                        }),
                        captures: captured,
                    },
                    Type::Value,
                    hir.span.clone(),
                )?
            }
            Expression::Do(items) => {
                if items.is_empty() {
                    self.literal(Literal::Nil, hir.span.clone())?
                } else {
                    for item in &items[..items.len() - 1] {
                        operand!(item);
                    }
                    return self.expression(items.last().unwrap());
                }
            }
            Expression::Loop {
                target,
                bindings,
                body,
            } => {
                if self.targets.contains_key(target) {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "HIR recurrence target defined twice".into(),
                    });
                }
                let mut initial = Vec::new();
                let mut parameters = Vec::new();
                for binding in bindings {
                    let value = operand!(&binding.value);
                    self.charge(1, &binding.span)?;
                    if self.bindings.insert(binding.id, value).is_some() {
                        return Err(Diagnostic {
                            span: binding.span.clone(),
                            message: "HIR binding identity is defined twice".into(),
                        });
                    }
                    initial.push(value);
                }
                for binding in bindings {
                    parameters.push(self.value(Type::Value, binding.span.clone())?);
                }
                let header = self.block(parameters.clone())?;
                self.function.blocks[self.current].terminator = Terminator::Jump {
                    target: header,
                    arguments: initial,
                };
                for (binding, value) in bindings.iter().zip(parameters) {
                    self.charge(1, &binding.span)?;
                    self.bindings.insert(binding.id, value);
                }
                self.charge(1, &hir.span)?;
                self.targets.insert(*target, (header, bindings.len()));
                self.current = header;
                let result = self.expression(body);
                self.charge(1, &hir.span)?;
                self.targets.remove(target);
                return result;
            }
            Expression::Recur { target, arguments } => {
                let &(header, arity) = self.targets.get(target).ok_or_else(|| Diagnostic {
                    span: hir.span.clone(),
                    message: "HIR recurrence target is undefined".into(),
                })?;
                if arguments.len() != arity {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "HIR recurrence arity mismatch".into(),
                    });
                }
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                self.function.blocks[self.current].terminator = Terminator::Jump {
                    target: header,
                    arguments: values,
                };
                return Ok(None);
            }
            Expression::LetFn { bindings, body } => {
                let nil = self.literal(Literal::Nil, hir.span.clone())?;
                self.charge(bindings.len(), &hir.span)?;
                let group = self.emit(Operation::Array { operation: ArrayOperation::Objects,
                    arguments: vec![nil; bindings.len()] }, Type::Value, hir.span.clone())?;
                for (slot, binding) in bindings.iter().enumerate() {
                    self.charge(1, &binding.span)?;
                    self.recursive.insert(binding.id, (group, slot));
                }
                let mut values = Vec::with_capacity(bindings.len());
                for (slot, binding) in bindings.iter().enumerate() {
                    let value = operand!(&binding.value);
                    let index = self.literal(Literal::Long(slot as i64), binding.span.clone())?;
                    self.emit(Operation::Array { operation: ArrayOperation::Set,
                        arguments: vec![group, index, value] }, Type::Value, binding.span.clone())?;
                    values.push(value);
                }
                for (binding, value) in bindings.iter().zip(values) {
                    self.recursive.remove(&binding.id);
                    if self.bindings.insert(binding.id, value).is_some() {
                        return Err(Diagnostic { span: binding.span.clone(), message: "HIR binding identity is defined twice".into() });
                    }
                }
                return self.expression(body);
            }
            Expression::Let { bindings, body } => {
                // Binding identities, rather than names, distinguish shadowed values.
                for (index, binding) in bindings.iter().enumerate() {
                    let value = operand!(&binding.value);
                    // General source functions are wrapped to attach their
                    // callable signatures. Their actual source callable facts
                    // belong to the outer node; the first binding constructs the
                    // owner. Transfer only its display label, without attributing
                    // those facts to synthetic delegates or adding lexical IDs.
                    if index == 0
                        && binding.value.source.is_none()
                        && matches!(*binding.value.kind, Expression::GeneralFunction { .. })
                        && let Some(name) = self.display_name(hir)?
                    {
                        let instruction = self.function.blocks[self.current].instructions.last_mut()
                            .expect("general function owner instruction");
                        debug_assert_eq!(instruction.result, value);
                        let Operation::MakeGeneralClosure { body, .. } = &mut instruction.operation else {
                            unreachable!("general function owner construction");
                        };
                        body.display_name = Some(name);
                        body.arity_name = super::function_names::arity_name(hir);
                    }
                    self.charge(1, &binding.span)?;
                    if self.bindings.insert(binding.id, value).is_some() {
                        return Err(Diagnostic {
                            span: binding.span.clone(),
                            message: "HIR binding identity is defined twice".into(),
                        });
                    }
                }
                return self.expression(body);
            }
            Expression::If {
                condition,
                consequent,
                alternative,
            } => {
                let condition = operand!(condition);
                let then_block = self.block(Vec::new())?;
                let else_block = self.block(Vec::new())?;
                self.function.blocks[self.current].terminator = Terminator::Branch {
                    condition,
                    consequent: then_block,
                    alternative: else_block,
                };
                self.current = then_block;
                let then_value = self.expression(consequent)?;
                let then_end = self.current;
                self.current = else_block;
                let else_value = self.expression(alternative)?;
                let else_end = self.current;
                if then_value.is_none() && else_value.is_none() {
                    return Ok(None);
                }
                let result = self.value(hir.ty, hir.span.clone())?;
                let join = self.block(vec![result])?;
                for (end, value) in [(then_end, then_value), (else_end, else_value)] {
                    if let Some(value) = value {
                        self.function.blocks[end].terminator = Terminator::Jump {
                            target: join,
                            arguments: vec![value],
                        };
                    }
                }
                self.current = join;
                result
            }
            Expression::NilTest(value) => {
                if hir.ty != Type::Bool {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid nil-test HIR result type".into(),
                    });
                }
                let value = operand!(value);
                self.emit(Operation::NilTest(value), Type::Bool, hir.span.clone())?
            }
            Expression::Bitwise {
                operation,
                arguments,
            } => {
                if arguments.len() != operation.arity() || hir.ty != operation.result() {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid bitwise HIR shape".into(),
                    });
                }
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                // This predicate is exactly the existing nominal long test.
                // Preserve its Bool type, and let branches consume a raw flag
                // instead of calling and unboxing the runtime's boolean.
                let operation = if *operation == Bitwise::LongTest {
                    Operation::Nominal { operation: Nominal::IsLongValue, arguments: values }
                } else {
                    Operation::Bitwise {
                        operation: *operation,
                        arguments: values,
                    }
                };
                self.emit(
                    operation,
                    hir.ty,
                    hir.span.clone(),
                )?
            }
            Expression::Comparison {
                operation,
                arguments,
            } => {
                if arguments.len() != 2 || hir.ty != Type::Bool {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid comparison HIR shape".into(),
                    });
                }
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                self.emit(
                    Operation::Comparison {
                        operation: *operation,
                        arguments: values,
                    },
                    Type::Bool,
                    hir.span.clone(),
                )?
            }
            Expression::Array {
                operation,
                arguments,
            } => {
                let types = arguments
                    .iter()
                    .map(|argument| argument.ty)
                    .collect::<Vec<_>>();
                if !operation.valid(types.len()) || hir.ty != Type::Value {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid array HIR shape".into(),
                    });
                }
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                let arguments = values;
                self.emit(
                    Operation::Array {
                        operation: *operation,
                        arguments,
                    },
                    hir.ty,
                    hir.span.clone(),
                )?
            }
            Expression::Nominal {
                operation,
                arguments,
            } => {
                let types = arguments
                    .iter()
                    .map(|argument| argument.ty)
                    .collect::<Vec<_>>();
                if !operation.valid(&types) || hir.ty != operation.result() {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "Invalid nominal HIR shape".into(),
                    });
                }
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                let arguments = values;
                self.emit(
                    Operation::Nominal {
                        operation: *operation,
                        arguments,
                    },
                    hir.ty,
                    hir.span.clone(),
                )?
            }
            Expression::Arithmetic {
                operator,
                arguments,
                coercing,
                primitive_overloads,
            } => {
                if !primitive_overloads.is_empty()
                    && (!matches!(operator, Arithmetic::Divide | Arithmetic::Subtract) || *coercing
                        || primitive_overloads.len() != arguments.len().saturating_sub(1))
                {
                    return Err(Diagnostic { span: hir.span.clone(),
                        message: "HIR numeric overload shape mismatch".into() });
                }
                // Public HIR can represent Negate directly or malformed call arities.
                if (*operator == Arithmetic::Negate && arguments.len() != 1)
                    || (matches!(operator, Arithmetic::Subtract | Arithmetic::Divide)
                        && arguments.is_empty())
                {
                    return Err(Diagnostic {
                        span: hir.span.clone(),
                        message: "HIR arithmetic arity mismatch".into(),
                    });
                }
                if !coercing && arguments.len() > 1 {
                    // Clojure inlines a nested left fold. An arithmetic error
                    // stops before evaluating a later source operand.
                    let mut result = operand!(&arguments[0]);
                    for (index, argument) in arguments[1..].iter().enumerate() {
                        let next = operand!(argument);
                        let ty = arithmetic_type(*operator,
                            &[self.function.values[result.0].ty, self.function.values[next.0].ty],
                            *coercing).ok_or_else(|| Diagnostic {
                                span: hir.span.clone(),
                                message: "HIR unsupported arithmetic operands".into(),
                            })?;
                        result = self.emit(Operation::Arithmetic {
                            operator: *operator, arguments: vec![result, next],
                            coercing: *coercing,
                            primitive_overload: primitive_overloads.get(index).copied().unwrap_or(false),
                        }, ty, hir.span.clone())?;
                    }
                    return Ok(Some(result));
                }
                // The remaining operations retain their existing lowering.
                let mut values = Vec::new();
                for argument in arguments {
                    values.push(operand!(argument));
                }
                if values.is_empty() {
                    return Ok(Some(self.literal(
                        Literal::Long(if *operator == Arithmetic::Add { 0 } else { 1 }),
                        hir.span.clone(),
                    )?));
                }
                let mut result = values[0];
                if values.len() == 1 {
                    if !coercing && matches!(operator, Arithmetic::Add | Arithmetic::Multiply) {
                        let operand = self.function.values[result.0].ty;
                        if matches!(operand, Type::Number | Type::Nil) {
                            return Ok(Some(result));
                        }
                        return Ok(Some(self.emit(
                            Operation::Arithmetic {
                                operator: *operator,
                                arguments: values,
                                coercing: false,
                                primitive_overload: false,
                            },
                            arithmetic_type(*operator, &[operand], false).unwrap(),
                            hir.span.clone(),
                        )?));
                    }
                    if matches!(operator, Arithmetic::Subtract | Arithmetic::Negate) {
                        return Ok(Some(self.emit(
                            Operation::Arithmetic {
                                operator: Arithmetic::Negate,
                                arguments: values,
                                coercing: *coercing,
                                primitive_overload: false,
                            },
                            Type::Number,
                            hir.span.clone(),
                        )?));
                    }
                    if *operator == Arithmetic::Divide {
                        let one = self.literal(Literal::Long(1), hir.span.clone())?;
                        return Ok(Some(self.emit(
                            Operation::Arithmetic {
                                operator: *operator,
                                arguments: vec![one, result],
                                coercing: *coercing,
                                primitive_overload: false,
                            },
                            Type::Number,
                            hir.span.clone(),
                        )?));
                    }
                }
                for (index, value) in values[1..].iter().enumerate() {
                    let ty = arithmetic_type(
                        *operator,
                        &[
                            self.function.values[result.0].ty,
                            self.function.values[value.0].ty,
                        ],
                        *coercing,
                    )
                    .ok_or_else(|| Diagnostic {
                        span: hir.span.clone(),
                        message: "HIR unsupported arithmetic operands".into(),
                    })?;
                    result = self.emit(
                        Operation::Arithmetic {
                            operator: *operator,
                            arguments: vec![result, *value],
                            coercing: *coercing,
                            primitive_overload: primitive_overloads.get(index).copied().unwrap_or(false),
                        },
                        ty,
                        hir.span.clone(),
                    )?;
                }
                result
            }
        }))
    }
}
/// Public HIR callers must obey the same lexical target and tail contract as source.
fn verify_recurrence(
    hir: &Hir,
    targets: &mut Vec<(LoopId, usize)>,
    tail: bool,
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    lower_charge(meter, 1, &hir.span)?;
    stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
        verify_recurrence_inner(hir, targets, tail, meter)
    })
}
fn verify_recurrence_inner(
    hir: &Hir,
    targets: &mut Vec<(LoopId, usize)>,
    tail: bool,
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let error = |message: &str| Diagnostic {
        span: hir.span.clone(),
        message: message.into(),
    };
    match &*hir.kind {
        Expression::Future { body, .. } => {
            verify_recurrence(body, &mut Vec::new(), false, meter)?;
        }
        Expression::Await { value } => {
            verify_recurrence(value, targets, false, meter)?;
        }
        Expression::AsyncTry { body, handler, cleanup, .. } => {
            verify_recurrence(body, &mut Vec::new(), false, meter)?;
            if let Some(handler) = handler { verify_recurrence(handler, &mut Vec::new(), false, meter)?; }
            if let Some(cleanup) = cleanup { verify_recurrence(cleanup, &mut Vec::new(), false, meter)?; }
        }
        Expression::AsyncDynamicScope { bindings, body, .. } => {
            for (_, value) in bindings { verify_recurrence(value, targets, false, meter)?; }
            verify_recurrence(body, &mut Vec::new(), false, meter)?;
        }
        Expression::Assign { value, .. } => verify_recurrence(value, targets, false, meter)?,
        Expression::DynamicScope { bindings, body, .. } => {
            if hir.ty != Type::Value
                || !matches!(&*body.kind, Expression::Function { parameters, .. } if parameters.is_empty())
            {
                return Err(error("HIR dynamic scope shape mismatch"));
            }
            for (_, value) in bindings {
                verify_recurrence(value, targets, false, meter)?;
            }
            verify_recurrence(body, &mut Vec::new(), false, meter)?;
        }
        Expression::Throw(value) => verify_recurrence(value, targets, false, meter)?,
        Expression::Try { regions } => {
            if hir.ty != Type::Value {
                return Err(error("HIR handler result must be dynamic Value"));
            }
            for (index, region) in regions.iter().enumerate() {
                let arity = usize::from(index == 1);
                if !matches!(&*region.kind, Expression::Function { parameters, .. } if parameters.len() == arity)
                    && !(index > 0 && matches!(&*region.kind, Expression::Literal(Literal::Nil)))
                {
                    return Err(error("HIR handler region shape mismatch"));
                }
                verify_recurrence(region, &mut Vec::new(), false, meter)?;
            }
        }
        Expression::Loop {
            target,
            bindings,
            body,
        } => {
            for (id, _) in targets.iter() {
                lower_charge(meter, 1, &hir.span)?;
                if id == target {
                    return Err(error("HIR recurrence target defined twice"));
                }
            }
            for binding in bindings {
                verify_recurrence(&binding.value, targets, false, meter)?;
            }
            lower_charge(meter, 1, &hir.span)?;
            targets.push((*target, bindings.len()));
            let result = verify_recurrence(body, targets, true, meter);
            targets.pop();
            result?;
        }
        Expression::Recur { target, arguments } => {
            if !tail {
                return Err(error("HIR recurrence must be in tail position"));
            }
            if targets.last() != Some(&(*target, arguments.len())) {
                return Err(error("HIR recurrence target or arity mismatch"));
            }
            // Only the innermost target is legal: inner loop cannot recur an outer loop.
            for argument in arguments {
                verify_recurrence(argument, targets, false, meter)?;
            }
        }
        Expression::Function { body, .. } => verify_recurrence(body, &mut Vec::new(), true, meter)?,
        Expression::GeneralFunction { methods, .. } => {
            if methods.is_empty() {
                return Err(error("HIR function requires a signature"));
            }
            for method in methods {
                verify_recurrence(&method.body, &mut Vec::new(), true, meter)?;
            }
        }
        Expression::Let { bindings, body } | Expression::LetFn { bindings, body } => {
            for binding in bindings {
                verify_recurrence(&binding.value, targets, false, meter)?;
            }
            verify_recurrence(body, targets, tail, meter)?;
        }
        Expression::Do(items) => {
            for (index, item) in items.iter().enumerate() {
                verify_recurrence(item, targets, tail && index + 1 == items.len(), meter)?;
            }
        }
        Expression::If {
            condition,
            consequent,
            alternative,
        } => {
            verify_recurrence(condition, targets, false, meter)?;
            verify_recurrence(consequent, targets, tail, meter)?;
            verify_recurrence(alternative, targets, tail, meter)?;
        }
        Expression::Call { callee, arguments } => {
            verify_recurrence(callee, targets, false, meter)?;
            for argument in arguments {
                verify_recurrence(argument, targets, false, meter)?;
            }
        }
        Expression::NilTest(value) => verify_recurrence(value, targets, false, meter)?,
        Expression::Arithmetic { arguments, .. }
        | Expression::Bitwise { arguments, .. }
        | Expression::Comparison { arguments, .. }
        | Expression::Array { arguments, .. }
        | Expression::Nominal { arguments, .. } => {
            for argument in arguments {
                verify_recurrence(argument, targets, false, meter)?;
            }
        }
        Expression::Definition {
            initializer: Some(value),
            ..
        } => verify_recurrence(value, targets, false, meter)?,
        _ => {}
    }
    Ok(())
}

pub fn lower(hir: &Hir) -> Result<Function, Diagnostic> {
    let mut remaining = super::DEFAULT_OPERATION_FUEL;
    let span = hir.span.clone();
    let mut meter = |work: u64| {
        remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
            span: span.clone(),
            message: "IR lowering fuel exhausted".into(),
        })?;
        Ok(())
    };
    lower_metered(hir, &mut meter)
}

/// Lower HIR while charging recurrence validation, IR construction, and nested
/// continuation normalization to the caller's cumulative operation budget.
pub fn lower_metered(
    hir: &Hir,
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<Function, Diagnostic> {
    verify_recurrence(hir, &mut Vec::new(), false, meter)?;
    let mut function = Lowerer::new(hir.span.clone(), meter)?.finish(hir)?;
    escape::eliminate(&mut function, meter)?;
    aggregates::eliminate(&mut function, meter)?;
    hoist_loop_invariant_reads(&mut function);
    Ok(function)
}

/// Loop-invariant var reads (#389): in a loop whose body runs no user code
/// and writes no var, a var's value can't change between iterations, so its
/// reads move to the block that enters the loop and happen once. A read has
/// no effect, so reading before a loop that runs no iterations is harmless.
/// Closures' bodies are visited too; async continuations are left alone.
pub(crate) fn hoist_loop_invariant_reads(function: &mut Function) {
    for block in &mut function.blocks {
        for instruction in &mut block.instructions {
            match &mut instruction.operation {
                Operation::MakeClosure { body, .. } => hoist_loop_invariant_reads(&mut body.function),
                Operation::MakeGeneralClosure { body, .. } => {
                    for method in &mut body.methods {
                        hoist_loop_invariant_reads(&mut method.function);
                    }
                }
                _ => {}
            }
        }
    }
    for (entry, blocks) in single_entry_loops(function) {
        let safe = blocks.iter().all(|block| {
            function.blocks[*block].instructions.iter().all(|instruction| loop_safe(&instruction.operation))
        });
        if !safe {
            continue;
        }
        let mut hoisted = Vec::new();
        for block in &blocks {
            let instructions = &mut function.blocks[*block].instructions;
            let mut index = 0;
            while index < instructions.len() {
                if matches!(instructions[index].operation, Operation::GlobalRead(_)) {
                    hoisted.push(instructions.remove(index));
                } else {
                    index += 1;
                }
            }
        }
        function.blocks[entry].instructions.extend(hoisted);
    }
}

/// The natural loops of `function` that have one entry from outside, by a
/// plain jump to the header: each loop's entry block and its blocks, in
/// order. A loop is every block that reaches a back edge's latch without
/// passing through its header.
pub(crate) fn single_entry_loops(function: &Function) -> Vec<(usize, Vec<usize>)> {
    let count = function.blocks.len();
    let successors = |block: &Block| -> Vec<usize> {
        match &block.terminator {
            Terminator::Jump { target, .. } => vec![*target],
            Terminator::Branch { consequent, alternative, .. } => vec![*consequent, *alternative],
            Terminator::Throw(_) | Terminator::Return(_) => vec![],
        }
    };
    let mut predecessors = vec![Vec::new(); count];
    for (index, block) in function.blocks.iter().enumerate() {
        for successor in successors(block) {
            if successor < count {
                predecessors[successor].push(index);
            }
        }
    }
    let mut loops = Vec::new();
    for (latch, block) in function.blocks.iter().enumerate() {
        let Terminator::Jump { target: header, .. } = block.terminator else { continue };
        if header > latch {
            continue;
        }
        let mut inside = vec![false; count];
        inside[header] = true;
        let mut stack = vec![latch];
        while let Some(block) = stack.pop() {
            if inside[block] {
                continue;
            }
            inside[block] = true;
            stack.extend(predecessors[block].iter().copied());
        }
        let outside = predecessors[header].iter().copied().filter(|block| !inside[*block]).collect::<Vec<_>>();
        let [entry] = outside[..] else { continue };
        if !matches!(function.blocks[entry].terminator, Terminator::Jump { target, .. } if target == header) {
            continue;
        }
        loops.push((entry, (0..count).filter(|block| inside[*block]).collect()));
    }
    loops
}

/// Whether an operation in a loop runs no user code and writes no var, so
/// that the loop's var reads are invariant. Anything not known is unsafe.
fn loop_safe(operation: &Operation) -> bool {
    use super::hir::Comparison as C;
    match operation {
        Operation::Literal(_)
        | Operation::GlobalRead(_)
        | Operation::GlobalCell(_)
        | Operation::GlobalBound(_)
        | Operation::NilTest(_)
        | Operation::Array { .. }
        | Operation::MakeClosure { .. }
        | Operation::MakeGeneralClosure { .. } => true,
        Operation::Bitwise { operation, .. } => !matches!(operation, super::hir::Bitwise::RandomDouble | super::hir::Bitwise::EvaluateForm | super::hir::Bitwise::NamespaceInterns | super::hir::Bitwise::DeclareBinding | super::hir::Bitwise::HashUnencodedChars | super::hir::Bitwise::BindingGetterUnboundInit | super::hir::Bitwise::BindingGetterRootSet | super::hir::Bitwise::BindingGetterRootGet),
        Operation::Comparison { operation, .. } => !matches!(operation, C::Less | C::LessEqual | C::Greater | C::GreaterEqual),
        Operation::Arithmetic { coercing, .. } => !coercing,
        Operation::Nominal { operation, .. } => {
            use super::hir::Nominal as N;
            matches!(
                operation,
                N::IsMathContext | N::DecimalNew | N::CheckNumericCallee | N::ScalarVectorGuard | N::ScalarMapEntryGuard | N::IsNumber | N::IsLongValue | N::PackedGet(_) | N::PackedSet(_) | N::StringHash
                    | N::VectorNth | N::ArrayMapGet | N::MapContains | N::MapGetOr | N::MapAssoc | N::LongCast | N::DoubleCast | N::UncheckedLongCast | N::StringAppendLong | N::IsKeyword
                    | N::NumCheck | N::BoxDoubleObject | N::IsString | N::IsBoolean | N::IsUndefined | N::Identical | N::AllSmallIntegers | N::NumberHash
                    | N::IsObject | N::SameReference | N::IsDescriptor | N::IsClosure | N::Array
                    | N::Instance | N::SameNominalType | N::Field(_) | N::FieldSet(_)
                    | N::IsNativeObject | N::IsTypeConstructor | N::IsLanguageError | N::LanguageError
                    | N::StringIndexOf | N::StringSlice | N::StringFromUnit | N::ConcatString | N::JoinStrings
            )
        }
        _ => false,
    }
}

fn lower_charge(
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
    amount: usize,
    span: &Range<usize>,
) -> Result<(), Diagnostic> {
    if amount == 0 {
        return Ok(());
    }
    meter(u64::try_from(amount).unwrap_or(u64::MAX)).map_err(|mut error| {
        error.span = span.clone();
        error
    })
}

fn expression_preallocation_work(hir: &Hir) -> usize {
    use Expression::*;
    // One unit visits this node. Explicit Value/Block/Instruction allocations
    // are charged by Lowerer helpers; this covers HIR-sized temporary vectors,
    // parallel copies, and CFG terminator argument buffers before they exist.
    let base = 1usize;
    let sized = match &*hir.kind {
        Future { captures, .. } => captures.len().saturating_mul(3),
        Literal(super::hir::Literal::String(text)) => text.len(),
        AsyncTry { handler, cleanup, .. } => 8usize
            .saturating_add(usize::from(handler.is_some()))
            .saturating_add(usize::from(cleanup.is_some())),
        AsyncDynamicScope { bindings, .. } => bindings.len().saturating_mul(3).saturating_add(5),
        DynamicScope { bindings, .. } => bindings.len().saturating_mul(3).saturating_add(1),
        Try { .. } => 0,
        GlobalOrFallback { .. } | Definition { once: true, initializer: Some(_), .. } => 2,
        Call { arguments, .. } => arguments.len().saturating_add(1),
        Function { parameters, captures, .. } => parameters.len()
            .saturating_add(captures.len().saturating_mul(3))
            .saturating_add(2),
        // Charge method count here in O(1); parameter/capture copies are charged
        // incrementally immediately before each method's allocations below.
        GeneralFunction { methods, .. } => methods.len(),
        Loop { bindings, .. } => bindings.len().saturating_mul(3).saturating_add(1),
        Recur { arguments, .. } => arguments.len(),
        Do(_) | Let { .. } => 0,
        If { .. } => 3,
        Bitwise { arguments, .. }
        | Comparison { arguments, .. }
        | Array { arguments, .. }
        | Nominal { arguments, .. } => arguments.len().saturating_mul(2),
        Arithmetic { arguments, .. } => arguments.len().saturating_mul(3),
        _ => 1,
    };
    base.saturating_add(sized)
}

pub(super) fn operands(operation: &Operation) -> &[ValueId] {
    match operation {
        Operation::Literal(_)
        | Operation::GlobalRead(_)
        | Operation::GlobalCell(_)
        | Operation::GlobalBound(_) | Operation::RegionValue | Operation::ClearCapture { .. } => &[],
        Operation::GlobalWrite { value, .. } | Operation::NilTest(value)
        | Operation::Await { future: value } | Operation::RegionExit { value, .. } => {
            std::slice::from_ref(value)
        }
        Operation::Arithmetic { arguments, .. }
        | Operation::Bitwise { arguments, .. }
        | Operation::Comparison { arguments, .. }
        | Operation::Array { arguments, .. }
        | Operation::Nominal { arguments, .. } => arguments,
        Operation::MakeFuture { captures, .. }
        | Operation::MakeClosure { captures, .. }
        | Operation::MakeGeneralClosure { captures, .. } => captures,
        Operation::RegionPush { dynamic, .. } => dynamic,
        Operation::Call { operands, .. } | Operation::DynamicScope { operands, .. }
        | Operation::AsyncDynamicEnter { operands, .. } => operands,
        Operation::Try { regions } => regions,
    }
}

#[cfg(all(test, not(suss_generator)))]
mod metering_tests {
    use super::*;

    fn nil_hir() -> Hir {
        Hir {
            source: None,
            span: 3..4,
            metadata: Vec::new(),
            ty: Type::Nil,
            kind: std::sync::Arc::new(Expression::Literal(Literal::Nil)),
        }
    }

    #[test]
    fn nested_loop_target_scans_cannot_bypass_lowering_fuel() {
        let mut hir = nil_hir();
        for id in 0..64 {
            hir = Hir {
                source: None, span: 3..4, metadata: Vec::new(), ty: Type::Nil,
                kind: std::sync::Arc::new(Expression::Loop {
                    target: LoopId(id), bindings: Vec::new(), body: Box::new(hir),
                }),
            };
        }
        let mut remaining = 1000u64;
        let error = lower_metered(&hir, &mut |work| {
            remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
                span: 0..0, message: "test target scan fuel exhausted".into(),
            })?;
            Ok(())
        }).unwrap_err();
        assert_eq!(error.message, "test target scan fuel exhausted");
        assert_eq!(error.span, 3..4);
        let function = lower(&hir).unwrap();
        verify(&function).unwrap();
    }

    #[test]
    fn lower_metered_charges_validation_and_ir_and_allows_retry() {
        let hir = nil_hir();
        let mut remaining = 8u64;
        let mut charges = 0usize;
        let error = lower_metered(&hir, &mut |work| {
            charges += 1;
            remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
                span: hir.span.clone(),
                message: "test lowering cancellation".into(),
            })?;
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.message, "test lowering cancellation");
        assert_eq!(error.span, hir.span);
        assert!(charges >= 3, "recurrence and IR construction must share the meter");

        // The failed request owns no persistent lowering state; a new request
        // with a fresh meter can lower the same analyzed HIR.
        let mut work = 0u64;
        let function = lower_metered(&hir, &mut |amount| {
            work += amount;
            Ok(())
        })
        .unwrap();
        assert!(work > 8);
        assert_eq!(function.blocks.len(), 1);
        assert_eq!(function.values.len(), 1);
    }
}
