//! Emit only verified IR. Operands are local value IDs, never source expressions.
mod cached_checks;
mod closures;
mod imports;
mod module;
mod nominal;
mod scalars;
use std::collections::HashMap;
mod r#async;
mod structured;
mod unboxed;
mod captures;
mod primitive;
use super::{
    hir::{Arithmetic, ArrayOperation, Literal, Nominal, Type},
    ir::{self, ClosureBody, Function as IrFunction, GeneralClosureBody, FutureBody, Operation, Terminator},
    Diagnostic,
};
use crate::runtime_abi;
use std::{borrow::Cow, collections::BTreeSet};
use wasm_encoder::*;
const VALUE: ValType = ValType::Ref(RefType::EQREF);
/// `object-method-invoke-N` (#378): a method call with N arguments after this.
fn object_method_invoke_name(n: usize) -> &'static str {
    const NAMES: [&str; runtime_abi::MAX_FIXED as usize] = [
        "object-method-invoke-0", "object-method-invoke-1", "object-method-invoke-2", "object-method-invoke-3",
        "object-method-invoke-4", "object-method-invoke-5", "object-method-invoke-6", "object-method-invoke-7",
    ];
    NAMES[n]
}
/// `object-method-site-N` and `object-method-call-N` (#462), as above.
fn object_method_site_name(n: usize) -> &'static str {
    const NAMES: [&str; runtime_abi::MAX_FIXED as usize] = [
        "object-method-site-0", "object-method-site-1", "object-method-site-2", "object-method-site-3",
        "object-method-site-4", "object-method-site-5", "object-method-site-6", "object-method-site-7",
    ];
    NAMES[n]
}
fn object_method_call_name(n: usize) -> &'static str {
    const NAMES: [&str; runtime_abi::MAX_FIXED as usize] = [
        "object-method-call-0", "object-method-call-1", "object-method-call-2", "object-method-call-3",
        "object-method-call-4", "object-method-call-5", "object-method-call-6", "object-method-call-7",
    ];
    NAMES[n]
}

/// Globals per cached named-read site: its immutable `NAMED_SITE` struct (#378).
const FIELD_SITE_GLOBALS: u32 = 1;

// A protocol site keeps a few descriptors without changing the monomorphic
// hit path. Two covered a chunked pipeline's LazySeq/ChunkedCons pair, but
// `seq` meets a vector's ChunkedSeq there as well, and three types at a
// two-way site miss on every call (#801).
const PROTOCOL_SITE_WAYS: u32 = 4;
const METHOD_SITE_GLOBALS: u32 = 3 * PROTOCOL_SITE_WAYS;

