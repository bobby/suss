//! Source-aware HIR for the compiler pipeline. No EDN conversion occurs.
pub use operations::{Bitwise, Nominal};
mod operations;
mod expand;
mod calls;
mod definitions;
mod functions;
mod list;
mod async_forms;
mod named_methods;
mod arrays;
mod letfn;
mod local_bindings;
pub use local_bindings::{FieldBinding, FunctionScope, LocalBinding, LocalKind, SourceRole};
mod function_parameters;
mod destructuring;
pub use function_parameters::{SourceFunctionParameters, SourceParameterMethod};
mod bitwise;
mod callable_signatures;
mod cases;
mod collections;
mod comparisons;
mod controls;
mod division_overloads;
mod object_context;
mod extrema;
mod local_hints;
mod dynamic;
mod namespaces;
mod exceptions;
mod nominal;
mod quotes;
pub(crate) use quotes::position_name;
mod vars;
pub(in crate::portable) use vars::set_docstring;
mod primitive_returns;
mod source_tags;
use super::{
    Diagnostic,
    resolve::{Binding as ResolvedBinding, Environment, Global, Phase},
};
pub use quotes::{identifier_hash, reader_metadata_pairs, reader_metadata_pairs_metered};
pub use source_tags::{SourceTags, declaration_tag, local_tag};
pub(crate) use source_tags::{declaration_tag_metered, local_tag_metered};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
};
use suss_reader::forms::{Form, Kind};

