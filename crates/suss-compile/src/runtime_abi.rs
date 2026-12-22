//! The shared GC runtime: an import-free core module that every fragment links
//! against, versioned by [`VERSION`]. Longs, doubles, BigInts, ratios and
//! BigDecimals have distinct representations; typed primitive entries keep
//! numeric arguments/results raw. Strings use UTF-16.
//! Construction indices below are implementation details, not artifact ABI IDs.
pub(crate) use bitwise::CAST_RAW_EXPORTS;

use std::borrow::Cow;
use wasm_encoder::*;
pub mod leaves;
#[macro_use]
mod builder;
use builder::{Code, Locals, THROW_FUNCTION, throw_error};
mod arithmetic;
mod apply;
mod arrays;
mod continuation;
mod bitwise;
mod callable_properties;
mod closure_properties;
mod coercions;
mod comparisons;
mod extrema;
mod dynamic;
mod error_constructors;
mod exceptions;
mod identity_hash;
mod longs;
mod parse_long;
mod bigints;
mod ratios;
mod decimals;
mod maps;
mod chunks;
mod transient_vectors;
mod transient_maps;
mod named_properties;
mod native_protocols;
mod nominal;
mod numeric;
mod numeric_cast_errors;
mod packed_arrays;
mod numeric_hash;
mod case_hash;
mod numeric_operands;
mod random;
mod evaluation;
mod native_identity;
pub(crate) mod native_values;
mod object_methods;
mod predicates;
mod array_classes;
mod range_errors;
mod string_methods;
mod string_char_at;
mod type_values;
pub(crate) mod numeric_classes;

mod artifact;
mod bindings;
mod dispatch;
mod globals;
mod keyword_intern;
mod layout;
mod named_sites;
mod scalar_storage;

pub use artifact::{Manifest, verify_artifact};
pub use layout::*;
pub use named_sites::named_site_initializer;
pub(crate) use named_sites::{
    SITE_DESCRIPTOR, SITE_DESCRIPTOR_2, SITE_EPOCH, SITE_EPOCH_2, SITE_METHOD, SITE_METHOD_2,
    SITE_OWNER, SITE_OWNER_EPOCH, SITE_OWNER_VALUE, SITE_SLOT,
};

pub const VERSION: u32 = 15;
// The language sentinels. Every i31 is a long (ADR-0003); nil is a null
// eqref, and false, true and undefined are SENTINEL structs held in runtime
// globals that fragments import. Code names a sentinel with these and builds
// it with `sentinel_value`; the numbers are only the SENTINEL struct's tag.
pub const NIL: i32 = 0;
pub const FALSE: i32 = 2;
pub const TRUE: i32 = 4;
// Internal constructor/ordinary-type-call undefined, distinct from source nil.
pub const UNDEFINED: i32 = 6;
// Right after the numeric stack global, before any initializer that uses them.
pub(crate) const FALSE_GLOBAL: u32 = numeric::ERROR_GLOBALS + 1;
pub(crate) const TRUE_GLOBAL: u32 = FALSE_GLOBAL + 1;
pub(crate) const UNDEFINED_GLOBAL: u32 = TRUE_GLOBAL + 1;
/// Runtime export names of the sentinel globals, in tag order.
pub const SENTINEL_EXPORTS: [(&str, i32); 3] =
    [("sentinel-false", FALSE), ("sentinel-true", TRUE), ("sentinel-undefined", UNDEFINED)];

/// A sentinel inside the runtime module, where its globals are local.
pub(crate) fn sentinel_value(value: i32) -> Instruction<'static> {
    sentinel_in(value, FALSE_GLOBAL)
}
/// A sentinel in a module whose false, true and undefined globals start at
/// `first` in tag order, such as a fragment that imports them.
pub fn sentinel_in(value: i32, first: u32) -> Instruction<'static> {
    match value {
        NIL => Instruction::RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }),
        FALSE => Instruction::GlobalGet(first),
        TRUE => Instruction::GlobalGet(first + 1),
        UNDEFINED => Instruction::GlobalGet(first + 2),
        other => panic!("not a sentinel: {other}"),
    }
}
/// `[cond] -> [boolean]`: true for a nonzero i32, false for zero.
pub fn boolean_in(first: u32) -> [Instruction<'static>; 5] {
    [
        Instruction::If(BlockType::Result(VALUE)),
        Instruction::GlobalGet(first + 1),
        Instruction::Else,
        Instruction::GlobalGet(first),
        Instruction::End,
    ]
}
/// `[] -> [i32]`: whether a local holds a number, a long or a double.
pub fn number_test(local: u32) -> Vec<Instruction<'static>> {
    longs::number_test(local)
}
pub use longs::{long_box_in, long_test, long_to_i64, number_to_f64};
pub(crate) use longs::hash_long_in;
/// A packed array kind's element name, as `^longs` names `long` (#389).
pub(crate) fn packed_kind_name(kind: usize) -> &'static str {
    packed_arrays::KINDS[kind].0
}
pub(crate) fn boolean() -> [Instruction<'static>; 5] {
    boolean_in(FALSE_GLOBAL)
}
const VALUE: ValType = ValType::Ref(RefType::EQREF);