fn protocol_site_lookup(
    function: &mut Function,
    cache: u32,
    epoch: u32,
    descriptor: &[Instruction<'_>],
    lookup: &[Instruction<'_>],
) {
    use Instruction::*;
    for way in (0..PROTOCOL_SITE_WAYS).map(|way| cache + 3 * way) {
        for instruction in descriptor {
            function.instruction(instruction);
        }
        for instruction in [
            GlobalGet(way), RefEq, GlobalGet(way + 2), GlobalGet(epoch),
            I32Eq, I32And, If(BlockType::Result(VALUE)),
            GlobalGet(way + 1), Else,
        ] {
            function.instruction(&instruction);
        }
    }
    // Evaluate the lookup before changing the cache. Its result stays on
    // the stack while each entry moves one way down, dropping the last.
    for instruction in lookup {
        function.instruction(instruction);
    }
    for global in (0..3 * (PROTOCOL_SITE_WAYS - 1)).rev() {
        function.instruction(&GlobalGet(cache + global));
        function.instruction(&GlobalSet(cache + 3 + global));
    }
    function.instruction(&GlobalSet(cache + 1));
    for instruction in descriptor {
        function.instruction(instruction);
    }
    for instruction in [
        GlobalSet(cache), GlobalGet(epoch), GlobalSet(cache + 2),
        GlobalGet(cache + 1),
    ] {
        function.instruction(&instruction);
    }
    for _ in 0..PROTOCOL_SITE_WAYS {
        function.instruction(&End);
    }
}

fn arithmetic_name(
    operator: Arithmetic,
    arguments: &[ir::ValueId],
    coercing: bool,
    primitive_overload: bool,
    function: &IrFunction,
) -> &'static str {
    if operator == Arithmetic::Divide && !coercing {
        return if primitive_overload { "checked-divide-primitive" } else { "checked-divide" };
    }
    if operator == Arithmetic::Subtract && !coercing && primitive_overload {
        return "checked-subtract-primitive";
    }
    let numeric = arguments
        .iter()
        .all(|arg| function.values[arg.0].ty == Type::Number);
    match (operator, numeric) {
        // Checked unary + and * only check their operand, even a typed Number.
        (Arithmetic::Add, _) if arguments.len() == 1 && !coercing => "checked-identity-add",
        (Arithmetic::Multiply, _) if arguments.len() == 1 && !coercing => {
            "checked-identity-multiply"
        }
        (Arithmetic::Add, true) => "number-add",
        (Arithmetic::Subtract, true) => "number-subtract",
        (Arithmetic::Multiply, true) => "number-multiply",
        (Arithmetic::Divide, true) => "number-divide",
        (Arithmetic::Negate, true) => "number-negate",
        (Arithmetic::Add, false) if coercing => "value-add",
        (Arithmetic::Subtract, false) if coercing => "value-subtract",
        (Arithmetic::Multiply, false) if coercing => "value-multiply",
        (Arithmetic::Divide, false) if coercing => "value-divide",
        (Arithmetic::Negate, false) if coercing => "value-negate",
        // Clojure operand checks (#286).
        (Arithmetic::Add, false) => "checked-add",
        (Arithmetic::Subtract, false) => "checked-subtract",
        (Arithmetic::Multiply, false) => "checked-multiply",
        (Arithmetic::Divide, false) => "checked-divide",
        (Arithmetic::Negate, false) => "checked-negate",
    }
}
/// Passive data segments holding long string literals, one per distinct value.
#[derive(Default)]
struct LiteralData {
    segments: Vec<Vec<u8>>,
    indices: std::collections::BTreeMap<Vec<u16>, u32>,
}
impl LiteralData {
    fn segment(&mut self, units: &[u16]) -> u32 {
        if let Some(index) = self.indices.get(units) {
            return *index;
        }
        let index = self.segments.len() as u32;
        self.segments.push(units.iter().flat_map(|unit| unit.to_le_bytes()).collect());
        self.indices.insert(units.to_vec(), index);
        index
    }
}
/// The longest string literal whose global has a constant initializer, kept on
/// a bounded operand stack; a longer one comes from a passive data segment.
const SMALL_LITERAL: usize = 64;
// Literal units and indices are compiler-checked, unlike public mutable string
// storage calls. Each distinct literal is one global of its fragment (#442), so
// evaluating it reads the global instead of allocating a string: a small
// literal's global is immutable, and a larger one's is filled on its first
// evaluation. Strings are written only while they're built (`string-new`,
// `string-set-unit`), never after, so evaluations can share one.
fn emit_utf16_literal(
    function: &mut Function,
    data: &mut LiteralData,
    literals: &std::collections::HashMap<Vec<u16>, u32>,
    units: &[u16],
    local: u32,
    span: &std::ops::Range<usize>,
) -> Result<(), Diagnostic> {
    use Instruction::*;
    let fail = |message: &str| Diagnostic { span: span.clone(), message: message.into() };
    let length = i32::try_from(units.len()).map_err(|_| fail("UTF16 literal exceeds signed runtime length"))?;
    let global = *literals.get(units).ok_or_else(|| fail("uncollected string literal"))?;
    if units.len() > SMALL_LITERAL {
        function
            .instruction(&GlobalGet(global))
            .instruction(&RefIsNull)
            .instruction(&If(BlockType::Empty))
            .instruction(&I32Const(0))
            .instruction(&I32Const(length))
            .instruction(&ArrayNewData {
                array_type_index: runtime_abi::STRING,
                array_data_index: data.segment(units),
            })
            .instruction(&GlobalSet(global))
            .instruction(&End);
    }
    function.instruction(&GlobalGet(global)).instruction(&LocalSet(local));
    Ok(())
}
/// A string literal's global: immutable with a constant initializer for a small
/// literal, or null until its first evaluation fills it.
fn literal_global(units: &[u16]) -> (GlobalType, ConstExpr) {
    let string = |nullable| ValType::Ref(RefType { nullable, heap_type: HeapType::Concrete(runtime_abi::STRING) });
    if units.len() <= SMALL_LITERAL {
        let mut init: Vec<_> = units.iter().map(|unit| Instruction::I32Const(i32::from(*unit))).collect();
        init.push(Instruction::ArrayNewFixed { array_type_index: runtime_abi::STRING, array_size: units.len() as u32 });
        (GlobalType { val_type: string(false), mutable: false, shared: false }, ConstExpr::extended(init))
    } else {
        (
            GlobalType { val_type: string(true), mutable: true, shared: false },
            ConstExpr::ref_null(HeapType::Concrete(runtime_abi::STRING)),
        )
    }
}
pub fn emit(ir: &IrFunction) -> Result<Vec<u8>, Diagnostic> {
    ir::verify(ir)?;
    emit_verified(ir)
}
pub(super) use module::{emit_verified, emit_module};

fn collect_bodies<'a>(
    function: &'a IrFunction,
    bodies: &mut Vec<&'a ClosureBody>,
    dispatchers: &mut Vec<&'a GeneralClosureBody>,
    futures: &mut Vec<&'a FutureBody>,
) {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
    for block in &function.blocks {
        for inst in &block.instructions {
            match &inst.operation {
                Operation::MakeFuture { body, .. } => {
                    futures.push(body);
                    collect_bodies(&body.continuation.function, bodies, dispatchers, futures);
                }
                Operation::MakeClosure { body, .. } => {
                    bodies.push(body);
                    collect_bodies(&body.function, bodies, dispatchers, futures);
                }
                Operation::MakeGeneralClosure { body, .. } => {
                    dispatchers.push(body);
                    for method in &body.methods {
                        bodies.push(method);
                        collect_bodies(&method.function, bodies, dispatchers, futures);
                    }
                }
                _ => {}
            }
        }
    }
    });
}
/// Where a function body begins: the fragment's `eval`, a resumable future's
/// universal continuation, or a method of a function definition, whose
/// parameters are its closure and its arguments (ADR-0004).
#[derive(Clone, Copy)]
enum Entry {
    Eval,
    Future,
    Method(usize),
    Primitive(usize),
}
/// What every function in one fragment needs to know about the others.
struct Context<'a> {
    names: &'a [&'a str],
    globals: &'a [super::resolve::Global],
    cell_base: u32,
    sentinels: u32,
    bodies: &'a [&'a ClosureBody],
    dispatchers: &'a [&'a GeneralClosureBody],
    futures: &'a [&'a FutureBody],
    layout: &'a Layout,
    links: &'a Links,
    /// Cached core field read sites, by (function, result): their first global.
    field_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    length_sites: &'a std::collections::HashSet<(usize, u32)>,
    /// Keyword literal caches, by keyword cell number: their global (#387).
    keyword_caches: &'a std::collections::HashMap<usize, u32>,
    /// String literals, by their units: their global (#442).
    literals: &'a std::collections::HashMap<Vec<u16>, u32>,
    /// Exact-number caches by shared original IR site, retained through inlining.
    /// Keys are emission-local; only deterministic indices enter the artifact.
    exact_literals: &'a std::collections::HashMap<usize, u32>,
    /// Cached closure call sites: their first global (#378).
    call_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    /// The call sites, by first global, that keep a protocol site's number of callees (#801).
    wide_call_sites: &'a std::collections::HashSet<u32>,
    /// Cached construction and scalar guard sites: their first global (#378).
    construct_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    native_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    /// Callee checks outside direct links: the first global of the call site they guard (#801).
    callee_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    /// `instance?` sites: the global of their last source class, then its descriptor (#801).
    instance_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    /// Cached method call sites: their first global (#462).
    object_call_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    /// The module's rest-seq construction site: its first global (#466).
    rest_site: Option<u32>,
    /// Cached protocol method lookup sites: their first global; the epoch.
    method_sites: &'a std::collections::HashMap<(usize, u32), u32>,
    epoch_global: u32,
    not_callable_global: Option<u32>,
    primitive: &'a primitive::Types,
    primitive_sites: &'a std::collections::HashMap<(usize, u32), u32>,
}
/// One function definition (`fn`): its closures' capture struct, its code
/// struct global and its entries (ADR-0004).
struct Definition {
    /// Methods as (body index, arity including any rest parameter, variadic).
    methods: Vec<(usize, usize, bool)>,
    rest_class: Option<super::resolve::Global>,
    structure: u32,
    global: u32,
    /// Captures held as fields; a general closure's self reference is its
    /// closure parameter instead.
    captures: usize,
    capture_reprs: Vec<unboxed::Repr>,
    self_capture: bool,
    /// The captures a once closure clears (`ClearCapture`), as Clojure's
    /// `^:once fn*` clears its closed-over locals (#660): mutable, boxed fields.
    clears: std::collections::BTreeSet<usize>,
    spread: u32,
    entries: [u32; runtime_abi::MAX_FIXED as usize + 1],
    name: Option<Vec<u16>>,
}
/// Functions after the futures: single-method spread entries and variadic adapters.
enum Extra {
    Spread(usize),
    Adapter { definition: usize, arity: usize },
    Primitive(usize),
}
struct Layout {
    definitions: Vec<Definition>,
    /// General closures in collection order; general closure j is definition j.
    generals: Vec<*const GeneralClosureBody>,
    /// For each single-method closure body, in collection order, its definition.
    singles: Vec<(*const ClosureBody, usize)>,
    /// Per body: its function type, and its definition.
    body_types: Vec<u32>,
    body_definitions: Vec<usize>,
    primitive_entries: Vec<Option<u32>>,
    extras: Vec<Extra>,
}
/// The capture indices a closure body clears (#660).
fn cleared_captures(function: &IrFunction) -> std::collections::BTreeSet<usize> {
    function.blocks.iter().flat_map(|block| &block.instructions).filter_map(|inst| match inst.operation {
        Operation::ClearCapture { index } => Some(index),
        _ => None,
    }).collect()
}
impl Layout {
    fn new(
        bodies: &[&ClosureBody],
        singles: &[&ClosureBody],
        dispatchers: &[&GeneralClosureBody],
        futures: usize,
        names: &[&str],
        first_type: u32,
        first_global: u32,
    ) -> Result<Self, &'static str> {
        let max = runtime_abi::MAX_FIXED as usize;
        let body_index = |body: &ClosureBody| {
            bodies.iter().position(|candidate| std::ptr::eq(*candidate, body)).expect("collected body")
        };
        let function = |index: usize| u32::try_from(names.len() + 1 + index).map_err(|_| "Too many functions");
        let import = |name: &str| names.iter().position(|candidate| *candidate == name).map(|index| index as u32);
        let extras_base = bodies.len() + dispatchers.len() + futures;
        let mut layout = Layout {
            definitions: vec![], generals: vec![], singles: vec![],
            body_types: vec![0; bodies.len()], body_definitions: vec![0; bodies.len()], extras: vec![],
            primitive_entries: vec![None; bodies.len()],
        };
        let mut sources = vec![];
        layout.generals = dispatchers.iter().map(|general| *general as *const GeneralClosureBody).collect();
        for (index, general) in dispatchers.iter().enumerate() {
            let methods = general.methods.iter()
                .map(|method| (body_index(method), method.arity, method.variadic)).collect::<Vec<_>>();
            let spread = function(bodies.len() + index)?;
            sources.push((methods, general.rest_class.clone(), general.capture_types.len(), general.self_capture, spread, general.arity_name.clone(),
                general.methods.iter().flat_map(|method| cleared_captures(&method.function)).collect()));
        }
        for single in singles {
            let spread = function(extras_base + layout.extras.len())?;
            layout.extras.push(Extra::Spread(dispatchers.len() + layout.singles.len()));
            layout.singles.push((*single as *const ClosureBody, dispatchers.len() + layout.singles.len()));
            sources.push((vec![(body_index(single), single.arity, false)], None, single.capture_types.len(), false, spread, single.arity_name.clone(), cleared_captures(&single.function)));
        }
        for (definition, (methods, rest_class, captures, self_capture, spread, name, clears)) in sources.into_iter().enumerate() {
            let mut entries = [0; runtime_abi::MAX_FIXED as usize + 1];
            for (k, entry) in entries.iter_mut().enumerate() {
                *entry = import(runtime_abi::ARITY_ERROR_EXPORTS[k]).ok_or("Missing arity error import")?;
            }
            for &(body, arity, variadic) in &methods {
                if !variadic && arity <= max {
                    entries[arity] = function(body)?;
                }
            }
            if let Some(&(_, arity, _)) = methods.iter().find(|method| method.2) {
                let required = arity - 1;
                for k in required..=max {
                    if !methods.iter().any(|&(_, fixed, variadic)| !variadic && fixed == k) {
                        entries[k] = function(extras_base + layout.extras.len())?;
                        layout.extras.push(Extra::Adapter { definition, arity: k });
                    }
                }
            }
            for &(body, _, _) in &methods {
                layout.body_definitions[body] = definition;
            }
            layout.definitions.push(Definition {
                methods, rest_class, structure: first_type + definition as u32,
                global: first_global + definition as u32, captures,
                capture_reprs: vec![unboxed::Repr::Boxed; captures], self_capture,
                spread, entries, name, clears,
            });
        }
        let mut big = first_type + layout.definitions.len() as u32;
        for (index, body) in bodies.iter().enumerate() {
            layout.body_types[index] = if body.arity <= max {
                runtime_abi::CALL + body.arity as u32
            } else {
                big += 1;
                big - 1
            };
            if body.primitive.is_some() {
                layout.primitive_entries[index] = Some(function(extras_base + layout.extras.len())?);
                layout.extras.push(Extra::Primitive(index));
            }
        }
        Ok(layout)
    }
    fn general_index(&self, body: &GeneralClosureBody) -> usize {
        self.generals.iter().position(|general| std::ptr::eq(*general, body)).expect("collected general closure")
    }
    fn single_index(&self, body: &ClosureBody) -> usize {
        self.singles.iter().find(|(single, _)| std::ptr::eq(*single, body)).expect("collected closure").1
    }
    fn general(&self, body: &GeneralClosureBody) -> &Definition {
        &self.definitions[self.general_index(body)]
    }
    fn single(&self, body: &ClosureBody) -> &Definition {
        &self.definitions[self.single_index(body)]
    }
}
/// `[] -> [ref $closure]`: a new closure of `definition` over the captures
/// in `captures`, with no properties and an unassigned UID.
/// `name` is the local holding the closure's display name, which its property
/// storage takes over on first use (`closure-property-fields`).
fn emit_closure(function: &mut Function, definition: &Definition, name: Option<u32>, captures: impl Iterator<Item = u32>) {
    use Instruction::*;
    function
        .instruction(&GlobalGet(definition.global))
        .instruction(&name.map_or(runtime_abi::sentinel_in(runtime_abi::NIL, 0), LocalGet))
        .instruction(&I32Const(0))
        .instruction(&RefI31);
    for capture in captures {
        function.instruction(&LocalGet(capture));
    }
    function.instruction(&StructNew(definition.structure));
}
/// How a value was made, for a direct link's definition (#360).
enum ClosureSource<'a> {
    Single(&'a ClosureBody),
    General(&'a GeneralClosureBody),
}
/// The closure `value` holds in `function`, when one of its instructions made it.
fn closure_definition(function: &IrFunction, value: ir::ValueId) -> Option<ClosureSource<'_>> {
    function.blocks.iter().flat_map(|block| &block.instructions).find(|inst| inst.result == value)
        .and_then(|inst| match &inst.operation {
            Operation::MakeClosure { body, .. } => Some(ClosureSource::Single(body)),
            Operation::MakeGeneralClosure { body, .. } => Some(ClosureSource::General(body)),
            _ => None,
        })
}
/// A field name a schema holds as written: letters, digits and `_`, not
/// starting with a digit, so no munging applies (#361).
/// Whether locals `a` and `b` both hold i31 values, as an i32.
fn i31_operands(function: &mut Function, a: u32, b: u32) {
    let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
    function
        .instruction(&Instruction::LocalGet(a))
        .instruction(&Instruction::RefTestNonNull(i31))
        .instruction(&Instruction::LocalGet(b))
        .instruction(&Instruction::RefTestNonNull(i31))
        .instruction(&Instruction::I32And);
}
/// Sets i64 local `raw` to GC local `local`'s long, an i31 or a boxed long,
/// or branches out of the enclosing block for anything else (#385).
fn long_operand(function: &mut Function, local: u32, raw: u32) {
    use Instruction::*;
    let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
    function
        .instruction(&LocalGet(local))
        .instruction(&RefTestNonNull(i31))
        .instruction(&If(BlockType::Result(ValType::I64)))
        .instruction(&LocalGet(local))
        .instruction(&RefCastNonNull(i31))
        .instruction(&I31GetS)
        .instruction(&I64ExtendI32S)
        .instruction(&Else)
        .instruction(&LocalGet(local))
        .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::LONG)))
        .instruction(&I32Eqz)
        .instruction(&BrIf(1))
        .instruction(&LocalGet(local))
        .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::LONG)))
        .instruction(&StructGet { struct_type_index: runtime_abi::LONG, field_index: 0 })
        .instruction(&End)
        .instruction(&LocalSet(raw));
}
/// The i31 values of locals `a` and `b`, sign-extended.
fn i31_values(function: &mut Function, a: u32, b: u32) {
    let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
    for local in [a, b] {
        function
            .instruction(&Instruction::LocalGet(local))
            .instruction(&Instruction::RefCastNonNull(i31))
            .instruction(&Instruction::I31GetS);
    }
}
/// The inline start of an unhinted aget or aset (#446): opens the result
/// block and the generic path's block inside it. An object array, a packed
/// array of kind 6, and an i31 index in its range set `storage` and `slot`
/// and fall through, for the caller to access the element and branch out of
/// the result block; anything else branches to the generic path, which the
/// caller ends with two `End`s.
fn object_array_element(array: u32, position: u32, storage: u32, slot: u32) -> Vec<Instruction<'static>> {
    use Instruction::*;
    let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
    let packed = RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::PACKED) };
    let args = RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::ARGS) };
    vec![
        Block(BlockType::Result(VALUE)),
        Block(BlockType::Empty),
        Block(BlockType::Result(ValType::Ref(args))),
        Block(BlockType::Result(ValType::Ref(packed))),
        LocalGet(array),
        BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: packed },
        Drop,
        Br(2),
        End,
        StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 },
        BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: args },
        Drop,
        Br(1),
        End,
        LocalSet(storage),
        LocalGet(position),
        RefTestNonNull(i31),
        I32Eqz,
        BrIf(0),
        LocalGet(position),
        RefCastNonNull(i31),
        I31GetS,
        LocalTee(slot),
        LocalGet(storage),
        ArrayLen,
        I32GeU,
        BrIf(0),
    ]
}
fn plain_field_name(units: &[u16]) -> bool {
    !units.is_empty()
        && !(units[0] >= b'0' as u16 && units[0] <= b'9' as u16)
        && units.iter().all(|&unit| unit < 128 && ((unit as u8).is_ascii_alphanumeric() || unit == b'_' as u16))
}
/// A link entry import's name, `link.n.k`, as (n, k).
fn link_entry(name: &str) -> Option<(usize, u32)> {
    let (link, k) = name.strip_prefix("link.")?.split_once('.')?;
    Some((link.parse().ok()?, k.parse().ok()?))
}
/// Direct links (#360): each link's closure global and its entries' function
/// indices, by link, and the capture-free closure type their closures share.
struct Links {
    link_type: u32,
    /// Var slot globals, by slot.
    slots: std::collections::BTreeMap<usize, u32>,
    /// Code struct globals and entries, by definition.
    codes: std::collections::BTreeMap<usize, u32>,
    entries: std::collections::BTreeMap<usize, Vec<u32>>,
}
/// A nullable or non-null reference to `$closure`.
fn closure_type(nullable: bool) -> ValType {
    ValType::Ref(RefType { nullable, heap_type: HeapType::Concrete(runtime_abi::CLOSURE) })
}
/// `[] -> [eqref]`: a variadic method's rest seq over the values in the
/// `ARGS` local `surplus`, an `IndexedSeq` from index 0, built as the pinned
/// wrapper builds it over a fresh object array (#425); Internal Args never becomes the
/// language rest sequence.
fn emit_rest(function: &mut Function, definition: &Definition, surplus: u32, context: &Context) {
    use Instruction::*;
    let factory = context.cell_base + context.globals
        .binary_search(definition.rest_class.as_ref().expect("verified rest class"))
        .expect("collected rest class") as u32;
    let import = |name: &str| context.names.iter().position(|candidate| *candidate == name).expect("collected import") as u32;
    // `(IndexedSeq. arr 0 nil)` through the module's construction site, as a
    // construction site builds it (#443): inline while the site holds the
    // constructor, else admitted or built by the constructor's plan (#466).
    let site = context.rest_site.expect("rest site");
    let nil = runtime_abi::sentinel_in(runtime_abi::NIL, context.sentinels);
    let constructor = [GlobalGet(factory), Call(import("binding-get"))];
    let fields = [LocalGet(surplus), Call(import("object-array-new")), I32Const(0), RefI31, nil,
        ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: 3 }];
    let mut code = constructor.to_vec();
    // nil is null, as an empty site is: only a held constructor matches.
    code.extend([GlobalGet(site), RefEq, GlobalGet(site), RefIsNull, I32Eqz, I32And, If(BlockType::Result(VALUE)),
        GlobalGet(site + 1), RefCastNonNull(HeapType::Concrete(runtime_abi::DESCRIPTOR))]);
    code.extend(fields.clone());
    code.extend([runtime_abi::sentinel_value(runtime_abi::NIL),
        I32Const(0), RefI31, StructNew(runtime_abi::OBJECT), Else]);
    // Only a closure, a type's constructor, is admitted; anything else the
    // var holds takes the plan's path and its error, as before.
    code.extend(constructor.clone());
    code.extend([RefTestNonNull(HeapType::Concrete(runtime_abi::CLOSURE)), If(BlockType::Result(VALUE))]);
    code.extend(constructor.clone());
    code.extend([Call(import("constructor-descriptor")), I32Const(3), Call(import("construct-site-admit")),
        Else, RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), End,
        GlobalSet(site + 1), GlobalGet(site + 1), RefIsNull, If(BlockType::Empty),
        RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), GlobalSet(site), Else]);
    code.extend(constructor.clone());
    code.extend([GlobalSet(site), End]);
    code.extend(constructor);
    code.extend([Call(import("constructor-descriptor")), Call(import("source-constructor-plan"))]);
    code.extend(fields);
    code.extend([Call(import("source-construct-from-plan")), End]);
    for instruction in &code {
        function.instruction(instruction);
    }
}
/// The spread entry, `(closure, args, rest)`: calls the method that takes
/// `args`' length, as the arity dispatcher did, or throws the arity error.
fn emit_spread(definition: &Definition, context: &Context) -> Function {
    use Instruction::*;
    let names = context.names;
    let method = |body: usize| (names.len() + 1 + body) as u32;
    // Locals: 3 the argument count, 4 the surplus array, 5 the apply seq.
    let mut function = Function::new([(1, ValType::I32), (2, VALUE)]);
    let import = |name: &str| names.iter().position(|candidate| *candidate == name).expect("apply import") as u32;
    // Ordinary calls keep their existing realized-array/IndexedSeq path. Apply
    // passes an already normalized rest: never seq that value a second time.
    function
        .instruction(&LocalGet(2)).instruction(&RefIsNull).instruction(&I32Eqz)
        .instruction(&If(BlockType::Empty))
        .instruction(&LocalGet(1)).instruction(&LocalGet(2)).instruction(&Call(import("apply-join")))
        .instruction(&LocalSet(5));
    if let Some(&(body, arity, _)) = definition.methods.iter().find(|method| method.2) {
        let required = arity - 1;
        function.instruction(&LocalGet(5)).instruction(&I32Const(required as i32))
            .instruction(&Call(import("apply-bounded-length")))
            .instruction(&I32Const(required as i32)).instruction(&I32GtU)
            .instruction(&If(BlockType::Empty)).instruction(&LocalGet(0));
        for _ in 0..required {
            function.instruction(&LocalGet(5)).instruction(&Call(import("apply-first")))
                .instruction(&LocalGet(5)).instruction(&Call(import("apply-next")))
                .instruction(&LocalSet(5));
        }
        function.instruction(&LocalGet(5)).instruction(&ReturnCall(method(body))).instruction(&End);
    }
    function.instruction(&LocalGet(5)).instruction(&Call(import("apply-fixed-arguments")))
        .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS))).instruction(&LocalSet(1))
        .instruction(&End)
        .instruction(&LocalGet(1)).instruction(&ArrayLen).instruction(&LocalSet(3));
    for &(body, arity, _) in definition.methods.iter().filter(|method| !method.2) {
        function
            .instruction(&LocalGet(3)).instruction(&I32Const(arity as i32)).instruction(&I32Eq)
            .instruction(&If(BlockType::Empty)).instruction(&LocalGet(0));
        for index in 0..arity {
            function.instruction(&LocalGet(1)).instruction(&I32Const(index as i32)).instruction(&ArrayGet(runtime_abi::ARGS));
        }
        function.instruction(&ReturnCall(method(body))).instruction(&End);
    }
    if let Some(&(body, arity, _)) = definition.methods.iter().find(|method| method.2) {
        let required = arity - 1;
        function
            .instruction(&LocalGet(3)).instruction(&I32Const(required as i32)).instruction(&I32GeU)
            .instruction(&If(BlockType::Empty)).instruction(&LocalGet(0));
        for index in 0..required {
            function.instruction(&LocalGet(1)).instruction(&I32Const(index as i32)).instruction(&ArrayGet(runtime_abi::ARGS));
        }
        function
            .instruction(&LocalGet(3)).instruction(&I32Const(required as i32)).instruction(&I32GtU)
            .instruction(&If(BlockType::Result(VALUE)))
            .instruction(&LocalGet(3)).instruction(&I32Const(required as i32)).instruction(&I32Sub)
            .instruction(&ArrayNewDefault(runtime_abi::ARGS)).instruction(&LocalSet(4))
            .instruction(&LocalGet(4)).instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::ARGS)))
            .instruction(&I32Const(0))
            .instruction(&LocalGet(1)).instruction(&I32Const(required as i32))
            .instruction(&LocalGet(3)).instruction(&I32Const(required as i32)).instruction(&I32Sub)
            .instruction(&ArrayCopy { array_type_index_dst: runtime_abi::ARGS, array_type_index_src: runtime_abi::ARGS });
        emit_rest(&mut function, definition, 4, context);
        function
            .instruction(&Else)
            .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, 0))
            .instruction(&End)
            .instruction(&ReturnCall(method(body)))
            .instruction(&End);
    }
    let error = names.iter().position(|name| *name == "arity-throw").expect("arity helper");
    function.instruction(&LocalGet(0));
    // AFn's final invoke overload is twenty scalars plus Object[] and reports
    // arity21, even when that array contains more than one argument. Retain
    // full counts for Suss's existing wider-arity extension methods.
    if definition.methods.iter().all(|&(_, arity, variadic)| arity - usize::from(variadic) <= 20) {
        function.instruction(&LocalGet(3)).instruction(&I32Const(20)).instruction(&I32GtU)
            .instruction(&If(BlockType::Result(ValType::I32))).instruction(&I32Const(21))
            .instruction(&Else).instruction(&LocalGet(3)).instruction(&End);
    } else {
        function.instruction(&LocalGet(3));
    }
    function.instruction(&Call(error as u32)).instruction(&End);
    function
}
/// A variadic method's entry for `arity` arguments: its required arguments,
/// then the rest as a seq over the surplus, or nil when there is none.
fn emit_adapter(definition: &Definition, arity: usize, context: &Context) -> Function {
    use Instruction::*;
    let (body, method_arity, _) = *definition.methods.iter().find(|method| method.2).expect("variadic method");
    let required = method_arity - 1;
    // Local arity + 1: the surplus array.
    let mut function = Function::new([(1, VALUE)]);
    for local in 0..=required as u32 {
        function.instruction(&LocalGet(local));
    }
    if arity > required {
        for local in required + 1..=arity {
            function.instruction(&LocalGet(local as u32));
        }
        function
            .instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: (arity - required) as u32 })
            .instruction(&LocalSet(arity as u32 + 1));
        emit_rest(&mut function, definition, arity as u32 + 1, context);
    } else {
        function.instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, 0));
    }
    function.instruction(&ReturnCall((context.names.len() + 1 + body) as u32)).instruction(&End);
    function
}
/// A call can leave its frame only when its result is forwarded unchanged to
/// return through empty blocks. Argument/callee evaluation already happened in
/// verified IR; live globals and pending effects are never reconstructed here.
fn returns_unchanged<'a>(ir: &'a IrFunction, mut terminator: &'a Terminator, mut value: ir::ValueId) -> bool {
    for _ in 0..=ir.blocks.len() {
        match terminator {
            Terminator::Return(result) => return *result == value,
            Terminator::Jump { target, arguments } => {
                let Some(position) = arguments.iter().position(|argument| *argument == value)
                else {
                    return false;
                };
                let next = &ir.blocks[*target];
                if !next.instructions.is_empty() {
                    return false;
                }
                value = next.parameters[position];
                terminator = &next.terminator;
            }
            _ => return false,
        }
    }
    false
}