/// A `(^:once fn* ...)`, as lazy-seq's thunk. JVM Clojure clears a once
/// fn's captured object locals at their last use on each path, outside any
/// loop, so a call after one that threw sees them as nil (#660). `kept` are
/// the captures it never clears: primitive locals, letfn functions, the
/// fn's own name, and a method's receiver (`this`).
#[derive(Debug, Clone, Default)]
pub struct Once {
    pub kept: BTreeSet<BindingId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Nil,
    Bool,
    Number,
    String,
    Value,
    Closure(usize),
}
impl Type {
    pub(crate) fn accepts(self, other: Self) -> bool {
        self == Self::Value || self == other
    }
}
#[derive(Debug, Clone)]
pub enum Literal {
    Nil,
    /// Internal bootstrap result; there is no undefined source literal.
    Undefined,
    Bool(bool),
    /// A double.
    Number(f64),
    /// A source double literal consumed as an Object constant.
    ObjectNumber(f64),
    Long(i64),
    BigInt { negative: bool, limbs: Vec<u32>, big_integer: bool },
    Ratio { negative: bool, numerator: Vec<u32>, denominator: Vec<u32> },
    Decimal { negative: bool, unscaled: Vec<u32>, scale: i32 },
    String(Vec<u16>),
}
impl Literal {
    pub fn ty(&self) -> Type {
        match self {
            Self::Nil => Type::Nil,
            Self::Undefined => Type::Value,
            Self::Bool(_) => Type::Bool,
            Self::Number(_) | Self::ObjectNumber(_) | Self::Long(_) | Self::BigInt { .. } | Self::Ratio { .. } | Self::Decimal { .. } => Type::Number,
            Self::String(_) => Type::String,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Negate,
}
/// Unary + and * cast to Number, which preserves nil. A dynamic operand
/// can therefore yield nil and must not enable unchecked numeric operations.
pub(crate) fn arithmetic_type(
    operator: Arithmetic,
    arguments: &[Type],
    coercing: bool,
) -> Option<Type> {
    if let [operand] = arguments
        && matches!(operator, Arithmetic::Add | Arithmetic::Multiply)
        && (coercing || matches!(operand, Type::Nil | Type::Value))
    {
        return Some(*operand);
    }
    if !coercing {
        return Some(Type::Number);
    }
    if arguments.iter().any(|ty| matches!(ty, Type::Closure(_))) {
        return None;
    }
    if operator != Arithmetic::Add || arguments.is_empty() {
        return Some(Type::Number);
    }
    Some(arguments[1..].iter().fold(arguments[0], |left, &right| {
        if left == Type::String || right == Type::String {
            Type::String
        } else if [left, right]
            .iter()
            .all(|ty| matches!(ty, Type::Nil | Type::Bool | Type::Number))
        {
            Type::Number
        } else {
            Type::Value
        }
    }))
}
/// Primitive receiver kinds used only by the native protocol bootstrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeKind {
    Nil,
    Boolean,
    Number,
    String,
    Function,
    Object,
    Array,
    Default,
}
impl NativeKind {
    pub(crate) fn index(self) -> i32 {
        self as i32
    }
    pub(crate) fn from_form(form: &Form) -> Option<Self> {
        match &form.kind {
            Kind::Nil => Some(Self::Nil),
            Kind::Symbol(symbol) if symbol.namespace.is_none() => match symbol.name.as_str() {
                "boolean" => Some(Self::Boolean),
                "number" => Some(Self::Number),
                "string" => Some(Self::String),
                "function" => Some(Self::Function),
                "object" => Some(Self::Object),
                "array" => Some(Self::Array),
                "default" => Some(Self::Default),
                _ => None,
            },
            _ => None,
        }
    }
}
/// Bounded array macro operations; operands are evaluated once before execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayOperation {
    Literal,
    /// A collection literal's elements as an object array (#378).
    Objects,
    Make,
    Length,
    Get,
    Set,
    /// `(aclone a)`, inline as Clojure's :inline aclone (#443).
    Clone,
}
impl ArrayOperation {
    pub(crate) fn export(self) -> &'static str {
        match self {
            // Clojure's object arrays (#425): `(array ...)` wraps its fresh
            // argument array, and `make-array` fills one with nil.
            Self::Literal | Self::Objects => "object-array-new",
            Self::Make => "object-array-make-args",
            Self::Length => "array-length-args",
            Self::Get => "array-get-indices",
            Self::Set => "array-set-indices",
            Self::Clone => "array-clone",
        }
    }
    pub(crate) fn valid(self, count: usize) -> bool {
        count <= i32::MAX as usize
            && match self {
                Self::Literal | Self::Objects => true,
                Self::Make => count >= 1,
                Self::Length => count == 1,
                Self::Get => count >= 2,
                Self::Set => count >= 3,
                Self::Clone => count == 1,
            }
    }
}
/// Original checked binary comparison primitive used after bounded macro expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    StrictEqual,
    /// `case`'s test of a scalar constant: numbers match only within their
    /// kind, doubles by their bits.
    CaseEqual,
    /// Clojure numeric comparison: non-Number operands throw (#286). Shipped
    /// core and compiler-generated tests keep the coercing variants above.
    NumberLess,
    NumberLessEqual,
    NumberGreater,
    NumberGreaterEqual,
    NumberEqual,
    /// Inline `zero?`, `pos?` and `neg?` against literal 0, named in errors.
    NumberZero,
    NumberPositive,
    NumberNegative,
}
impl Comparison {
    pub(crate) fn export(self) -> &'static str {
        match self {
            Self::Less => "comparison-less",
            Self::LessEqual => "comparison-less-equal",
            Self::Greater => "comparison-greater",
            Self::GreaterEqual => "comparison-greater-equal",
            Self::StrictEqual => "comparison-strict-equal",
            Self::CaseEqual => "comparison-case-equal",
            Self::NumberLess => "comparison-number-less",
            Self::NumberLessEqual => "comparison-number-less-equal",
            Self::NumberGreater => "comparison-number-greater",
            Self::NumberGreaterEqual => "comparison-number-greater-equal",
            Self::NumberEqual => "comparison-number-equal",
            Self::NumberZero => "comparison-number-zero",
            Self::NumberPositive => "comparison-number-positive",
            Self::NumberNegative => "comparison-number-negative",
        }
    }
    /// The checked public variant of a source comparison.
    pub(crate) fn numeric(self) -> Self {
        match self {
            Self::Less | Self::NumberLess => Self::NumberLess,
            Self::LessEqual | Self::NumberLessEqual => Self::NumberLessEqual,
            Self::Greater | Self::NumberGreater => Self::NumberGreater,
            Self::GreaterEqual | Self::NumberGreaterEqual => Self::NumberGreaterEqual,
            Self::StrictEqual | Self::NumberEqual => Self::NumberEqual,
            Self::NumberZero | Self::NumberPositive | Self::NumberNegative | Self::CaseEqual => self,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BindingId(pub usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoopId(pub usize);
#[derive(Debug, Clone)]
pub struct Binding {
    pub id: BindingId,
    pub name: String,
    pub metadata: Vec<Form>,
    pub span: Range<usize>,
    pub value: Hir,
}
#[derive(Debug, Clone)]
pub struct Parameter {
    pub id: BindingId,
    pub name: String,
    pub metadata: Vec<Form>,
    pub span: Range<usize>,
}
#[derive(Debug, Clone)]
pub struct Method {
    pub variadic: bool,
    pub parameters: Vec<Parameter>,
    pub body: Box<Hir>,
}
/// Reader/expansion syntax actually analyzed for this expression. Compiler-only
/// lowering nodes have no source record; their syntax must never be fabricated.
/// Immutable namespace facts at the actual source analysis boundary.
#[derive(Debug, Clone)]
pub struct SourceNamespace {
    pub namespace: String,
    pub aliases: BTreeMap<String, String>,
    pub refers: BTreeMap<String, Global>,
    pub used_refers: BTreeSet<String>,
    pub renamed_refers: BTreeSet<String>,
    pub excluded_core: BTreeSet<String>,
    pub macro_aliases: BTreeMap<String, String>,
    pub macro_refers: BTreeMap<String, (String, String)>,
    pub used_macro_refers: BTreeSet<String>,
    pub renamed_macro_refers: BTreeSet<String>,
    pub declarations: super::persistent::PersistentMap<Global, std::sync::Arc<super::resolve::DefinitionInfo>>,
    pub identities: super::persistent::PersistentSet<Global>,
}
impl SourceNamespace {
    pub fn capture(environment: &Environment, phase: Phase) -> Self {
        Self::capture_namespace(environment, phase, environment.current_namespace(phase))
            .expect("declared current namespace")
    }
    /// Capture an actual namespace revision without installing it as current.
    pub fn capture_namespace(environment: &Environment, phase: Phase, namespace: &str) -> Option<Self> {
        environment.source_namespace(phase, namespace)
    }
}
#[derive(Debug, Clone)]
pub enum SourceBinding {
    Local(std::sync::Arc<LocalBinding>),
    Field(std::sync::Arc<FieldBinding>),
    Global {
        global: Global,
        declaration: Option<std::sync::Arc<super::resolve::DefinitionInfo>>,
    },
}
/// Actual analyzed source methods, before runtime signature wrappers.
/// Duplicate arities are rejected during analysis. These are compiler facts, not portable inferred tags.
#[derive(Debug, Clone)]
pub struct SourceCallable {
    /// Genuine source name scope, including declaration hints without lexical IDs.
    pub name: Option<std::sync::Arc<FunctionScope>>,
    pub methods: Vec<SourceMethod>,
}
/// Actual method-entry environment, captured before parameter allocation.
#[derive(Debug, Clone)]
pub struct SourceMethodEnvironment {
    pub scope: std::sync::Arc<SourceNamespace>,
    pub namespace_snapshot: std::sync::Arc<SourceNamespace>,
    pub locals: std::sync::Arc<HashMap<String, LocalBinding>>,
    pub fields: std::sync::Arc<HashMap<String, FieldBinding>>,
    pub function_scopes: std::sync::Arc<[std::sync::Arc<FunctionScope>]>,
    pub context: super::AnalysisContext,
}
#[derive(Debug, Clone)]
pub struct SourceMethod {
    pub form: Form,
    pub environment: SourceMethodEnvironment,
    pub declarations: Vec<LocalBinding>,
    pub parameters: Vec<Parameter>,
    pub variadic: bool,
    /// Whether analysis accepted a recur targeting this method (nil otherwise).
    pub recurs: Option<bool>,
    pub body: std::sync::Arc<Hir>,
}
impl SourceCallable {
    pub fn variadic(&self) -> bool {
        self.methods.iter().any(|method| method.variadic)
    }
    pub fn max_fixed_arity(&self) -> Option<usize> {
        if self.methods.is_empty() {
            return None;
        }
        self.methods.iter().try_fold(0, |maximum, method| {
            method
                .parameters
                .len()
                .checked_sub(usize::from(method.variadic))
                .map(|arity| maximum.max(arity))
        })
    }
}
/// Original analyzed operands and declarations retained before lowering.
/// Quoted data constructors do not create expression child records.
#[derive(Debug, Clone)]
pub enum SourceNode {
    Future(std::sync::Arc<Hir>),
    Await(std::sync::Arc<Hir>),
    Vector(std::sync::Arc<[Hir]>),
    Map(std::sync::Arc<[Hir]>),
    Set(std::sync::Arc<[Hir]>),
    Do {
        statements: std::sync::Arc<[Hir]>,
        result: std::sync::Arc<Hir>,
    },
    If {
        condition: std::sync::Arc<Hir>,
        consequent: std::sync::Arc<Hir>,
        alternative: std::sync::Arc<Hir>,
    },
    Bindings {
        is_loop: bool,
        is_letfn: bool,
        bindings: std::sync::Arc<[LocalBinding]>,
        body: std::sync::Arc<Hir>,
    },
    Recur(std::sync::Arc<[Hir]>),
    Throw(std::sync::Arc<Hir>),
    Try {
        body: std::sync::Arc<Hir>,
        handler: std::sync::Arc<Hir>,
        cleanup: Option<std::sync::Arc<Hir>>,
        payload: Option<std::sync::Arc<LocalBinding>>,
    },
    Assign {
        target: std::sync::Arc<Hir>,
        value: std::sync::Arc<Hir>,
    },
    Invoke {
        callee: std::sync::Arc<Hir>,
        arguments: std::sync::Arc<[Hir]>,
    },
    Construct {
        class: std::sync::Arc<Hir>,
        arguments: std::sync::Arc<[Hir]>,
    },
    WithMeta {
        expression: std::sync::Arc<Hir>,
        metadata: std::sync::Arc<Hir>,
        inner: Option<std::sync::Arc<SourceNode>>,
    },
}
#[derive(Debug, Clone)]
pub struct SourceAnalysis {
    /// A source macro declaration was already recorded in its owning phase.
    /// Its compiler-generated nil keeps the Runtime pipeline staged, but is not
    /// another source form. Real nils and nil-valued macro calls remain nodes.
    /// The macro that a `defmacro` defined. The form itself is nil.
    pub(crate) declaration_placeholder: Option<Global>,
    /// Set only for analyzer-generated body regions, before runtime lowering.
    pub is_body: bool,
    pub tags: SourceTags,
    pub form: Form,
    pub resolved: Option<SourceBinding>,
    pub name_hint: Option<Form>,
    /// Live resolution catalog at the time this source node was entered.
    pub scope: std::sync::Arc<SourceNamespace>,
    /// Namespace supplied to macro &env at enclosing top-level form entry.
    pub namespace_snapshot: std::sync::Arc<SourceNamespace>,
    pub callable: Option<std::sync::Arc<SourceCallable>>,
    pub node: Option<std::sync::Arc<SourceNode>>,
    pub locals: std::sync::Arc<HashMap<String, LocalBinding>>,
    pub fields: std::sync::Arc<HashMap<String, FieldBinding>>,
    pub function_scopes: std::sync::Arc<[std::sync::Arc<FunctionScope>]>,
    pub context: super::AnalysisContext,
    pub phase: Phase,
    pub namespace: String,
    pub origin: Option<super::SourceOrigin>,
}
#[derive(Debug)]
pub struct Hir {
    pub source: Option<std::sync::Arc<SourceAnalysis>>,
    pub span: Range<usize>,
    pub metadata: Vec<Form>,
    pub ty: Type,
    /// Shared, so source facts and copies of a subtree don't copy it (#319).
    /// Change it through `kind_mut`, which copies one level when shared.
    pub kind: std::sync::Arc<Expression>,
}
impl Clone for Hir {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            span: self.span.clone(),
            metadata: self.metadata.clone(),
            ty: self.ty,
            kind: self.kind.clone(),
        }
    }
}
impl Hir {
    /// Extract an owned expression without bypassing stack-safe cleanup of the
    /// remaining source facts and metadata. A shared expression is copied
    /// one level.
    pub fn take_kind(&mut self) -> Expression {
        let kind = std::mem::replace(&mut self.kind, std::sync::Arc::new(Expression::Literal(Literal::Nil)));
        std::sync::Arc::try_unwrap(kind).unwrap_or_else(|shared| {
            // The copy shares its child HIR; only its own fields are copied.
            stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || (*shared).clone())
        })
    }
    /// The expression, for changing in place; a shared one is copied first.
    pub fn kind_mut(&mut self) -> &mut Expression {
        std::sync::Arc::make_mut(&mut self.kind)
    }
}
impl Drop for Hir {
    fn drop(&mut self) {
        // Only the last owner of the expression takes it apart.
        let kind = std::sync::Arc::get_mut(&mut self.kind)
            .map(|kind| std::mem::replace(kind, Expression::Literal(Literal::Nil)));
        let metadata = std::mem::take(&mut self.metadata);
        let source = self.source.take();
        // Every boxed HIR child enters this guard, including partial trees
        // discarded after analysis errors. Cleanup must finish even when the
        // request has no fuel left; it executes no user code.
        stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
            drop((kind, metadata, source));
        });
    }
}
#[derive(Debug, Clone)]
pub enum Expression {
    /// Deferred executable body and its lexical captures; never a body value.
    Future {
        captures: Vec<BindingId>,
        body: Box<Hir>,
    },
    Await {
        value: Box<Hir>,
    },
    /// Suspension-aware executable regions, before closure packaging.
    AsyncTry {
        body: Box<Hir>,
        handler: Option<Box<Hir>>,
        cleanup: Option<Box<Hir>>,
        payload: Option<Parameter>,
    },
    AsyncDynamicScope {
        /// Root replacement for with-redefs; false for thread binding.
        roots: bool,
        bindings: Vec<(Global, Hir)>,
        body: Box<Hir>,
    },
    Bitwise {
        operation: Bitwise,
        arguments: Vec<Hir>,
    },
    Comparison {
        operation: Comparison,
        arguments: Vec<Hir>,
    },
    /// Compiler bootstrap primitive, independent of mutable core vars.
    NilTest(Box<Hir>),
    Array {
        operation: ArrayOperation,
        arguments: Vec<Hir>,
    },
    DynamicScope {
        /// Root replacement for with-redefs; false for thread binding.
        roots: bool,
        bindings: Vec<(Global, Hir)>,
        body: Box<Hir>,
    },
    Assign {
        global: Global,
        value: Box<Hir>,
        /// Shipped core's direct-link cell, written with the same value.
        linked: Option<Global>,
    },
    /// A terminal language throw of an evaluated portable value.
    Throw(Box<Hir>),
    /// Private compiled regions: body/cleanup arity0, handler arity1 or nil.
    Try {
        regions: [Box<Hir>; 3],
    },
    Nominal {
        operation: Nominal,
        arguments: Vec<Hir>,
    },
    Literal(Literal),
    Local(BindingId),
    /// Read a live cell by resolved language identity, never by a Wasm index.
    Global(Global),
    /// Reader calls use a live public value only after successful initialization.
    GlobalOrFallback {
        global: Global,
        fallback: Global,
    },
    /// Private cell identity for a captured live protocol fallback.
    GlobalCell(Global),
    Definition {
        /// Only the compiler's converted top-level macro declaration preserves
        /// an enrolled staging root. Nested/user definitions are real writes.
        compiler_root: bool,
        /// Some for a source declaration changing dynamic binding eligibility.
        bindable: Option<bool>,
        /// Native Var result after a successful write; absent during bootstrap.
        result: Option<Box<Hir>>,
        /// An initialized scalar constant revision, published with its live var.
        constant: Option<Global>,
        global: Global,
        name_metadata: Vec<Form>,
        name_span: Range<usize>,
        docstring: Option<Vec<u16>>,
        initializer: Option<Box<Hir>>,
        once: bool,
        /// Shipped core's direct-link cell, written with the same value.
        linked: Option<Global>,
    },
    Let {
        bindings: Vec<Binding>,
        body: Box<Hir>,
    },
    /// All names are in scope for every function initializer and the body.
    LetFn {
        bindings: Vec<Binding>,
        body: Box<Hir>,
    },
    Loop {
        target: LoopId,
        bindings: Vec<Binding>,
        body: Box<Hir>,
    },
    Recur {
        target: LoopId,
        arguments: Vec<Hir>,
    },
    If {
        condition: Box<Hir>,
        consequent: Box<Hir>,
        alternative: Box<Hir>,
    },
    Do(Vec<Hir>),
    Function {
        parameters: Vec<Parameter>,
        captures: Vec<BindingId>,
        body: Box<Hir>,
        once: Option<Once>,
    },
    GeneralFunction {
        methods: Vec<Method>,
        captures: Vec<BindingId>,
        self_binding: Option<Parameter>,
        rest_class: Option<Global>,
        once: Option<Once>,
    },
    Call {
        callee: Box<Hir>,
        arguments: Vec<Hir>,
    },
    /// Resolved bootstrap intrinsic identity, never an unresolved name.
    Arithmetic {
        operator: Arithmetic,
        arguments: Vec<Hir>,
        /// Shipped core keeps JavaScript coercion internally; source arithmetic
        /// rejects non-numbers as Clojure does (#286).
        coercing: bool,
        /// Source overload for each binary division or subtraction in the left fold. This
        /// is independent of the backend's raw/boxed storage inference.
        primitive_overloads: Vec<bool>,
    },
}
fn fail(span: Range<usize>, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span,
        message: message.into(),
    }
}
fn metadata_flag(name: &Form, flag: &str) -> Result<bool, Diagnostic> {
    Ok(reader_metadata_pairs(name)?.chunks_exact(2).any(|pair| {
        matches!(&pair[0].kind, Kind::Keyword(key)
            if key.namespace.is_none() && key.name == flag)
            && !matches!(pair[1].kind, Kind::Nil | Kind::Bool(false))
    }))
}