/// Whether to name functions in the runtime and emitted modules, for
/// profilers (#443): SUSS_FUNCTION_NAMES set to anything but empty or 0.
pub(crate) fn function_names_wanted() -> bool {
    std::env::var("SUSS_FUNCTION_NAMES").is_ok_and(|value| !value.is_empty() && value != "0")
}

/// Runtime exports by arity (ADR-0004): `call-k` takes any callee and k
/// arguments, the out-of-line path of a call site; `arity-error-k` is the
/// entry of type `$callk` for an arity a function lacks.
/// A closure call site's entry for a callee, and its initial entry (#378).
pub const CALL_ENTRY_EXPORTS: [&str; MAX_FIXED as usize + 1] = [
    "call-entry-0", "call-entry-1", "call-entry-2", "call-entry-3", "call-entry-4",
    "call-entry-5", "call-entry-6", "call-entry-7", "call-entry-8",
];
pub const CALL_FALLBACK_EXPORTS: [&str; MAX_FIXED as usize + 1] = [
    "call-fallback-0", "call-fallback-1", "call-fallback-2", "call-fallback-3", "call-fallback-4",
    "call-fallback-5", "call-fallback-6", "call-fallback-7", "call-fallback-8",
];
pub const CALL_EXPORTS: [&str; MAX_FIXED as usize + 1] =
    ["call-0", "call-1", "call-2", "call-3", "call-4", "call-5", "call-6", "call-7", "call-8"];
pub const ARITY_ERROR_EXPORTS: [&str; MAX_FIXED as usize + 1] = [
    "arity-error-0", "arity-error-1", "arity-error-2", "arity-error-3", "arity-error-4",
    "arity-error-5", "arity-error-6", "arity-error-7", "arity-error-8",
];
const CALLABLE_KEY_COUNT: i32 = 23;
globals! { object_methods::CURRENT_THIS + 1;
    /// The runtime's universal code struct, shared by every universal closure.
    pub(crate) UNIVERSAL_CODE_GLOBAL,
    /// IFn's `-invoke` keys for the out-of-line call path: an `ARGS` indexed by
    /// signature arity (receiver included: 1 to 22, the last with `rest`), or
    /// null before IFn.
    pub(crate) CALLABLE_KEYS_GLOBAL,
    /// Protocol dispatchers' shared code struct (#355).
    pub(crate) DISPATCH_CODE_GLOBAL,
    /// The interned keywords (#361): `KEYWORD_BUCKETS` chains of `[keyword,
    /// next]`, by a hash of the full name, or null before the first.
    pub(crate) KEYWORDS_GLOBAL,
    /// The interned keywords' descriptor, from the first keyword interned, or null.
    pub(crate) KEYWORD_DESCRIPTOR_GLOBAL,
    /// Bumped by every protocol method table write; a call site's method cache
    /// holds only while it is unchanged (#355). Exported as `protocol-epoch`.
    pub(crate) PROTOCOL_EPOCH_GLOBAL,
    /// PersistentVector's descriptor, which core registers once it is defined, or
    /// nil before (#378): `vector-nth` and `vector-count` read only that type.
    pub(crate) VECTOR_DESCRIPTOR_GLOBAL,
    /// PersistentArrayMap's descriptor, which core registers once it is
    /// defined, or nil before (#442): `array-map-get` reads only that type.
    pub(crate) ARRAY_MAP_DESCRIPTOR_GLOBAL,
    /// The descriptors of PersistentHashMap, BitmapIndexedNode, ArrayNode and
    /// PersistentHashSet, which core registers, or nil before (#442).
    pub(crate) HASH_MAP_DESCRIPTOR_GLOBAL,
    pub(crate) BITMAP_NODE_DESCRIPTOR_GLOBAL,
    pub(crate) ARRAY_NODE_DESCRIPTOR_GLOBAL,
    pub(crate) HASH_SET_DESCRIPTOR_GLOBAL,
    /// Set by `map-assoc-add` when it adds a key, for `map-assoc` to count
    /// it (#801). `map-assoc` clears it before each walk.
    pub(crate) MAP_KEY_ADDED_GLOBAL,
    /// The code structs of the `+`, `-`, `*` and `/` closures, in that order
    /// (#444): the universal entries, but direct ones for one and two arguments,
    /// and for none to `+` and `*`.
    pub(crate) ARITHMETIC_CODE_GLOBAL,
}
/// `call-k`'s cache of object callees' `-invoke` methods (#445), for k below
/// MAX_FIXED: per k, OBJECT_CALL_WAYS ways of [descriptor, protocol epoch,
/// method, the method's entry for k + 1], then the next way to replace. An
/// entry held in a global calls without wasmtime's out-of-line function
/// reference read from a struct.
pub(crate) const OBJECT_CALL_CACHE_GLOBAL: u32 = ARITHMETIC_CODE_GLOBAL + 4;
/// Canonical MapEntry, appended after existing private registries (#351).
pub(crate) const MAP_ENTRY_DESCRIPTOR_GLOBAL: u32 = transient_maps::GLOBAL_LIMIT;
const OBJECT_CALL_WAYS: u32 = 4;
const OBJECT_CALL_STRIDE: u32 = 4 * OBJECT_CALL_WAYS + 1;
fn object_call_way(k: u32, way: u32) -> u32 {
    OBJECT_CALL_CACHE_GLOBAL + k * OBJECT_CALL_STRIDE + 4 * way
}
const KEYWORD_BUCKETS: i32 = 4096;