impl Context<'_> {
    fn index(&self, name: &str) -> u32 {
        self.names.iter().position(|item| *item == name).expect("collected import") as u32
    }
}

struct FunctionPlan<'a> {
    context: &'a Context<'a>,
    ir: &'a IrFunction,
    entry: Entry,
    locals: &'a unboxed::Locals,
    offset: u32,
    scratch: u32,
    callee: u32,
    field_index_local: u32,
    method_local: u32,
    long_locals: [u32; 3],
    storage_locals: u32,
    object_local: u32,
    view_of: &'a HashMap<u32, u32>,
    fields_of: &'a HashMap<u32, u32>,
    descriptors_of: &'a HashMap<u32, u32>,
    metadata_result_used: Option<&'a [bool]>,
    known: &'a HashMap<u32, (usize, bool)>,
    linked: &'a HashMap<u32, usize>,
    resumable: bool,
}

fn emit_function(
    ir: &IrFunction,
    entry: Entry,
    context: &Context,
    continuation: Option<&ir::r#async::Continuation>,
    data: &mut LiteralData,
) -> Result<Function, Diagnostic> {
    let Context { names, globals, bodies, dispatchers, futures, layout, links, literals, .. } = *context;
    let fail = |message: &str| Diagnostic {
        span: ir.span.clone(),
        message: message.into(),
    };
    let count = u32::try_from(ir.values.len()).map_err(|_| fail("Too many IR values"))?;
    let sentinels = context.sentinels;
    // Parameters before the SSA locals: none for `eval`; a future's
    // environment and arguments; a method's closure and arguments.
    let offset = match entry {
        Entry::Eval => 0,
        Entry::Future => 2,
        Entry::Method(body) | Entry::Primitive(body) => 1 + u32::try_from(bodies[body].arity).map_err(|_| fail("Too many parameters"))?,
    };
    // Publication still executes when a grouped definition discards its Var
    // result. Avoid storing that duplicate reference in an unread SSA local.
    // Resumable frames retain their complete spill layout.
    let metadata_result_used = (matches!(entry, Entry::Eval) && continuation.is_none()).then(|| {
        let mut used = vec![false; ir.values.len()];
        for block in &ir.blocks {
            for instruction in &block.instructions {
                for value in ir::operands(&instruction.operation) { used[value.0] = true; }
            }
            match &block.terminator {
                Terminator::Return(value) | Terminator::Throw(value) => used[value.0] = true,
                Terminator::Branch { condition, .. } => used[condition.0] = true,
                Terminator::Jump { arguments, .. } => {
                    for value in arguments { used[value.0] = true; }
                }
            }
        }
        used
    });
    let scratch = count
        .checked_add(offset)
        .ok_or_else(|| fail("Too many IR locals"))?;
    let pc = count
        .checked_add(14)
        .and_then(|count| count.checked_add(offset))
        .ok_or_else(|| fail("Too many IR locals"))?;
    let index = |name: &str| context.index(name);
    // Every SSA value has one GC local. The last local is the block dispatcher,
    // used only by resumable states and irreducible graphs; every other
    // function emits structured control flow (#358). Raw numeric values get
    // extra typed locals after the dispatcher (#337).
    let structured = if continuation.is_none() { structured::plan(ir) } else { None };
    let dispatch = structured.is_none();
    let signature = match entry {
        Entry::Primitive(body) => bodies[body].primitive.as_ref(), _ => None,
    };
    let mut entry_reprs = match entry {
        Entry::Method(body) | Entry::Primitive(body) => {
            let definition = &layout.definitions[layout.body_definitions[body]];
            ir.blocks[0].parameters.iter().copied().zip(definition.capture_reprs.iter().copied())
                .filter(|(_, repr)| *repr != unboxed::Repr::Boxed).collect::<Vec<_>>()
        }
        _ => Vec::new(),
    };
    if let Entry::Primitive(body) = entry {
        for (value, kind) in ir.blocks[0].parameters.iter().skip(bodies[body].capture_types.len())
            .zip(&signature.expect("primitive body").parameters)
        {
            if *kind != super::primitive::Kind::Boxed { entry_reprs.push((*value, primitive::repr(*kind))); }
        }
    }
    let raw_result = signature.filter(|signature| signature.result != super::primitive::Kind::Boxed)
        .map(|signature| primitive::repr(signature.result));
    let locals = unboxed::Locals::new(unboxed::infer(ir, continuation.is_some(), &entry_reprs, raw_result, &captures::raw_uses(ir, layout)), ir, pc + 1, offset, sentinels);
    if let Some(expected) = raw_result {
        for block in &ir.blocks {
            if let Terminator::Return(value) = block.terminator && locals.of(value) != expected {
                return Err(fail("IR primitive entry result kind mismatch"));
            }
        }
    }
    let mut declarations = vec![(count + 14, VALUE), (1, ValType::I32)];
    declarations.extend(locals.declarations.iter().copied());
    // A call site's callee, once it is known to be a closure.
    let callee = pc + 1 + locals.declarations.iter().map(|(count, _)| count).sum::<u32>();
    declarations.push((1, closure_type(true)));
    // A cached field read's looked-up index.
    let field_index_local = callee + 1;
    declarations.push((1, ValType::I32));
    // A cached named read's looked-up method (#378).
    let method_local = callee + 2;
    declarations.push((1, VALUE));
    // A boxed-long add or subtract's operands and result (#385).
    let long_locals = [callee + 3, callee + 4, callee + 5];
    declarations.push((3, ValType::I64));
    // An inline packed access's storage, one local per kind (#387).
    let storage_locals = callee + 6;
    // An object array's storage is the args array (#378).
    for kind in 0..7 {
        declarations.push((1, ValType::Ref(wasm_encoder::RefType {
            nullable: false,
            heap_type: HeapType::Concrete(if kind == 6 { runtime_abi::ARGS } else { runtime_abi::PACKED_STORAGE + kind }),
        })));
    }
    // A source object, cast once for an `instance?` site's inline tests (#457).
    let object_local = storage_locals + 7;
    declarations.push((1, ValType::Ref(wasm_encoder::RefType { nullable: true, heap_type: HeapType::Concrete(7) })));
    // Loop-invariant array views (#389): an inline aget or aset in a loop,
    // of an array defined before the loop, casts the array to its storage
    // once, at the end of the block that enters the loop, into a nullable
    // local of that storage type; null if the array isn't of that kind. In
    // the loop, the access reads the local instead of casting the array.
    // Each access takes its innermost such loop.
    let first_view = storage_locals + 8;
    let mut view_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut view_inits: Vec<(usize, u32, usize, u32)> = Vec::new();
    if continuation.is_none() {
        let mut defined = vec![usize::MAX; ir.values.len()];
        for (index, block) in ir.blocks.iter().enumerate() {
            for parameter in &block.parameters {
                defined[parameter.0] = index;
            }
            for inst in &block.instructions {
                defined[inst.result.0] = index;
            }
        }
        let mut loops = ir::single_entry_loops(ir);
        loops.sort_by_key(|(_, blocks)| blocks.len());
        let mut keys: std::collections::HashMap<(usize, u32, usize), u32> = std::collections::HashMap::new();
        for (entry_block, blocks) in &loops {
            let inside = blocks.iter().copied().collect::<std::collections::HashSet<_>>();
            for block in blocks {
                for inst in &ir.blocks[*block].instructions {
                    let (Operation::Nominal { operation: Nominal::PackedGet(kind) | Nominal::PackedSet(kind), arguments }) = &inst.operation else { continue };
                    let result = inst.result.0 as u32;
                    if view_of.contains_key(&result) || arguments.is_empty() {
                        continue;
                    }
                    let array = arguments[0];
                    let home = defined.get(array.0).copied().unwrap_or(usize::MAX);
                    if home == usize::MAX || inside.contains(&home) {
                        continue;
                    }
                    let key = (*entry_block, array.0 as u32, *kind);
                    let local = *keys.entry(key).or_insert_with(|| {
                        let local = first_view + view_inits.len() as u32;
                        view_inits.push((*entry_block, array.0 as u32, *kind, local));
                        local
                    });
                    view_of.insert(result, local);
                }
            }
        }
        for (_, _, kind, _) in &view_inits {
            declarations.push((1, ValType::Ref(wasm_encoder::RefType {
                nullable: true,
                heap_type: HeapType::Concrete(if *kind == 6 { runtime_abi::ARGS } else { runtime_abi::PACKED_STORAGE + *kind as u32 }),
            })));
        }
    }
    // Parameter field arrays (#445): a parameter that two or more field reads
    // take as their object, in a function no branch re-enters at its first
    // block, has its object's fields array read once on entry, into a
    // nullable local of the args type: null when it isn't an object.
    let mut fields_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut descriptors_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    if continuation.is_none() && ir.blocks.first().is_some()
        && !ir.blocks.iter().any(|block| match &block.terminator {
            Terminator::Jump { target, .. } => *target == 0,
            Terminator::Branch { consequent, alternative, .. } => *consequent == 0 || *alternative == 0,
            _ => false,
        })
    {
        let mut reads: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        let mut named_reads: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for inst in ir.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::Field(_), arguments } = &inst.operation {
                *reads.entry(arguments[0].0 as u32).or_default() += 1;
            }
            if let Operation::Nominal { operation: Nominal::CoreNamedGet, arguments } = &inst.operation {
                *named_reads.entry(arguments[0].0 as u32).or_default() += 1;
            }
        }
        for parameter in &ir.blocks[0].parameters {
            let named = named_reads.get(&(parameter.0 as u32)).is_some_and(|count| *count >= 3);
            if reads.get(&(parameter.0 as u32)).is_some_and(|count| *count >= 2) || named {
                let local = pc + 1 + declarations.iter().skip(2).map(|(count, _)| count).sum::<u32>();
                fields_of.insert(parameter.0 as u32, local);
                declarations.push((1, ValType::Ref(wasm_encoder::RefType { nullable: true, heap_type: HeapType::Concrete(runtime_abi::ARGS) })));
                if named {
                    descriptors_of.insert(parameter.0 as u32, local + 1);
                    declarations.push((1, VALUE));
                }
            }
        }
    }
    let mut function = Function::new(declarations);
    use Instruction::*;
    if continuation.is_none() {
    if let Entry::Method(body) | Entry::Primitive(body) = entry {
        // Captures are fields of the closure's own struct; a general closure's
        // self reference is the closure; arguments are parameters (ADR-0004).
        let definition = &layout.definitions[layout.body_definitions[body]];
        let environment = definition.captures + usize::from(definition.self_capture);
        for (index, value) in ir.blocks[0].parameters.iter().enumerate() {
            if index < definition.captures {
                function
                    .instruction(&LocalGet(0))
                    .instruction(&RefCastNonNull(HeapType::Concrete(definition.structure)))
                    .instruction(&StructGet {
                        struct_type_index: definition.structure,
                        field_index: runtime_abi::CLOSURE_FIELDS + index as u32,
                    });
            } else if index < environment {
                function.instruction(&LocalGet(0));
            } else {
                function.instruction(&LocalGet(1 + (index - environment) as u32));
            }
            function.instruction(&LocalSet(if locals.of(*value) != unboxed::Repr::Boxed {
                locals.raw(*value)
            } else { value.0 as u32 + offset }));
        }
    }
    }
    for (value, local) in &fields_of {
        function
            .instruction(&LocalGet(value + offset))
            .instruction(&RefTestNonNull(HeapType::Concrete(7)))
            .instruction(&If(BlockType::Result(ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(runtime_abi::ARGS) }))));
        // Only the immutable layout is retained. Field array elements and
        // site descriptors are still read at each original use, after any
        // callbacks, mutations, protocol extension or garbage collection.
        if let Some(descriptor) = descriptors_of.get(value) {
            function.instruction(&LocalGet(value + offset))
                .instruction(&RefCastNonNull(HeapType::Concrete(7)))
                .instruction(&StructGet { struct_type_index: 7, field_index: 0 })
                .instruction(&LocalSet(*descriptor));
        }
        function.instruction(&LocalGet(value + offset))
            .instruction(&RefCastNonNull(HeapType::Concrete(7)))
            .instruction(&StructGet { struct_type_index: 7, field_index: 1 })
            .instruction(&Else)
            .instruction(&RefNull(HeapType::Concrete(runtime_abi::ARGS)))
            .instruction(&End)
            .instruction(&LocalSet(*local));
    }
    // Callees known statically (ADR-0004): closures this function makes, and
    // a method's own closure, its self reference. A call to one calls its
    // entry directly, with no cast to `$closure` or code struct reads.
    let mut known: std::collections::HashMap<u32, (usize, bool)> = std::collections::HashMap::new();
    for block in &ir.blocks {
        for inst in &block.instructions {
            match &inst.operation {
                Operation::MakeClosure { body, .. } => { known.insert(inst.result.0 as u32, (layout.single_index(body), false)); }
                Operation::MakeGeneralClosure { body, .. } => { known.insert(inst.result.0 as u32, (layout.general_index(body), false)); }
                _ => {}
            }
        }
    }
    // A direct-linked callee (#360): its definition's entries, statically.
    let mut linked: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for block in &ir.blocks {
        for inst in &block.instructions {
            if let Operation::Nominal { operation: Nominal::DirectLinkRead(link), .. } = &inst.operation {
                linked.insert(inst.result.0 as u32, *link);
            }
        }
    }
    if let Entry::Method(body) | Entry::Primitive(body) = entry {
        let definition = &layout.definitions[layout.body_definitions[body]];
        if definition.self_capture {
            let value = ir.blocks[0].parameters[definition.captures];
            known.insert(value.0 as u32, (layout.body_definitions[body], true));
        }
    }
    let plan = FunctionPlan {
        context, ir, entry, locals: &locals, offset, scratch, callee, field_index_local, method_local,
        long_locals, storage_locals, object_local, view_of: &view_of, fields_of: &fields_of,
        descriptors_of: &descriptors_of, metadata_result_used: metadata_result_used.as_deref(),
        known: &known, linked: &linked, resumable: continuation.is_some(),
    };
    let slots = r#async::Locals { scratch, snapshot: scratch + 1, cont: scratch + 2,
        live: scratch + 3, resume: scratch + 4, pc, offset,
        stack: scratch + 9, frame: scratch + 10, saved: scratch + 11,
        outcome: scratch + 12, auxiliary: scratch + 13, sentinels };
    if let Some(plan) = continuation {
        r#async::initialize(&mut function, plan, &slots, &index);
    } else if dispatch {
        function.instruction(&I32Const(0)).instruction(&LocalSet(pc));
    }
    if continuation.is_some() {
        function.instruction(&Loop(BlockType::Empty))
            .instruction(&Block(BlockType::Result(VALUE)))
            .instruction(&TryTable(BlockType::Empty, Cow::Owned(vec![wasm_encoder::Catch::One { tag: 0, label: 0 }])));
    }
    if dispatch { function.instruction(&Loop(BlockType::Empty)); }
    let state_count = continuation.map_or(ir.blocks.len(), |plan| plan.states.len());
    let steps = structured.unwrap_or_else(|| (0..state_count).map(structured::Step::Code).collect());
    for step in steps {
        let state_id = match step {
            structured::Step::Code(state_id) => state_id,
            structured::Step::Loop => { function.instruction(&Loop(BlockType::Empty)); continue; }
            structured::Step::Block => { function.instruction(&Block(BlockType::Empty)); continue; }
            structured::Step::Else => { function.instruction(&Else); continue; }
            structured::Step::End => { function.instruction(&End); continue; }
            structured::Step::Br(depth) => { function.instruction(&Br(depth)); continue; }
        };
        let state = continuation.map(|plan| &plan.states[state_id]);
        let block_id = state.map_or(state_id, |state| state.block);
        let block = &ir.blocks[block_id];
        let instructions = state.map_or(block.instructions.as_slice(), |state| &block.instructions[state.instructions.clone()]);
        let state_number = i32::try_from(state_id).map_err(|_| fail("Too many IR blocks"))?;
        if dispatch {
            function
                .instruction(&LocalGet(pc))
                .instruction(&I32Const(state_number))
                .instruction(&I32Eq)
                .instruction(&If(BlockType::Empty));
        }
        if let Some(plan) = continuation { r#async::resume_result(&mut function, plan, state_id, &slots); }
        let mut boxed = std::collections::HashSet::new();
        let mut code = Vec::new();
        locals.invalidate(&mut code, block.parameters.iter().copied()
            .chain(instructions.iter().map(|instruction| instruction.result)));
        for instruction in code.drain(..) { function.instruction(&instruction); }
        for inst in instructions {
            if continuation.is_none()
                && let Operation::Call { operands, primitive: Some(shape) } = &inst.operation
                && let Some(signature) = shape.fixed(operands.len() - 1)
                && operands.len() - 1 <= runtime_abi::MAX_FIXED as usize
            {
                primitive::call(&mut code, operands, shape, signature, inst.result, ir, context, &locals,
                    known.get(&(operands[0].0 as u32)).copied(), linked.get(&(operands[0].0 as u32)).copied(),
                    method_local, long_locals[0], &index);
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if !unboxed::inline(&locals, inst)
                && let Some((export, arguments)) = unboxed::raw_helper(&locals, inst)
            {
                // A long cast of a small integer is that integer (#801), as
                // the checked cast above reads it (#385); any other operand
                // goes to the helper, which converts or throws.
                let small = matches!(export, "number-cast-long-raw" | "number-cast-unchecked-long-raw")
                    && locals.of(arguments[0]) == unboxed::Repr::Boxed;
                if small {
                    let (value, i31) = (arguments[0].0 as u32 + offset, HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 });
                    code.extend([LocalGet(value), RefTestNonNull(i31), If(BlockType::Result(ValType::I64)),
                        LocalGet(value), RefCastNonNull(i31), I31GetS, I64ExtendI32S, Else]);
                }
                for argument in arguments { locals.push_boxed(&mut code, argument); }
                code.push(Call(index(export)));
                if small { code.push(End); }
                code.push(LocalSet(locals.raw(inst.result)));
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if unboxed::inline(&locals, inst) {
                match &inst.operation {
                    Operation::Literal(literal) => locals.literal(&mut code, literal, inst.result),
                    Operation::Arithmetic { operator, arguments, coercing, primitive_overload } => locals.arithmetic(
                        &mut code, *operator, arguments, inst.result, *primitive_overload,
                        index(arithmetic_name(*operator, arguments, *coercing, *primitive_overload, ir)),
                    ),
                    Operation::Comparison { operation, arguments } => locals.comparison(
                        &mut code, *operation, arguments, inst.result, index(operation.export()),
                    ),
                    Operation::Bitwise { operation, arguments } => locals.bitwise(
                        &mut code, *operation, arguments, inst.result, index(operation.export()),
                        unboxed::raw_helper(&locals, inst).map(|(export, _)| index(export)),
                    ),
                    _ => unreachable!("inline numeric instruction"),
                }
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if unboxed::raw_small(&locals, inst) {
                let Operation::Nominal { operation, arguments } = &inst.operation else { unreachable!("small") };
                if *operation == Nominal::NumberHash {
                    locals.hash(&mut code, arguments[0], inst.result, field_index_local);
                } else {
                    locals.small(&mut code, *operation == Nominal::SameReference, arguments, inst.result);
                }
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if let Operation::Nominal { operation: Nominal::BoxDoubleObject, arguments } = &inst.operation {
                if locals.of(inst.result) == unboxed::Repr::Double {
                    // A fresh logical Object, materialized only if needed.
                    // Its own SSA slot/cache keeps aliases shared and distinct
                    // source uses separate, without boxing a typed raw call.
                    code.extend([LocalGet(locals.raw(arguments[0])), LocalSet(locals.raw(inst.result))]);
                    for instruction in code.drain(..) { function.instruction(&instruction); }
                    continue;
                }
                if locals.of(arguments[0]) == unboxed::Repr::Double {
                    code.extend([LocalGet(locals.raw(arguments[0])), StructNew(runtime_abi::NUMBER)]);
                } else {
                    // ADR-0004 preserves an actual boxed replacement when a
                    // hinted callee loses its primitive entry. Only an actual
                    // Double needs a fresh floating Object; retain other values
                    // for the ordinary boxed consumer and its language errors.
                    locals.push_boxed(&mut code, arguments[0]);
                    code.extend([RefTestNonNull(HeapType::Concrete(runtime_abi::NUMBER)),
                        If(BlockType::Result(VALUE))]);
                    locals.push_boxed(&mut code, arguments[0]);
                    code.extend([RefCastNonNull(HeapType::Concrete(runtime_abi::NUMBER)),
                        StructGet { struct_type_index: runtime_abi::NUMBER, field_index: 0 },
                        StructNew(runtime_abi::NUMBER), Else]);
                    locals.push_boxed(&mut code, arguments[0]);
                    code.push(End);
                }
                code.push(LocalSet(inst.result.0 as u32 + offset));
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if unboxed::raw_identical(&locals, inst) {
                let Operation::Nominal { arguments, .. } = &inst.operation else { unreachable!("identical") };
                locals.identical(&mut code, arguments, inst.result);
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            if let Operation::Nominal { operation: Nominal::ChunkIndexAdd, arguments } = &inst.operation
                && locals.of(inst.result) == unboxed::Repr::Long
            {
                code.extend([LocalGet(locals.raw(arguments[0])), LocalGet(locals.raw(arguments[1])),
                    I64Add, LocalSet(locals.raw(inst.result))]);
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            // A coercion of a raw value to a raw result (#448): a long stays
            // a long and widens to a double, and unchecked-long truncates a
            // double as Java's cast does. A checked long of a double first
            // checks its range, keeping only the error path boxed.
            if let Operation::Nominal { operation: operation @ (Nominal::LongCast | Nominal::UncheckedLongCast | Nominal::DoubleCast), arguments } = &inst.operation
                && locals.of(inst.result) != unboxed::Repr::Boxed
            {
                let from = locals.of(arguments[0]);
                if from.maybe() {
                    primitive::argument(&mut code, &locals, arguments[0],
                        if *operation == Nominal::DoubleCast { super::primitive::Kind::Double } else { super::primitive::Kind::Long },
                        *operation == Nominal::LongCast, method_local, &index);
                    code.push(LocalSet(locals.raw(inst.result)));
                    for instruction in code.drain(..) { function.instruction(&instruction); }
                    continue;
                }
                if *operation == Nominal::LongCast && from == unboxed::Repr::Double {
                    // RT.longCast(double) checks the original double before
                    // truncating. NaN converts to zero; the rounded upper
                    // boundary, 2^63, saturates to Long/MAX_VALUE. Box only
                    // the out-of-range operand, for the runtime diagnostic.
                    let argument = arguments[0];
                    function
                        .instruction(&LocalGet(locals.raw(argument)))
                        .instruction(&F64Const((-9_223_372_036_854_775_808.0).into()))
                        .instruction(&F64Lt)
                        .instruction(&LocalGet(locals.raw(argument)))
                        .instruction(&F64Const(9_223_372_036_854_775_808.0.into()))
                        .instruction(&F64Gt)
                        .instruction(&I32Or)
                        .instruction(&If(BlockType::Empty));
                    locals.push_boxed(&mut code, argument);
                    for instruction in code.drain(..) { function.instruction(&instruction); }
                    function
                        .instruction(&Call(index("number-cast-long")))
                        .instruction(&Drop)
                        .instruction(&Unreachable)
                        .instruction(&End)
                        .instruction(&LocalGet(locals.raw(argument)))
                        .instruction(&I64TruncSatF64S)
                        .instruction(&LocalSet(locals.raw(inst.result)));
                    continue;
                }
                let convert = match (operation, from) {
                    (Nominal::LongCast | Nominal::UncheckedLongCast, unboxed::Repr::Long) | (Nominal::DoubleCast, unboxed::Repr::Double) => Some(None),
                    (Nominal::DoubleCast, unboxed::Repr::Long) => Some(Some(F64ConvertI64S)),
                    (Nominal::UncheckedLongCast, unboxed::Repr::Double) => Some(Some(I64TruncSatF64S)),
                    _ => None,
                };
                if let Some(convert) = convert {
                    function.instruction(&LocalGet(locals.raw(arguments[0])));
                    if let Some(convert) = convert {
                        function.instruction(&convert);
                    }
                    function.instruction(&LocalSet(locals.raw(inst.result)));
                    continue;
                }
            }
            // Physical raw numbers/flags cannot be undefined. Guarded numeric
            // calls retain their boxed replacement slot when the raw flag misses.
            if let Operation::Nominal { operation: Nominal::IsFastPathMiss, arguments } = &inst.operation
                && locals.of(arguments[0]) != unboxed::Repr::Boxed
            {
                let argument = arguments[0];
                if locals.of(argument).maybe() {
                    code.extend([LocalGet(locals.valid(argument)), If(BlockType::Result(ValType::I32)),
                        I32Const(0), Else, LocalGet(argument.0 as u32 + offset),
                        runtime_abi::sentinel_in(runtime_abi::UNDEFINED, sentinels), RefEq, End]);
                } else {
                    code.push(I32Const(0));
                }
                if locals.of(inst.result) == unboxed::Repr::Flag {
                    code.push(LocalSet(locals.raw(inst.result)));
                } else {
                    code.extend(runtime_abi::boolean_in(sentinels));
                    code.push(LocalSet(inst.result.0 as u32 + offset));
                }
                for instruction in code.drain(..) { function.instruction(&instruction); }
                continue;
            }
            // A packed access boxes its raw operands itself, only where the
            // generic path needs them (#387).
            let capture_definition = match &inst.operation {
                Operation::MakeClosure { body, .. } => Some(layout.single(body)),
                Operation::MakeGeneralClosure { body, .. } => Some(layout.general(body)),
                _ => None,
            };
            if let Some(definition) = capture_definition {
                let operands = ir::operands(&inst.operation);
                let boxed_captures = operands.into_iter().zip(&definition.capture_reprs)
                    .filter_map(|(value, repr)| (*repr == unboxed::Repr::Boxed).then_some(*value)).collect::<Vec<_>>();
                locals.materialize(&mut code, &boxed_captures, &mut boxed);
            } else if !matches!(inst.operation, Operation::Nominal { operation: Nominal::PackedGet(_) | Nominal::PackedSet(_), .. }) {
                locals.materialize(&mut code, ir::operands(&inst.operation), &mut boxed);
            }
            for instruction in code.drain(..) { function.instruction(&instruction); }
            match &inst.operation {
                Operation::RegionPush { handler, cleanup, end, dynamic } => {
                    let plan = continuation.ok_or_else(|| fail("Resumable region outside continuation"))?;
                    r#async::region_push(&mut function, *handler, *cleanup, *end, dynamic, inst.result, plan, &slots);
                }
                Operation::RegionExit { value, cleanup } => {
                    let plan = continuation.ok_or_else(|| fail("Resumable exit outside continuation"))?;
                    r#async::region_exit(&mut function, *value, *cleanup, &slots, plan.states.len());
                    function.instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels)).instruction(&LocalSet(inst.result.0 as u32 + offset)).instruction(&Br(1));
                }
                Operation::RegionValue => {
                    if continuation.is_none() { return Err(fail("Resumable outcome outside continuation")); }
                    r#async::item(&mut function, slots.snapshot, 7);
                    function.instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::AsyncDynamicEnter { roots, globals: targets, operands } => {
                    if continuation.is_none() { return Err(fail("Async dynamic entry outside continuation")); }
                    for (i, target) in targets.iter().enumerate() {
                        function.instruction(&GlobalGet(context.cell_base + globals.binary_search(target).expect("collected dynamic cell") as u32))
                            .instruction(&LocalGet(operands[i].0 as u32 + offset))
                            .instruction(&LocalGet(operands[targets.len() + i].0 as u32 + offset));
                    }
                    function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: (targets.len() * 3) as u32 })
                        .instruction(&Call(index(if *roots { "root-redefs-push" } else { "dynamic-push" }))).instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::MakeFuture { body, captures } => {
                    let body_index = futures.iter().position(|candidate| std::ptr::eq(*candidate, body.as_ref())).expect("collected future");
                    let function_index = u32::try_from(names.len() + 1 + bodies.len() + dispatchers.len() + body_index).map_err(|_| fail("Too many functions"))?;
                    r#async::create(&mut function, body, captures, inst.result, function_index, &slots, &index);
                }
                Operation::Await { .. } => return Err(fail("Unnormalized await reached emission")),
                Operation::DynamicScope {
                    roots,
                    globals: targets,
                    operands,
                } => {
                    for (i, target) in targets.iter().enumerate() {
                        let global = globals
                            .iter()
                            .position(|global| global == target)
                            .expect("collected dynamic cell");
                        function
                            .instruction(&GlobalGet(context.cell_base + global as u32))
                            .instruction(&LocalGet(operands[i].0 as u32 + offset))
                            .instruction(&LocalGet(operands[targets.len() + i].0 as u32 + offset));
                    }
                    function
                        .instruction(&ArrayNewFixed {
                            array_type_index: runtime_abi::ARGS,
                            array_size: targets.len() as u32 * 3,
                        })
                        .instruction(&LocalGet(operands.last().unwrap().0 as u32 + offset))
                        .instruction(&Call(index(if *roots { "root-redefs-invoke" } else { "dynamic-invoke" })))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Try { regions } => {
                    for region in regions {
                        function.instruction(&LocalGet(region.0 as u32 + offset));
                    }
                    function
                        .instruction(&Call(index("try-invoke")))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Literal(literal @ (Literal::Nil | Literal::Undefined)) => {
                    function
                        .instruction(&runtime_abi::sentinel_in(
                            if matches!(literal, Literal::Undefined) {
                                runtime_abi::UNDEFINED
                            } else {
                                runtime_abi::NIL
                            },
                            sentinels,
                        ))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Literal(Literal::Bool(value)) => {
                    function
                        .instruction(&runtime_abi::sentinel_in(
                            if *value { runtime_abi::TRUE } else { runtime_abi::FALSE },
                            sentinels,
                        ))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Literal(Literal::Number(value)) => {
                    function
                        .instruction(&F64Const((*value).into()))
                        .instruction(&Call(index("number-box")))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Literal(Literal::Long(value)) => {
                    // A long in i31's range is that i31; others are boxed.
                    match i32::try_from(*value).ok().filter(|v| (-(1 << 30)..1 << 30).contains(v)) {
                        Some(small) => function.instruction(&I32Const(small)).instruction(&RefI31),
                        None => function
                            .instruction(&I64Const(*value))
                            .instruction(&StructNew(runtime_abi::LONG)),
                    };
                    function.instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Literal(literal @ (Literal::ObjectNumber(_) | Literal::BigInt { .. } | Literal::Ratio { .. } | Literal::Decimal { .. })) => {
                    let cache = inst.literal_site.as_ref().and_then(|site|
                        context.exact_literals.get(&(std::sync::Arc::as_ptr(site) as usize))).copied();
                    if let Some(cache) = cache {
                        function.instruction(&GlobalGet(cache)).instruction(&RefIsNull).instruction(&If(BlockType::Empty));
                    }
                    match literal {
                        Literal::ObjectNumber(value) => {
                            function.instruction(&F64Const((*value).into())).instruction(&StructNew(runtime_abi::NUMBER))
                                .instruction(&LocalSet(inst.result.0 as u32 + offset));
                        }
                        Literal::BigInt { negative, limbs, big_integer } => {
                            function.instruction(&I32Const(if limbs.is_empty() { 0 } else if *negative { -1 } else { 1 }));
                            for limb in limbs { function.instruction(&I32Const(*limb as i32)); }
                            function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::PACKED_STORAGE + 2,
                                array_size: u32::try_from(limbs.len()).map_err(|_| Diagnostic { span: ir.span.clone(), message: "BigInt literal exceeds Wasm array length".into() })? });
                            function.instruction(&I32Const(limbs.len() as i32)).instruction(&Call(index("bigint-new")));
                            if *big_integer { function.instruction(&Call(index("integer-biginteger"))); }
                            function.instruction(&LocalSet(inst.result.0 as u32 + offset));
                        }
                        Literal::Ratio { negative, numerator, denominator } => {
                            for (negative, limbs) in [(*negative, numerator), (false, denominator)] {
                                function.instruction(&I32Const(if negative {-1} else {1}));
                                for limb in limbs { function.instruction(&I32Const(*limb as i32)); }
                                function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::PACKED_STORAGE + 2,
                                    array_size: u32::try_from(limbs.len()).map_err(|_| Diagnostic { span: ir.span.clone(), message: "Ratio literal exceeds Wasm array length".into() })? });
                                function.instruction(&I32Const(limbs.len() as i32)).instruction(&Call(index("bigint-new")));
                            }
                            function.instruction(&Call(index("ratio-literal"))).instruction(&LocalSet(inst.result.0 as u32 + offset));
                        }
                        Literal::Decimal { negative, unscaled, scale } => {
                            function.instruction(&I32Const(if unscaled.is_empty() { 0 } else if *negative { -1 } else { 1 }));
                            for limb in unscaled { function.instruction(&I32Const(*limb as i32)); }
                            function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::PACKED_STORAGE + 2,
                                array_size: u32::try_from(unscaled.len()).map_err(|_| Diagnostic { span: ir.span.clone(), message: "Decimal literal exceeds Wasm array length".into() })? });
                            function.instruction(&I32Const(unscaled.len() as i32)).instruction(&Call(index("bigint-new")));
                            function.instruction(&I32Const(*scale)).instruction(&Call(index("decimal-literal")));
                            function.instruction(&LocalSet(inst.result.0 as u32 + offset));
                        }
                        _ => unreachable!("exact literal cache"),
                    }
                    if let Some(cache) = cache {
                        function.instruction(&LocalGet(inst.result.0 as u32 + offset)).instruction(&GlobalSet(cache));
                        function.instruction(&End).instruction(&GlobalGet(cache)).instruction(&LocalSet(inst.result.0 as u32 + offset));
                    }
                }
                Operation::Literal(Literal::String(units)) => {
                    emit_utf16_literal(&mut function, data, literals, units, inst.result.0 as u32 + offset, &ir.span)?;
                }
                Operation::GlobalCell(global) => {
                    let index_global = context.cell_base + globals
                        .binary_search(global)
                        .expect("collected cell identity")
                        as u32;
                    function
                        .instruction(&GlobalGet(index_global))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                // A keyword literal's hidden cell (#361) is compiler-owned, never
                // dynamic, and read only right after the site's once-definition
                // of it, so it is bound: read its root directly.
                // Closed library cells cannot be dynamically rebound.
                Operation::GlobalRead(global) if global.namespace() == "suss.internal.keywords"
                    || (context.cell_base != 0 && global.namespace() == "suss.internal.scheduler") => {
                    let index_global =
                        context.cell_base + globals.binary_search(global).expect("collected global") as u32;
                    function
                        .instruction(&GlobalGet(index_global))
                        .instruction(&StructGet { struct_type_index: runtime_abi::BINDING, field_index: 0 })
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::GlobalRead(global) => {
                    let index_global =
                        context.cell_base + globals.binary_search(global).expect("collected global") as u32;
                    let flags = [
                        GlobalGet(index_global),
                        StructGet {
                            struct_type_index: runtime_abi::BINDING,
                            field_index: 1,
                        },
                    ];
                    // A bound cell that no binding frame has held reads its
                    // root inline (#354). A real unbound Var reads its cached
                    // Unbound object; internal cells retain undefined. Dynamic
                    // cells read their selected frame.
                    for instruction in &flags {
                        function.instruction(instruction);
                    }
                    // Macro metadata does not change boundness or frame
                    // selection. Keep every other flag's existing behavior.
                    function
                        .instruction(&I32Const(!(runtime_abi::CELL_BINDABLE | runtime_abi::CELL_MACRO | runtime_abi::CELL_DECLARED | runtime_abi::CELL_STAGED_ROOT)))
                        .instruction(&I32And)
                        .instruction(&I32Const(runtime_abi::CELL_BOUND))
                        .instruction(&I32Eq)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&GlobalGet(index_global))
                        .instruction(&StructGet {
                            struct_type_index: runtime_abi::BINDING,
                            field_index: 0,
                        })
                        .instruction(&Else);
                    // The shared slow path selects dynamic frames and the
                    // canonical Unbound/undefined value. Keep that uncommon
                    // branch out of every fragment's static-root fast path.
                    function
                        .instruction(&GlobalGet(index_global))
                        .instruction(&Call(index("binding-read")))
                        .instruction(&End)
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::GlobalBound(global) => {
                    let index_global =
                        context.cell_base + globals.binary_search(global).expect("collected global") as u32;
                    // The cell's bound flag, inline (#361).
                    function
                        .instruction(&GlobalGet(index_global))
                        .instruction(&StructGet { struct_type_index: runtime_abi::BINDING, field_index: 1 })
                        .instruction(&I32Const(runtime_abi::CELL_BOUND))
                        .instruction(&I32And)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&Else)
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                        .instruction(&End)
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::GlobalWrite { global, value } => {
                    let index_global =
                        context.cell_base + globals.binary_search(global).expect("collected global") as u32;
                    function
                        .instruction(&GlobalGet(index_global))
                        .instruction(&LocalGet(value.0 as u32 + offset))
                        .instruction(&Call(index("binding-set")))
                        .instruction(&LocalGet(value.0 as u32 + offset))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                }
                Operation::Call { .. } | Operation::MakeClosure { .. }
                | Operation::MakeGeneralClosure { .. } | Operation::ClearCapture { .. } =>
                    plan.closures(&mut function, inst, block, data)?,
                Operation::NilTest(_) | Operation::Bitwise { .. } | Operation::Comparison { .. }
                | Operation::Array { .. } => plan.scalars(&mut function, inst, &mut boxed),
                Operation::Nominal { operation, arguments } =>
                    plan.nominal(&mut function, inst, operation, arguments),
                Operation::Arithmetic {
                    operator,
                    arguments,
                    coercing,
                    primitive_overload,
                } => {
                    let name = arithmetic_name(*operator, arguments, *coercing, *primitive_overload, ir);
                    // Two i31 longs add or subtract inline (#361) while the
                    // result is an i31; the runtime boxes a larger one.
                    let inline = match name {
                        // value-add and value-subtract (JS convention) treat
                        // two numbers as number-add and number-subtract do.
                        "number-add" | "checked-add" | "value-add" => Some(I32Add),
                        "number-subtract" | "checked-subtract" | "checked-subtract-primitive" | "value-subtract" => Some(I32Sub),
                        _ => None,
                    }
                    .filter(|_| arguments.len() == 2);
                    // Two i31 longs multiply inline too (#443): their i64
                    // product can't overflow, and is an i31 when it fits or
                    // a boxed long, as the runtime's product of two longs.
                    let multiply = matches!(name, "number-multiply" | "checked-multiply" | "value-multiply")
                        && arguments.len() == 2;
                    let fast = inline.is_some() || multiply;
                    if multiply {
                        let [a, b] = [arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset];
                        let [_, _, r] = long_locals;
                        let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                        function.instruction(&Block(BlockType::Empty));
                        i31_operands(&mut function, a, b);
                        function
                            .instruction(&If(BlockType::Empty))
                            .instruction(&LocalGet(a))
                            .instruction(&RefCastNonNull(i31))
                            .instruction(&I31GetS)
                            .instruction(&I64ExtendI32S)
                            .instruction(&LocalGet(b))
                            .instruction(&RefCastNonNull(i31))
                            .instruction(&I31GetS)
                            .instruction(&I64ExtendI32S)
                            .instruction(&I64Mul)
                            .instruction(&LocalTee(r))
                            .instruction(&I64Const(1 << 30))
                            .instruction(&I64Add)
                            .instruction(&I64Const(1 << 31))
                            .instruction(&I64LtU)
                            .instruction(&If(BlockType::Result(VALUE)))
                            .instruction(&LocalGet(r))
                            .instruction(&I32WrapI64)
                            .instruction(&RefI31)
                            .instruction(&Else)
                            .instruction(&LocalGet(r))
                            .instruction(&StructNew(runtime_abi::LONG))
                            .instruction(&End)
                            .instruction(&LocalSet(inst.result.0 as u32 + offset))
                            .instruction(&Br(1))
                            .instruction(&End);
                    }
                    // block: the fast path's result skips the runtime call.
                    if let Some(op) = inline {
                        let [a, b] = [arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset];
                        function.instruction(&Block(BlockType::Empty));
                        i31_operands(&mut function, a, b);
                        function.instruction(&If(BlockType::Empty));
                        i31_values(&mut function, a, b);
                        // An i32 sum of two i31 values is an i31 when adding
                        // 2^30 leaves it nonnegative.
                        function
                            .instruction(&op)
                            .instruction(&LocalTee(field_index_local))
                            .instruction(&I32Const(0x4000_0000))
                            .instruction(&I32Add)
                            .instruction(&I32Const(0))
                            .instruction(&I32GeS)
                            .instruction(&If(BlockType::Empty))
                            .instruction(&LocalGet(field_index_local))
                            .instruction(&RefI31)
                            .instruction(&LocalSet(inst.result.0 as u32 + offset))
                            .instruction(&Br(2))
                            .instruction(&End)
                            .instruction(&End);
                        // In Clojure arithmetic (not core's JS-convention
                        // value-*), operands that are each an i31 or a boxed
                        // long (#385) add or subtract as i64s, without the
                        // runtime's dispatch; overflow, or any other operand,
                        // takes the call, which throws or converts as it does.
                        let [x, y, r] = long_locals;
                        if !name.starts_with("value-") {
                        function.instruction(&Block(BlockType::Empty));
                        for (operand, raw) in [(a, x), (b, y)] {
                            long_operand(&mut function, operand, raw);
                        }
                        let overflow: &[Instruction] = if matches!(op, I32Add) {
                            &[LocalGet(x), LocalGet(y), I64Add, LocalTee(r), LocalGet(x), I64Xor,
                              LocalGet(y), LocalGet(r), I64Xor, I64And, I64Const(0), I64LtS]
                        } else {
                            &[LocalGet(x), LocalGet(y), I64Sub, LocalTee(r), LocalGet(x), LocalGet(y), I64Xor,
                              LocalGet(x), LocalGet(r), I64Xor, I64And, I64Const(0), I64LtS]
                        };
                        for instruction in overflow {
                            function.instruction(instruction);
                        }
                        function
                            .instruction(&BrIf(0))
                            .instruction(&LocalGet(r))
                            .instruction(&I64Const(1 << 30))
                            .instruction(&I64Add)
                            .instruction(&I64Const(1 << 31))
                            .instruction(&I64LtU)
                            .instruction(&If(BlockType::Result(VALUE)))
                            .instruction(&LocalGet(r))
                            .instruction(&I32WrapI64)
                            .instruction(&RefI31)
                            .instruction(&Else)
                            .instruction(&LocalGet(r))
                            .instruction(&StructNew(runtime_abi::LONG))
                            .instruction(&End)
                            .instruction(&LocalSet(inst.result.0 as u32 + offset))
                            .instruction(&Br(1))
                            .instruction(&End);
                        }
                    }
                    for argument in arguments {
                        function.instruction(&LocalGet(argument.0 as u32 + offset));
                    }
                    function
                        .instruction(&Call(index(name)))
                        .instruction(&LocalSet(inst.result.0 as u32 + offset));
                    if fast {
                        function.instruction(&End);
                    }
                }
            }
        }
        if let Some(plan) = continuation {
            if let ir::r#async::Exit::Suspend { future, resume, spill, .. } = &plan.states[state_id].exit {
                r#async::suspend(&mut function, *future, *resume, spill, &slots, ir.values.len(), &index);
                function.instruction(&End);
                continue;
            }
        }
        let target_state = |target: usize| continuation.map_or(target, |plan| plan.block_entries[target]);
        match &block.terminator {
            Terminator::Return(_) if raw_result.is_some() => {},
            Terminator::Throw(value) | Terminator::Return(value) => locals.materialize(&mut code, &[*value], &mut boxed),
            Terminator::Branch { condition, .. } if locals.of(*condition) != unboxed::Repr::Flag => {
                locals.materialize(&mut code, &[*condition], &mut boxed);
            }
            Terminator::Jump { target, arguments } => {
                let boxed_arguments = ir.blocks[*target].parameters.iter().zip(arguments)
                    .filter(|(parameter, _)| locals.of(**parameter) == unboxed::Repr::Boxed)
                    .map(|(_, argument)| *argument).collect::<Vec<_>>();
                locals.materialize(&mut code, &boxed_arguments, &mut boxed);
            }
            Terminator::Branch { .. } => {}
        }
        for instruction in code.drain(..) { function.instruction(&instruction); }
        for (_, array, kind, local) in view_inits.iter().filter(|(entry_block, ..)| *entry_block == block_id) {
            let storage = if *kind == 6 { runtime_abi::ARGS } else { runtime_abi::PACKED_STORAGE + *kind as u32 };
            function
                .instruction(&Block(BlockType::Empty))
                .instruction(&RefNull(HeapType::Concrete(storage)))
                .instruction(&LocalSet(*local))
                .instruction(&LocalGet(*array + offset))
                .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                .instruction(&I32Eqz)
                .instruction(&BrIf(0))
                .instruction(&LocalGet(*array + offset))
                .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::PACKED)))
                .instruction(&StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 })
                // The method local is free between instructions.
                .instruction(&LocalTee(method_local))
                .instruction(&RefTestNonNull(HeapType::Concrete(storage)))
                .instruction(&I32Eqz)
                .instruction(&BrIf(0))
                .instruction(&LocalGet(method_local))
                .instruction(&RefCastNonNull(HeapType::Concrete(storage)))
                .instruction(&LocalSet(*local))
                .instruction(&End);
        }
        match &block.terminator {
            Terminator::Throw(value) => {
                if let Some(plan) = continuation {
                    r#async::event(&mut function, 2, value.0 as u32 + offset, &slots, plan.states.len());
                    function.instruction(&Br(1));
                } else {
                    // Out of line, as `throw-value` explains.
                    function.instruction(&LocalGet(value.0 as u32 + offset))
                        .instruction(&Call(index("throw-value"))).instruction(&Unreachable);
                }
            }
            Terminator::Return(value) => {
                if continuation.is_some() {
                    r#async::complete(&mut function, 1, *value, &slots, &index);
                } else {
                    function.instruction(&LocalGet(if raw_result.is_some() { locals.raw(*value) }
                        else { value.0 as u32 + offset })).instruction(&Return);
                }
            }
            Terminator::Jump { target, arguments } => {
                // Push every replacement value before any parameter assignment.
                for (parameter, argument) in ir.blocks[*target].parameters.iter().zip(arguments) {
                    if locals.of(*parameter).maybe() {
                        function.instruction(&LocalGet(locals.raw(*argument)))
                            .instruction(&LocalGet(argument.0 as u32 + offset));
                        if locals.of(*argument).maybe() { function.instruction(&LocalGet(locals.valid(*argument))); }
                        else { function.instruction(&I32Const(1)); }
                        continue;
                    }
                    function.instruction(&LocalGet(match locals.of(*parameter) {
                        unboxed::Repr::Boxed => argument.0 as u32 + offset,
                        _ => locals.raw(*argument),
                    }));
                }
                for parameter in ir.blocks[*target].parameters.iter().rev() {
                    if locals.of(*parameter).maybe() {
                        function.instruction(&LocalSet(locals.valid(*parameter)))
                            .instruction(&LocalSet(parameter.0 as u32 + offset))
                            .instruction(&LocalSet(locals.raw(*parameter)));
                        continue;
                    }
                    function.instruction(&LocalSet(match locals.of(*parameter) {
                        unboxed::Repr::Boxed => parameter.0 as u32 + offset,
                        _ => locals.raw(*parameter),
                    }));
                }
                if !dispatch {
                    // The plan's steps branch or continue in place.
                } else if let Some(plan) = continuation.filter(|plan| plan.backedges.contains(&(block_id, *target))) {
                    r#async::yield_turn(&mut function, plan.block_entries[*target], &slots, ir.values.len(), &index);
                } else {
                    function.instruction(&I32Const(target_state(*target) as i32))
                        .instruction(&LocalSet(pc));
                    // Forward blocks occur later in this dispatch pass. Continue
                    // directly instead of rescanning every earlier block guard.
                    // Backedges and resumable states retain the loop transfer.
                    if continuation.is_some() || *target <= block_id {
                        function.instruction(&Br(1));
                    }
                }
            }
            Terminator::Branch {
                condition,
                consequent,
                alternative,
            } => {
                // Nil, false and internal undefined are falsey, including for
                // boxed numeric zero and empty UTF-16 strings. A Bool is one
                // of the two boolean sentinels, so only false is (#356). A raw
                // truth value is falsey when zero (#337).
                if locals.of(*condition) == unboxed::Repr::Flag {
                    function.instruction(&LocalGet(locals.raw(*condition))).instruction(&I32Eqz);
                } else {
                function
                    .instruction(&LocalGet(condition.0 as u32 + offset))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::FALSE, sentinels))
                    .instruction(&RefEq);
                if ir.values[condition.0].ty != Type::Bool {
                    function
                        .instruction(&LocalGet(condition.0 as u32 + offset))
                        .instruction(&RefIsNull)
                        .instruction(&I32Or);
                    function
                        .instruction(&LocalGet(condition.0 as u32 + offset))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::UNDEFINED, sentinels))
                        .instruction(&RefEq)
                        .instruction(&I32Or);
                }
                }
                if !dispatch {
                    // The plan's steps give the alternative, then the consequent.
                    function.instruction(&If(BlockType::Empty));
                    continue;
                }
                function
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&I32Const(target_state(*alternative) as i32))
                    .instruction(&Else)
                    .instruction(&I32Const(target_state(*consequent) as i32))
                    .instruction(&End)
                    .instruction(&LocalSet(pc));
                if let Some(plan) = continuation {
                    for target in BTreeSet::from([*consequent, *alternative]) {
                        if plan.backedges.contains(&(block_id, target)) {
                            function.instruction(&LocalGet(pc)).instruction(&I32Const(plan.block_entries[target] as i32))
                                .instruction(&I32Eq).instruction(&If(BlockType::Empty));
                            r#async::yield_turn(&mut function, plan.block_entries[target], &slots, ir.values.len(), &index);
                            function.instruction(&End);
                        }
                    }
                }
                if continuation.is_some() || *consequent <= block_id || *alternative <= block_id {
                    function.instruction(&Br(1));
                }
            }
        }
        if dispatch { function.instruction(&End); }
    }
    if let Some(plan) = continuation {
        function.instruction(&LocalGet(pc)).instruction(&I32Const(plan.states.len() as i32))
            .instruction(&I32Eq).instruction(&If(BlockType::Empty));
        r#async::unwind(&mut function, &slots, ir.values.len(), &index);
        function.instruction(&Br(1)).instruction(&End);
    }
    if dispatch { function.instruction(&Unreachable).instruction(&End); }
    if let Some(plan) = continuation {
        // Language exceptions thrown by any compiled operation become an
        // explicit unwind event. Wasm traps remain runtime/host recovery work.
        function.instruction(&Unreachable).instruction(&End).instruction(&Unreachable)
            .instruction(&End).instruction(&LocalSet(slots.outcome));
        r#async::event(&mut function, 2, slots.outcome, &slots, plan.states.len());
        function.instruction(&Br(0)).instruction(&End);
    }
    function.instruction(&Unreachable).instruction(&End);

    Ok(function)
}