impl Environment {
    fn private_var(&self, global: &Global) -> Result<bool, Diagnostic> {
        match self.definition_info(global) {
            Some(info) => metadata_flag(&info.declaration, "private"),
            None => Ok(false),
        }
    }
    pub(crate) fn private_name(&self, phase: Phase, namespace: &str, name: &str) -> Result<bool, Diagnostic> {
        self.named_definition(phase, namespace, name).map_or(Ok(false), |info| metadata_flag(&info.declaration, "private"))
    }
    /// The names of a namespace's definitions that other namespaces may use.
    pub(crate) fn public_names(&self, phase: Phase, namespace: &str) -> Result<Vec<String>, Diagnostic> {
        let mut names = Vec::new();
        for global in self.defined_names(phase, namespace) {
            // A record or type is a class in Clojure, which refer leaves alone.
            let class = self.definition_info(global).is_some_and(|info| info.type_fields.is_some());
            if !class && self.has_binding(phase, namespace, global.name()) && !self.private_var(global)? {
                names.push(global.name().to_owned());
            }
        }
        Ok(names)
    }
    /// Macro expansion can consume a resolved call before HIR sees a Var read.
    pub(crate) fn check_var_access(&self, global: &Global, caller: &str, span: Range<usize>) -> Result<(), Diagnostic> {
        if global.namespace() == caller || !self.private_var(global)? {
            return Ok(());
        }
        // Core expansions call upstream helpers from user code. Preserve
        // CORE_PRIVATE for both bootstrap and direct source loads.
        if global.namespace() == "suss.core"
            && self.definition_info(global).and_then(|info| info.origin.as_ref())
                .is_some_and(|origin| origin.is_privileged() || origin.text() == super::bootstrap::SOURCE)
        {
            return Ok(());
        }
        Err(fail(span, format!("var: #'{}/{} is not public", global.namespace(), global.name())))
    }
}

