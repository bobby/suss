use super::*;

pub use crate::runtime_abi::leaves::Bitwise;

impl Bitwise {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "int" => Self::Int,
            "bit-and" => Self::And,
            "bit-or" => Self::Or,
            "bit-xor" => Self::Xor,
            "bit-and-not" => Self::AndNot,
            "bit-not" => Self::Not,
            "bit-clear" => Self::Clear,
            "bit-flip" => Self::Flip,
            "bit-set" => Self::Set,
            "bit-test" => Self::Test,
            "bit-shift-left" => Self::Left,
            "bit-shift-right" => Self::Right,
            "unsigned-bit-shift-right" => Self::Unsigned,
            "bit-shift-right-zero-fill" => Self::Unsigned,
            "imul" => Self::Imul,
            _ => return None,
        })
    }
    /// Shipped core's 32-bit form of an inline bit operation.
    pub(crate) fn int32(self) -> Self {
        match self {
            Self::Int | Self::IntPrimitive | Self::IntFloat => Self::Int32,
            Self::And => Self::Int32And,
            Self::Or => Self::Int32Or,
            Self::Xor => Self::Int32Xor,
            Self::Left => Self::Int32Left,
            Self::Right => Self::Int32Right,
            Self::Unsigned => Self::Int32Unsigned,
            other => other,
        }
    }
}
/// Original private nominal lowering operations. Arrays here are internal
/// construction storage, never source-language persistent collections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nominal {
    Leaf(crate::runtime_abi::leaves::Leaf),
    /// Immutable private tests; public predicate cells remain live.
    IsNumber,
    IsBigInt,
    IsRatio,
    IsDecimal,
    IsMathContext,
    IsBigInteger,
    /// Whether the operand is a long: an i31 or a boxed long (#388).
    IsLongValue,
    /// `(aget a i)` of an array tagged with a packed element type, its kind
    /// in `packed_arrays::KINDS` order (#389): the element read inline when
    /// `a` is such an array and `i` an i31 in range, else the generic path.
    PackedGet(usize),
    /// `(aset a i v)` likewise, for int, long and double arrays (#389).
    PackedSet(usize),
    /// Copy a valid object-array range when bulk copying preserves core's
    /// loop direction, otherwise return undefined for the original loop.
    ObjectArrayCopy(bool),
    /// Internal precondition for virtual literal-vector storage.
    ScalarVectorGuard,
    /// Canonical MapEntry admission/registration (#351).
    ScalarMapEntryGuard,
    /// `map-get(m, k)` (#442): a map's value for a key only its reference
    /// equals, nil when absent, or undefined.
    ArrayMapGet,
    /// `map-contains(m, k)` (#442): true or false, or undefined.
    MapContains,
    /// `map-get-or(m, k, not-found)` (#442): as map-get, not-found when absent.
    MapGetOr,
    /// A `^long` or `^double` parameter's value (#385): Clojure's checked
    /// longCast or doubleCast of the argument, kept as a raw i64 or f64.
    LongCast,
    /// Private addition after an owned loop proves its counters/offsets bounded.
    ChunkIndexAdd,
    DoubleCast,
    /// Fresh Object boxing of a source primitive floating expression.
    BoxDoubleObject,
    /// Clojure num inline: retain nil/Number, otherwise throw an owned error.
    NumCheck,
    /// Core's `unchecked-long` (#448): a raw i64 as LongCast, through its own
    /// cast for anything but a long.
    UncheckedLongCast,
    IsString,
    IsBoolean,
    /// The runtime's undefined, a fast path's "not here" answer (#442).
    IsFastPathMiss,
    DisplayLeaf(Phase),
    /// Inline `identical?` (#356): a reference test, with the runtime's test
    /// only for two boxed or string operands that aren't the same reference.
    Identical,
    /// Whether every operand is an i31: a long in i31 range, whose value is
    /// its identity (#387).
    AllSmallIntegers,
    /// `number-hash` (#387): Clojure's hash of a number, for an operand
    /// already known to be one.
    NumberHash,
    /// Whether the operand is an object with a descriptor (a deftype,
    /// defrecord or other nominal instance), whose protocol methods are in
    /// its descriptor's method table (#378).
    IsObject,
    /// Whether the two operands are the same reference (#387): `identical?`
    /// for an operand that is never a boxed double, such as a keyword.
    SameReference,
    /// Whether the operand is a descriptor: a bound protocol method key (#378).
    IsDescriptor,
    IsClosure,
    BindCallable,
    /// A direct-linked definition (#360), its var's slot and the definition
    /// packed by `link_pair`: write its closure, the argument, to the slot.
    DirectLinkDefine(usize),
    /// The interned keyword equal to the constructed one, the argument: the
    /// first keyword made with its name (#361), as Clojure interns keywords.
    KeywordIntern,
    /// A fragment's cache of the interned keyword for the numbered keyword
    /// cell (#387): nil until `KeywordCacheSet` stores the keyword, the
    /// argument, which it returns. A keyword cell never changes once defined.
    KeywordCacheGet(usize),
    KeywordCacheSet(usize),
    /// Whether that cache is still empty.
    KeywordCacheEmpty(usize),
    /// `set!` of a direct-linked var also writes its slot, the slot number
    /// here, so its direct calls reach the new value, as a redefinition (#360).
    DirectLinkSet(usize),
    /// A direct-linked var's slot, the callee of a call compiled while the
    /// packed definition was the var's (#360).
    DirectLinkRead(usize),
    /// Registers IFn's `-invoke` key for a signature arity with the runtime's
    /// out-of-line call path (ADR-0004): an arity long and the key.
    CallableKeyRegister,
    /// Private selected binding-cell presence, not value truthiness.
    BindingDefined,
    /// Compiler-only construction of the shared Wasm getter for a native Var.
    BindingGetter,
    /// Compiler-authored Var publication. The staged flag is set only on the
    /// converted source declaration, never inferred from a language call/name.
    VarMetadataDefine { staged: bool, macro_flag: Option<bool> },
    /// Compiler-only dynamic-frame snapshot, preserving private deferred values.
    BindingSnapshot,
    /// Compiler-only root definition, independent of the current dynamic frame.
    BindingRootSet,
    BindingRootDefine,
    ObjectDescriptor,
    MethodGet,
    /// A non-object receiver's native or default implementation of a
    /// protocol method (#445): the protocol fn read at the site and the
    /// receiver; the implementation, or nil.
    NativeMethodGet,
    LiveDispatcher,
    IFnLiveDispatcher,
    NativeMarker(NativeKind),
    NativeSet(NativeKind),
    Array,
    /// A user type descriptor: field names, then the given number of trailing
    /// names of its `^:mutable` fields.
    Descriptor(usize),
    Class,
    Protocol,
    Construct,
    PrivateConstruct,
    PrivateField(usize),
    Instance,
    Field(usize),
    FieldSet(usize),
    /// Unprivileged named access: owner, name, then the class value of the
    /// type whose inline method body contains the access, or nil.
    NamedGet,
    CallableGet,
    /// Owner, name, enclosing class value or nil, assigned value.
    NamedSet,
    /// Privileged forms emitted only for the shipped `suss.core` bootstrap: core
    /// type descriptors whose internals are private, and named access to them.
    CoreDescriptor,
    /// A core collection class whose whitelisted statics user code may read.
    CoreStaticsDescriptor,
    /// A core type with public fields that is still closed to extension.
    CoreClosedDescriptor,
    /// A core type with private internals whose constructor user code may call
    /// (MapEntry, LazySeq, ...), as in Clojure; hash caches stay unforgeable.
    CoreConstructibleDescriptor,
    CoreNamedGet,
    CoreNamedSet,
    /// Rejects a built-in core class before user code extends a core protocol
    /// or Object methods onto it, whatever form produced the class value.
    BuiltinClassGuard,
    /// Instance -> instance after unprivileged construction: rejects core types
    /// with private internals and forged hash caches of public-field core types.
    BuiltinConstructGuard,
    ApplySpread,
    NumericClass(u8),
    /// Reject a numeric Class callee before evaluating its call arguments.
    CheckNumericCallee,
    CurrentThis,
    ObjectSet,
    ObjectInvoke,
    Key(usize),
    Dispatcher,
    Set,
    Marker,
    Satisfies,
    ProtocolSatisfies,
    NativeSatisfies,
}
impl Nominal {
    pub fn result(self) -> Type {
        match self {
            Self::Leaf(leaf) => leaf.result(),
            Self::ChunkIndexAdd | Self::BoxDoubleObject => Type::Number,
            Self::BindingDefined
            | Self::IsNumber
            | Self::IsRatio
            | Self::IsBigInt
            | Self::IsBigInteger
            | Self::IsDecimal | Self::IsMathContext
            | Self::IsString
            | Self::IsBoolean
            | Self::IsFastPathMiss
            | Self::Identical
            | Self::SameReference
            | Self::AllSmallIntegers
            | Self::IsObject
            | Self::IsDescriptor
            | Self::IsClosure
            | Self::Instance
            | Self::Satisfies
            | Self::ProtocolSatisfies | Self::NativeSatisfies
            | Self::IsLongValue
            | Self::ScalarVectorGuard
            | Self::ScalarMapEntryGuard
            | Self::NativeMarker(_)
            | Self::KeywordCacheEmpty(_) => Type::Bool,
            _ => Type::Value,
        }
    }
    pub(crate) fn valid(self, arguments: &[Type]) -> bool {
        let count = arguments.len();
        count <= i32::MAX as usize
            && match self {
                Self::Leaf(leaf) => count == leaf.arity(),
                Self::Array => true,
                Self::NumCheck => count == 2 && arguments[1] == Type::String,
                Self::VarMetadataDefine { macro_flag, .. } => count == if macro_flag.is_some() { 2 } else { 3 },
                Self::ApplySpread => count >= 2,
                Self::CurrentThis => count == 0,
                Self::NumericClass(kind) => count == 0 && usize::from(kind) < crate::runtime_abi::numeric_classes::NAMES.len(),
                Self::Identical | Self::SameReference | Self::ChunkIndexAdd => count == 2,
                Self::AllSmallIntegers => count >= 1,
                Self::NumberHash => count == 1,
                Self::IsObject | Self::IsDescriptor | Self::ScalarVectorGuard
            | Self::ScalarMapEntryGuard => count == 1,
                Self::IsLongValue | Self::LongCast | Self::DoubleCast | Self::BoxDoubleObject | Self::UncheckedLongCast => count == 1,
                Self::PackedGet(_) | Self::ArrayMapGet | Self::MapContains => count == 2,
                Self::ObjectArrayCopy(_) => count == 5,
                Self::MapGetOr => count == 3,
                Self::PackedSet(_) => count == 3,
                Self::IsNumber | Self::IsRatio | Self::IsDecimal | Self::IsMathContext | Self::IsBigInt | Self::IsBigInteger | Self::IsString | Self::IsBoolean | Self::IsFastPathMiss | Self::DisplayLeaf(_) | Self::IsClosure | Self::CheckNumericCallee => count == 1,
                Self::BindingDefined | Self::BindingGetter | Self::BindingSnapshot | Self::ObjectDescriptor => count == 1,
                Self::BindingRootSet | Self::BindingRootDefine => count == 2,
                Self::BindCallable | Self::MethodGet | Self::NativeMethodGet | Self::CallableKeyRegister => count == 2,
                Self::DirectLinkDefine(_) | Self::DirectLinkSet(_) | Self::KeywordIntern | Self::KeywordCacheSet(_) => count == 1,
                Self::DirectLinkRead(_) | Self::KeywordCacheGet(_) | Self::KeywordCacheEmpty(_) => count == 0,
                Self::NamedGet => count == 3 && arguments[1] == Type::String,
                Self::CoreNamedGet => count == 2 && arguments[1] == Type::String,
                // Unprivileged callable reads also carry the caller (#278).
                Self::CallableGet => matches!(count, 3 | 4) && arguments[1] == Type::String,
                Self::NamedSet => count == 4 && arguments[1] == Type::String,
                Self::CoreNamedSet | Self::ObjectSet => count == 3 && arguments[1] == Type::String,
                Self::ObjectInvoke => count >= 2,
                Self::LiveDispatcher | Self::NativeSet(_) => count == 2,
                Self::IFnLiveDispatcher => count == 3,
                Self::NativeMarker(_) => count == 1,
                Self::Descriptor(mutable) => mutable < count && arguments.iter().all(|ty| *ty == Type::String),
                Self::CoreDescriptor | Self::CoreStaticsDescriptor | Self::CoreClosedDescriptor | Self::CoreConstructibleDescriptor => count >= 1 && arguments.iter().all(|ty| *ty == Type::String),
                Self::Construct | Self::PrivateConstruct => count >= 1,
                Self::Instance | Self::Satisfies | Self::ProtocolSatisfies | Self::NativeSatisfies | Self::Marker => {
                    count == 2
                }
                Self::Set => count == 3,
                Self::Field(index) | Self::PrivateField(index) | Self::Key(index) => count == 1 && index <= i32::MAX as usize,
                Self::FieldSet(index) => count == 2 && index <= i32::MAX as usize,
                Self::Class | Self::Protocol | Self::Dispatcher | Self::BuiltinClassGuard | Self::BuiltinConstructGuard => count == 1,
            }
    }
}