type Signature = (Vec<ValType>, Vec<ValType>);
type Signatures = std::collections::BTreeMap<String, Signature>;

struct Runtime {
    bytes: Vec<u8>,
    signatures: Signatures,
}

struct Builder {
    signatures: Signatures,
    types: TypeSection,
    functions: FunctionSection,
    exports: ExportSection,
    code: CodeSection,
    count: u32,
    next_type: u32,
    names: std::collections::BTreeMap<String, u32>,
}
impl Builder {
    fn function(
        &mut self,
        name: &str,
        params: &[ValType],
        results: &[ValType],
        instructions: &[Instruction<'_>],
    ) -> u32 {
        self.function_with_locals(name, params, results, &[], instructions)
    }
    /// A private function of one of the shared group's function types, such as
    /// an entry `$callk`. Not exported.
    fn typed(&mut self, ty: u32, locals: &[(u32, ValType)], instructions: &[Instruction<'_>]) -> u32 {
        let index = self.count;
        self.functions.function(ty);
        let mut function = Function::new(locals.iter().copied());
        for instruction in instructions {
            function.instruction(instruction);
        }
        function.instruction(&Instruction::End);
        self.code.function(&function);
        self.count += 1;
        index
    }
    fn function_with_locals(
        &mut self,
        name: &str,
        params: &[ValType],
        results: &[ValType],
        locals: &[(u32, ValType)],
        instructions: &[Instruction<'_>],
    ) -> u32 {
        let index = self.count;
        leaves::check(name, params, results);
        let previous = self.signatures.insert(name.to_owned(), (params.to_vec(), results.to_vec()));
        assert!(previous.is_none(), "duplicate runtime export {name}");
        self.names.insert(name.to_owned(), index);
        self.types
            .ty()
            .function(params.iter().copied(), results.iter().copied());
        self.functions.function(self.next_type);
        self.next_type += 1;
        self.exports.export(name, ExportKind::Func, self.count);
        let mut function = Function::new(locals.iter().copied());
        for instruction in instructions {
            function.instruction(instruction);
        }
        function.instruction(&Instruction::End);
        self.code.function(&function);
        self.count += 1;
        index
    }
}

/// Generate the production core runtime, without target imports. Private numeric
/// conversion scratch memory is separate from GC language storage.
/// These storage/numeric intrinsics are for verified lowering, not user APIs.
/// Generic invocation checks arity centrally and throws a language error.
/// Target adapters and compiler lowering remain separate.
pub fn module() -> Vec<u8> {
    runtime().bytes.clone()
}

fn runtime() -> &'static Runtime {
    static RUNTIME: std::sync::OnceLock<Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(assembly::build_module)
}

/// A fragment imports the same parameter and result types used to build the
/// runtime. Shared call entries already have a type in the recursive prelude.
pub(crate) fn signature(name: &str) -> &'static Signature {
    runtime().signatures.get(name).unwrap_or_else(|| panic!("missing runtime export {name}"))
}

mod assembly;