#[derive(Default)]
pub(super) struct PrivateLayout {
    pub fields: BTreeMap<String, (usize, bool)>,
    pub constructors: BTreeMap<String, usize>,
}

pub(super) struct Analyzer<'a> {
    suspension: Option<async_forms::Suspension>,
    /// The next fixed fn's WIT export parameter hints (#385), taken by it.
    pending_param_hints: Option<Vec<Option<bool>>>,
    /// The current function declaration's default primitive return tag.
    /// Each fn shadows it, including an anonymous fn without a tag.
    pending_return_hint: Option<Nominal>,
    /// Analyzing compiler-authored source, which may access built-in type
    /// internals (design decision 2026-10-25).
    privileged: bool,
    private_slots: PrivateLayout,
    expander: &'a mut dyn super::ExpansionHost,
    origin: Option<super::SourceOrigin>,
    environment: Environment,
    phase: Phase,
    /// Shared with the source facts captured at each node; changed by copy
    /// on write (#319).
    locals: std::sync::Arc<HashMap<String, LocalBinding>>,
    /// Definitions linked in this fragment (#360). Privileged code links only
    /// to these: other modules don't export core's links.
    fragment_links: BTreeSet<usize>,
    fields: std::sync::Arc<HashMap<String, FieldBinding>>,
    /// Field declarations in an intrinsic type body, before methods bind a receiver.
    type_body_fields: Vec<(Global, Form, Vec<Form>, BindingId)>,
    /// The class value of the type whose inline method bodies (and closures
    /// created in them) are being analyzed: only those may access its mutable
    /// fields by name.
    field_owner: Option<BindingId>,
    function_scopes: std::sync::Arc<[std::sync::Arc<FunctionScope>]>,
    native_function_pools: Vec<u64>,
    native_pool_initializers: Vec<BTreeMap<Global, Hir>>,
    next: usize,
    next_loop: usize,
    analysis_depth: usize,
    // Count contexts including synthetic function bodies. Those do not
    // consume source nesting depth but must end top-level evaluation.
    // Directly evaluated do and def forms preserve top-level declaration
    // semantics. A compiled expression can intern nested dynamic Vars at
    // its own evaluation site, even when their function never runs.
    evaluation_depth: usize,
    /// Whether the next form analyzed is a top-level form (#960).
    top_level: bool,
    /// Whether the expansion of a top-level macro call is analyzed.
    expanding: bool,
    /// The forms of that expansion so far, with what they defined.
    expansion_forms: Vec<(Form, Vec<Global>)>,
    /// Whether that expansion has defined a macro.
    expansion_declares: bool,
    /// A nested change of namespace and the top-level forms after it.
    rest: Vec<Form>,
    dynamic_declarations: BTreeMap<Global, Hir>,
    analysis_contexts: Vec<super::AnalysisContext>,
    source_namespace: Option<(u64, Phase, String, std::sync::Arc<SourceNamespace>)>,
    namespace_snapshot: Option<std::sync::Arc<SourceNamespace>>,
    constant_definitions: super::resolve::DeclarationSnapshot,
    source_callables: Vec<Option<std::sync::Arc<SourceCallable>>>,
    source_nodes: Vec<Option<std::sync::Arc<SourceNode>>>,
    fragment_initializers: BTreeMap<Global, Hir>,
    in_once_initializer: bool,
    pattern_sites: Vec<(suss_reader::pattern::PatternLiteral, Global)>,
    catch_aliases: Vec<(Form, std::sync::Arc<LocalBinding>)>,
    target: Option<(LoopId, usize)>,
    method_recurrence: Vec<(LoopId, bool)>,
    primitive_methods: HashMap<LoopId, primitive_returns::Method>,
}
impl Analyzer<'_> {
    fn capture_source_namespace(&mut self) -> std::sync::Arc<SourceNamespace> {
        let namespace = self.environment.current_namespace(self.phase).to_owned();
        let generation = self.environment.source_generation();
        match &self.source_namespace {
            Some((version, phase, name, scope))
                if *version == generation && *phase == self.phase && *name == namespace =>
            {
                scope.clone()
            }
            _ => {
                let scope =
                    std::sync::Arc::new(SourceNamespace::capture(&self.environment, self.phase));
                self.source_namespace = Some((generation, self.phase, namespace, scope.clone()));
                scope
            }
        }
    }
    fn body(
        &mut self,
        forms: &[Form],
        span: Range<usize>,
        context: super::AnalysisContext,
        tail: bool,
    ) -> Result<Hir, Diagnostic> {
        // Intermediate forms discard their result; only the final form inherits
        // its caller context. A fragment itself is a sequence of statements.
        let top_level = std::mem::take(&mut self.top_level);
        let mut items = Vec::with_capacity(forms.len());
        for (index, form) in forms.iter().enumerate() {
            if top_level && let Some(change) = self.namespace_change(form) {
                self.rest.push(change);
                self.rest.extend_from_slice(&forms[index + 1..]);
                break;
            }
            self.top_level = top_level;
            items.push(self.form_in(
                form,
                if index + 1 < forms.len() {
                    super::AnalysisContext::Statement
                } else if forms.len() > 1 {
                    context.returning()
                } else {
                    context
                },
                tail && index + 1 == forms.len(),
            )?);
            if top_level { self.report_top_level(form)?; }
            if !self.rest.is_empty() {
                self.rest.extend_from_slice(&forms[index + 1..]);
                break;
            }
        }
        let ty = items.last().map_or(Type::Nil, |item| item.ty);
        Ok(Hir {
            source: None,
            span,
            metadata: Vec::new(),
            ty,
            kind: std::sync::Arc::new(Expression::Do(items)),
        })
    }
    /// The change of namespace that `form` is, if the caller continues there.
    fn namespace_change(&self, form: &Form) -> Option<Form> {
        if !self.origin.as_ref().is_some_and(super::SourceOrigin::is_continued) { return None; }
        super::source::namespace_change(form, &self.environment, self.phase)
    }
    /// Tell the macro host what a top-level form defined, once it is analyzed.
    fn report_top_level(&mut self, form: &Form) -> Result<(), Diagnostic> {
        // The forms of a `do` were reported one by one.
        if matches!(&form.kind, Kind::List(items) if matches!(items.first().map(|head| &head.kind),
            Some(Kind::Symbol(head)) if head.namespace.is_none() && head.name == "do")) { return Ok(()); }
        let Some(mut defined) = self.environment.take_definitions() else { return Ok(()) };
        if self.expanding {
            if self.expansion_declares { return self.report_definitions(form, &defined, true); }
            // An expansion is part of its call, and is reported with it.
            self.expander.charge_expansion_work(1, form.span.clone())?;
            self.expansion_forms.push((form.clone(), defined));
            return Ok(());
        }
        defined.splice(..0, std::mem::take(&mut self.expansion_forms).into_iter().flat_map(|(_, defined)| defined));
        self.report_definitions(form, &defined, false)
    }
    /// The expansion is about to define a macro, which can use what the
    /// expansion defined so far but nothing after it. So its forms count one by one.
    fn report_expansion(&mut self) -> Result<(), Diagnostic> {
        self.expansion_declares = true;
        for (form, defined) in std::mem::take(&mut self.expansion_forms) { self.report_definitions(&form, &defined, true)?; }
        Ok(())
    }
    fn report_definitions(&mut self, form: &Form, defined: &[Global], exact: bool) -> Result<(), Diagnostic> {
        let Some(origin) = &self.origin else { return Ok(()) };
        self.expander.defined(form, defined, self.environment.current_namespace(self.phase), origin, exact || origin.is_detached())
    }
    /// Build a reader constant through its captured compiler-owned core cell.
    fn tagged_literal<const N: usize>(
        &mut self, form: &Form, constructor: &str, parts: [i64; N],
    ) -> Result<Hir, Diagnostic> {
        let binding = self.environment.resolve(self.phase,
            &suss_reader::Symbol::namespaced("suss.core", constructor), form.span.clone())?;
        let global = self.environment.existing_core_link(binding.global())
            .ok_or_else(|| fail(form.span.clone(), "Tagged literal requires shipped core"))?;
        let callee = Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(global)) };
        let arguments = parts.into_iter().map(|part| Hir {
            source: None, span: form.span.clone(), metadata: vec![], ty: Type::Number,
            kind: std::sync::Arc::new(Expression::Literal(Literal::Long(part))),
        }).collect();
        Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(), ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Call { callee: Box::new(callee), arguments }) })
    }
    /// Hoist an immutable Pattern to a private rooted cell. Every read site
    /// owns one object across loops and closures; subsequent compilations use
    /// fresh deterministic environment cells, never a process address.
    fn pattern_literal(&mut self, form: &Form, value: &suss_reader::pattern::PatternLiteral) -> Result<Hir, Diagnostic> {
        self.expander.charge_expansion_work(self.pattern_sites.len() as u64 + 1, form.span.clone())?;
        let node = |kind| Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
            kind: std::sync::Arc::new(kind) };
        if let Some((_, cell)) = self.pattern_sites.iter().find(|(site, _)| site == value) {
            return Ok(node(Expression::Global(cell.clone())));
        }
        let binding = self.environment.resolve(self.phase,
            &suss_reader::Symbol::namespaced("suss.core", "pattern-from-source"), form.span.clone())?;
        let helper = self.environment.existing_core_link(binding.global())
            .ok_or_else(|| fail(form.span.clone(), "Pattern literal requires shipped core"))?;
        let arguments = vec![self.literal_form(form, Literal::String(value.source().units().to_vec())),
            self.literal_form(form, Literal::Long(i64::from(value.source().flags())))];
        let construction = node(Expression::Call { callee: Box::new(node(Expression::Global(helper))), arguments });
        let cell = self.environment.constant_cell(self.phase);
        self.pattern_sites.push((value.clone(), cell.clone()));
        let initialize = node(Expression::Definition { compiler_root: false, bindable: None, result: None, constant: None, global: cell.clone(),
            name_metadata: vec![], name_span: form.span.clone(), docstring: None,
            initializer: Some(Box::new(construction)), once: true, linked: None });
        self.fragment_initializers.insert(cell.clone(), initialize);
        Ok(node(Expression::Global(cell)))
    }
    /// Exact literals retain their integer fields and Decimal's signed scale.
    fn exact_literal(&mut self, form: &Form, number: &suss_reader::forms::ExactNumber) -> Result<Hir, Diagnostic> {
        if let suss_reader::forms::ExactValue::Integer { value, big } = &number.value {
            let (_, limbs) = value.to_u32_digits();
            return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
                ty: Type::Number, kind: std::sync::Arc::new(Expression::Literal(Literal::BigInt {
                    negative: num_traits::Signed::is_negative(value), limbs, big_integer: !big,
                })) });
        }
        if let suss_reader::forms::ExactValue::Ratio { numerator, denominator } = &number.value {
            return Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
                ty: Type::Number, kind: std::sync::Arc::new(Expression::Literal(Literal::Ratio {
                    negative: num_traits::Signed::is_negative(numerator), numerator: numerator.to_u32_digits().1,
                    denominator: denominator.to_u32_digits().1,
                })) });
        }
        let suss_reader::forms::ExactValue::Decimal { unscaled, scale } = &number.value else { unreachable!() };
        Ok(Hir { source: None, span: form.span.clone(), metadata: form.metadata.clone(),
            ty: Type::Number, kind: std::sync::Arc::new(Expression::Literal(Literal::Decimal {
                negative: num_traits::Signed::is_negative(unscaled), unscaled: unscaled.to_u32_digits().1, scale: *scale,
            })) })
    }
    fn form(&mut self, form: &Form) -> Result<Hir, Diagnostic> {
        self.form_in(form, super::AnalysisContext::Expression, false)
    }
    fn analyzed_body(
        &mut self,
        forms: &[Form],
        span: Range<usize>,
        context: super::AnalysisContext,
        tail: bool,
    ) -> Result<Hir, Diagnostic> {
        // Analyzer-generated do syntax has genuine source facts and context,
        // while its children retain their ordinary bounded analysis frames.
        // Do not charge an additional source nesting level for this wrapper.
        let mut body_forms = vec![Form {
            kind: Kind::Symbol(suss_reader::Symbol {
                namespace: None,
                name: "do".into(),
            }),
            span: span.clone(),
            metadata: vec![],
        }];
        body_forms.extend_from_slice(forms);
        let body_form = Form {
            kind: Kind::List(body_forms),
            span,
            metadata: vec![],
        };
        self.analysis_contexts.push(context);
        let result = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
            self.expand_or_analyze(&body_form, context, tail, None)
        });
        self.analysis_contexts.pop();
        result.map(|mut body| {
            let source = body.source.as_mut().expect("analyzed source body");
            std::sync::Arc::make_mut(source).is_body = true;
            body
        })
    }
    fn form_in(
        &mut self,
        form: &Form,
        context: super::AnalysisContext,
        tail: bool,
    ) -> Result<Hir, Diagnostic> {
        self.form_in_named(form, context, tail, None)
    }
    fn form_in_named(
        &mut self,
        form: &Form,
        context: super::AnalysisContext,
        tail: bool,
        name_hint: Option<&Form>,
    ) -> Result<Hir, Diagnostic> {
        // Recursive re-expansion consumes the enclosing request budget. The
        // growable stack below protects native analysis without imposing a
        // fixed language-level nesting ceiling.
        self.expander.charge_expansion_work(1, form.span.clone())?;
        let previous_origin = self.origin.clone();
        let has_template = self.analysis_depth == 0 && super::syntax_quote::has_template_metered(
            form, &mut |work| self.expander.charge_expansion_work(work, form.span.clone()),
        )?;
        let reader_form = if has_template {
            let expander = &mut *self.expander;
            let mut meter = |work| expander.charge_expansion_work(work, form.span.clone());
            let mut reader = self.environment.reader_state.clone();
            let raw = reader.expand_with_origin_metered(
                form,
                &self.environment,
                self.phase,
                self.origin.as_ref(),
                &mut meter,
            )?;
            // Replay the same initial counter against verified indexing data;
            // this does not allocate another set of observable generated IDs.
            let mut replay = self.environment.reader_state.clone();
            let located = if let Some(origin) = &self.origin {
                origin.reader_tree_metered(form, &mut meter)?
            } else {
                super::clone_form_metered(form, &mut meter)?
            };
            let located = replay.expand_with_origin_metered(&located, &self.environment, self.phase, None, &mut meter)?;
            if reader != replay {
                return Err(fail(
                    form.span.clone(),
                    "Reader provenance generated IDs diverged",
                ));
            }
            let lowered = super::syntax_quote::lower_generated_metered(&raw, &mut meter)?;
            let origin = self
                .origin
                .clone()
                .unwrap_or_else(|| super::SourceOrigin::new("", None));
            let lowered_source = super::clone_form_metered(&lowered, &mut meter)?;
            self.origin = Some(origin.with_reader_expansion(lowered_source, located));
            self.environment.reader_state = reader;
            Some(lowered)
        } else {
            None
        };
        let form = reader_form.as_ref().unwrap_or(form);
        if self.analysis_depth == 0 {
            // The pinned analyzer refreshes &env's namespace between top-level
            // forms, not after each nested def. Keep resolution's live catalog
            // separate so recursive definitions still resolve provisionally.
            self.namespace_snapshot = Some(self.capture_source_namespace());
            self.constant_definitions = self.environment.declaration_snapshot();
        }
        self.analysis_depth += 1;
        self.analysis_contexts.push(context);
        let result = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
            self.expand_or_analyze(form, context, tail, name_hint)
        });
        self.analysis_depth -= 1;
        self.analysis_contexts.pop();
        self.origin = previous_origin;
        if self.analysis_contexts.len() == self.evaluation_depth && name_hint.is_none()
            && !self.dynamic_declarations.is_empty() {
            let mut block = std::mem::take(&mut self.dynamic_declarations)
                .into_values().collect::<Vec<_>>();
            block.push(result?);
            return Ok(self.do_hir(form, block));
        }
        result
    }
}
fn free_bindings(hir: &Hir, bound: &BTreeSet<BindingId>, free: &mut BTreeSet<BindingId>) {
    match &*hir.kind {
        Expression::Assign { value, .. } => free_bindings(value, bound, free),
        Expression::DynamicScope { bindings, body, .. }
        | Expression::AsyncDynamicScope { bindings, body, .. } => {
            for (_, value) in bindings {
                free_bindings(value, bound, free);
            }
            free_bindings(body, bound, free);
        }
        Expression::Throw(value) | Expression::NilTest(value) | Expression::Await { value } => {
            free_bindings(value, bound, free)
        }
        Expression::AsyncTry {
            body,
            handler,
            cleanup,
            payload,
        } => {
            free_bindings(body, bound, free);
            if let Some(handler) = handler {
                let mut bound = bound.clone();
                if let Some(payload) = payload {
                    bound.insert(payload.id);
                }
                free_bindings(handler, &bound, free);
            }
            if let Some(cleanup) = cleanup {
                free_bindings(cleanup, bound, free);
            }
        }
        Expression::Try { regions } => {
            for region in regions {
                free_bindings(region, bound, free);
            }
        }
        Expression::Definition {
            initializer: Some(value),
            ..
        } => free_bindings(value, bound, free),
        Expression::Local(id) => {
            if !bound.contains(id) {
                free.insert(*id);
            }
        }
        Expression::Function { captures, .. }
        | Expression::GeneralFunction { captures, .. }
        | Expression::Future { captures, .. } => {
            for id in captures {
                if !bound.contains(id) {
                    free.insert(*id);
                }
            }
        }
        Expression::LetFn { bindings, body } => {
            let mut bound = bound.clone();
            bound.extend(bindings.iter().map(|binding| binding.id));
            for binding in bindings { free_bindings(&binding.value, &bound, free); }
            free_bindings(body, &bound, free);
        }
        Expression::Let { bindings, body } | Expression::Loop { bindings, body, .. } => {
            let mut bound = bound.clone();
            for binding in bindings {
                free_bindings(&binding.value, &bound, free);
                bound.insert(binding.id);
            }
            free_bindings(body, &bound, free);
        }
        Expression::If {
            condition,
            consequent,
            alternative,
        } => {
            for item in [condition, consequent, alternative] {
                free_bindings(item, bound, free);
            }
        }
        Expression::Recur {
            arguments: items, ..
        }
        | Expression::Do(items)
        | Expression::Arithmetic {
            arguments: items, ..
        }
        | Expression::Bitwise {
            arguments: items, ..
        }
        | Expression::Comparison {
            arguments: items, ..
        }
        | Expression::Array {
            arguments: items, ..
        }
        | Expression::Nominal {
            arguments: items, ..
        } => {
            for item in items {
                free_bindings(item, bound, free);
            }
        }
        Expression::Call { callee, arguments } => {
            free_bindings(callee, bound, free);
            for arg in arguments {
                free_bindings(arg, bound, free);
            }
        }
        _ => {}
    }
}
/// Analyze selected forms using an explicit phase-specific namespace environment.
/// The var a REPL displays for an input whose value is a `def`'s, as Clojure's
/// `def` returns its var (#288).
#[derive(Debug, Clone)]
pub struct ResultDefinition {
    pub global: Global,
    /// The `def` is a `defonce`, or one branch of an `if` whose other branch
    /// is nil, as in `defmulti`'s expansion, so a nil value means it did not
    /// run.
    pub conditional: bool,
}
/// Find it through `do`, `let` and `binding` bodies, such as the scope each
/// input runs in.
pub(crate) fn result_definition(hir: &Hir) -> Option<ResultDefinition> {
    if let Some(global) = hir.source.as_ref().and_then(|source| source.declaration_placeholder.clone()) {
        return Some(ResultDefinition { global, conditional: false });
    }
    match &*hir.kind {
        // A repeated defonce returns nil without defining, as Clojure's does.
        Expression::Definition { global, once, .. } => Some(ResultDefinition {
            global: global.clone(),
            conditional: *once,
        }),
        Expression::Do(items) => items.last().and_then(result_definition),
        Expression::Let { body, .. } => result_definition(body),
        // A `binding` body is a thunk the scope calls.
        Expression::DynamicScope { body, .. } => match &*body.kind {
            Expression::Function { parameters, body, .. } if parameters.is_empty() => {
                result_definition(body)
            }
            _ => result_definition(body),
        },
        Expression::If {
            consequent,
            alternative,
            ..
        } => {
            let nil = |hir: &Hir| matches!(&*hir.kind, Expression::Literal(Literal::Nil));
            let branch = if nil(alternative) {
                consequent
            } else if nil(consequent) {
                alternative
            } else {
                return None;
            };
            result_definition(branch).map(|definition| ResultDefinition {
                conditional: true,
                ..definition
            })
        }
        _ => None,
    }
}
pub fn analyze(forms: &[Form], span: Range<usize>) -> Result<Hir, Diagnostic> {
    analyze_in(forms, span, &Environment::default(), Phase::Runtime)
}
pub fn analyze_in(
    forms: &[Form],
    span: Range<usize>,
    environment: &Environment,
    phase: Phase,
) -> Result<Hir, Diagnostic> {
    Ok(prepare(forms, span, environment, phase)?.0)
}
/// Analyze with a private environment snapshot; failure cannot mutate caller state.
pub(crate) fn prepare(
    forms: &[Form],
    span: Range<usize>,
    environment: &Environment,
    phase: Phase,
) -> Result<(Hir, Environment), Diagnostic> {
    prepare_with_expander(forms, span, environment, phase, &mut super::NoExpansion)
}
pub(crate) fn prepare_with_expander(
    forms: &[Form],
    span: Range<usize>,
    environment: &Environment,
    phase: Phase,
    expander: &mut dyn super::ExpansionHost,
) -> Result<(Hir, Environment), Diagnostic> {
    prepare_with_origin(forms, span, environment, environment, phase, expander, None, &mut Vec::new())
}
pub(crate) fn prepare_with_origin(
    forms: &[Form],
    span: Range<usize>,
    before: &Environment,
    environment: &Environment,
    phase: Phase,
    expander: &mut dyn super::ExpansionHost,
    origin: Option<&super::SourceOrigin>,
    rest: &mut Vec<Form>,
) -> Result<(Hir, Environment), Diagnostic> {
    prepare_fragment(forms, span, before, environment, phase, expander, origin, &mut (0, 0), Default::default(), rest)
}

/// Fragments lowered together must share a supply of local and loop IDs.
pub(crate) fn prepare_fragment(
    forms: &[Form],
    span: Range<usize>,
    before: &Environment,
    environment: &Environment,
    phase: Phase,
    expander: &mut dyn super::ExpansionHost,
    origin: Option<&super::SourceOrigin>,
    ids: &mut (usize, usize),
    private_slots: PrivateLayout,
    rest: &mut Vec<Form>,
) -> Result<(Hir, Environment), Diagnostic> {
    let mut analyzer = Analyzer {
        suspension: None,
        pending_param_hints: None,
        pending_return_hint: None,
        private_slots,
        privileged: origin.is_some_and(|origin| origin.is_privileged()),
        expander,
        origin: origin.cloned(),
        environment: environment.clone(),
        phase,
        locals: Default::default(),
        fields: Default::default(),
        type_body_fields: Vec::new(),
        field_owner: None,
        function_scopes: Vec::new().into(),
        native_function_pools: Vec::new(),
        native_pool_initializers: Vec::new(),
        next: ids.0,
        next_loop: ids.1,
        analysis_depth: 0,
        evaluation_depth: 0,
        top_level: true,
        expanding: false,
        expansion_forms: Vec::new(),
        expansion_declares: false,
        rest: Vec::new(),
        dynamic_declarations: BTreeMap::new(),
        analysis_contexts: Vec::new(),
        source_namespace: None,
        fragment_links: BTreeSet::new(),
        namespace_snapshot: None,
        constant_definitions: Default::default(),
        source_callables: Vec::new(),
        source_nodes: Vec::new(),
        fragment_initializers: BTreeMap::new(),
        in_once_initializer: false,
        pattern_sites: Vec::new(),
        catch_aliases: Vec::new(),
        target: None,
        method_recurrence: Vec::new(),
        primitive_methods: HashMap::new(),
    };
    if origin.is_some_and(|origin| origin.native_owner().is_some()) {
        let pool=analyzer.environment.native_function_pool();
        analyzer.native_function_pools.push(pool);
        analyzer.native_pool_initializers.push(BTreeMap::new());
    }
    // The frame's own forms take the fragment's extent, not the source's, so
    // a fragment's IR and cache key do not change with the rest of its file.
    let extent = match (forms.first(), forms.last()) {
        (Some(first), Some(last)) => first.span.start..last.span.end,
        _ => span.clone(),
    };
    let tracked = phase == Phase::Runtime
        && origin.is_some_and(|origin| !origin.is_privileged() && origin.native_owner().is_none());
    if tracked { analyzer.environment.track_definitions(); }
    let mut hir = analyzer.body(forms, span, super::AnalysisContext::Statement, false)?;
    analyzer.environment.untrack_definitions();
    // Mark the converted declaration before namespace/native-pool wrappers.
    // Only its result definition owns the staging write; initializer bodies,
    // declaration metadata and hidden helper definitions remain real writes.
    if origin.is_some_and(super::SourceOrigin::is_macro_definition) {
        fn mark_metadata(hir: &mut Hir, staged: bool) {
            match hir.kind_mut() {
                Expression::Let { body, .. } => mark_metadata(body, staged),
                Expression::Do(items) if !items.is_empty() => mark_metadata(items.last_mut().unwrap(), staged),
                Expression::Nominal { operation: Nominal::VarMetadataDefine { staged: flag, .. }, .. } => *flag = staged,
                _ => {}
            }
        }
        fn mark_root(hir: &mut Hir, staged: bool) -> Result<(), Diagnostic> {
            let span = hir.span.clone();
            match hir.kind_mut() {
                Expression::Definition { compiler_root, result, .. } => {
                    *compiler_root = true;
                    if let Some(result) = result { mark_metadata(result, staged); }
                    Ok(())
                }
                Expression::Do(items) if !items.is_empty() => mark_root(items.last_mut().unwrap(), staged),
                _ => Err(Diagnostic { span, message: "Converted macro definition lost its root declaration".into() }),
            }
        }
        mark_root(&mut hir, origin.is_some_and(super::SourceOrigin::is_staged_macro_definition))?;
    }
    let source_span = hir.span.clone();
    division_overloads::annotate(&mut hir, &analyzer.primitive_methods,
        &mut |work| analyzer.expander.charge_expansion_work(work, source_span.clone()))?;
    if let Expression::Do(items) = &*hir.kind {
        super::analysis_record::analyzed_forms(origin, items);
    }
    let mut hir = analyzer.namespace_frame(before, extent, hir)?;
    if let Some(initializers)=analyzer.native_pool_initializers.pop() {
        hir=Analyzer::initialize_native_pool(hir,initializers);
    }
    if !analyzer.fragment_initializers.is_empty() {
        let mut initializers = analyzer.fragment_initializers.into_values().collect::<Vec<_>>();
        let ty = hir.ty;
        let span = hir.span.clone();
        let metadata = hir.metadata.clone();
        initializers.push(hir);
        hir = Hir {
            source: None,
            span,
            metadata,
            ty,
            kind: std::sync::Arc::new(Expression::Do(initializers)),
        };
    }
    *ids = (analyzer.next, analyzer.next_loop);
    *rest = analyzer.rest;
    Ok((hir, analyzer.environment))
}

/// A function expression with no captures, as a top-level `fn` is, also
/// inside the callable-signature wrapper: a direct-linkable definition (#360).
fn capture_free_function(hir: &Hir) -> bool {
    capture_free_result(hir, &[])
}
/// Whether `hir`'s value is a capture-free fn, made there or bound by one of
/// the enclosing lets in `scope`, as a named or multi-arity fn's lowering
/// answers one of its bindings. A fn that captures a binding (#460), as in
/// `(let [g (fn …)] (fn [x] (g x)))`, isn't one: callers' links can't call it.
fn capture_free_result<'a>(hir: &'a Hir, scope: &[&'a Binding]) -> bool {
    match &*hir.kind {
        Expression::Function { captures, .. } | Expression::GeneralFunction { captures, .. } => captures.is_empty(),
        Expression::Local(id) => scope.iter().rev().find(|binding| binding.id == *id)
            .is_some_and(|binding| capture_free_result(&binding.value, &[])),
        Expression::Do(items) => items.last().is_some_and(|last| capture_free_result(last, scope)),
        Expression::Let { bindings, body } => {
            let mut inner = scope.to_vec();
            inner.extend(bindings.iter());
            capture_free_result(body, &inner)
        }
        _ => false,
    }
}
/// A `fn` form: `fn`, `fn*` or core's `fn`, before analysis (#360).
fn fn_form(form: &Form) -> bool {
    let Kind::List(items) = &form.kind else { return false };
    matches!(items.first().map(|item| &item.kind), Some(Kind::Symbol(symbol))
        if matches!(symbol.name.as_str(), "fn" | "fn*")
            && symbol.namespace.as_deref().is_none_or(|namespace| matches!(namespace, "suss.core" | "cljs.core" | "clojure.core")))
}
/// A direct link's var slot and definition, packed into one operand (#360).
pub(crate) fn link_pair(slot: usize, definition: usize) -> usize {
    (slot << 32) | definition
}
pub(crate) fn link_parts(link: usize) -> (usize, usize) {
    (link >> 32, link & 0xffff_ffff)
}

/// The cast a parameter's `^long` or `^double` tag asks for (#385).
fn primitive_hint(parameter: &Parameter) -> Result<Option<Nominal>, Diagnostic> {
    primitive_tag(&Form { span: parameter.span.clone(), metadata: parameter.metadata.clone(), kind: Kind::Nil })
}
fn primitive_tag(carrier: &Form) -> Result<Option<Nominal>, Diagnostic> {
    primitive_tag_key(carrier, "tag")
}
fn primitive_tag_key(carrier: &Form, metadata_key: &str) -> Result<Option<Nominal>, Diagnostic> {
    if carrier.metadata.is_empty() {
        return Ok(None);
    }
    let pairs = quotes::reader_metadata_pairs(carrier)?;
    for index in (0..pairs.len()).step_by(2) {
        if matches!(&pairs[index].kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == metadata_key) {
            if let Kind::Symbol(tag) = &pairs[index + 1].kind {
                if tag.namespace.is_none() {
                    return Ok(match tag.name.as_str() {
                        "long" => Some(Nominal::LongCast),
                        "double" => Some(Nominal::DoubleCast),
                        _ => None,
                    });
                }
            }
        }
    }
    Ok(None)
}

/// Whether a `(fn* ...)` form's operator carries a true `:once`, as
/// `^:once fn*` or `^{:once true} fn*`. Clojure reads the flag there, and
/// its `fn` macro drops it.
fn once_operator(form: &Form) -> bool {
    let Kind::List(parts) = &form.kind else { return false };
    let Some(operator) = parts.first() else { return false };
    operator.metadata.iter().any(|metadata| match &metadata.kind {
        Kind::Keyword(key) => key.namespace.is_none() && key.name == "once",
        Kind::Map(entries) => entries.chunks(2).any(|entry| matches!(entry,
            [Form { kind: Kind::Keyword(key), .. }, value]
                if key.namespace.is_none() && key.name == "once"
                    && !matches!(value.kind, Kind::Nil | Kind::Bool(false)))),
        _ => false,
    })
}
