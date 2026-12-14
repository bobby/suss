use super::*;

/// Checked scalar bitwise primitive; direct macro folds retain nested evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bitwise {
    Int,
    /// Source-selected primitive overloads; all three retain source int kind.
    IntPrimitive,
    IntFloat,
    And,
    Or,
    Xor,
    AndNot,
    Not,
    Clear,
    Flip,
    Set,
    Test,
    Left,
    Right,
    Unsigned,
    /// Shipped core's private 32-bit operations, as ClojureScript's, which
    /// its hashing and collection tries depend on (#336).
    Int32,
    Int32And,
    Int32Or,
    Int32Xor,
    Int32Left,
    Int32Right,
    Int32Unsigned,
    Imul,
    /// Private Clojure numeric casts: the operand and a `CASTS` index (#336).
    Cast,
    /// Private Java Number.intValue conversion for Clojure comparators.
    IntValue,
    /// Private scalar binary64 storage adapters; never public bitwise macros.
    F64Coerce,
    F64Word0,
    F64Word4,
    F64Floor,
    F64Ceil,
    F64Finite,
    F64SafeInteger,
    F64TimeClip,
    /// Execution-time entropy; never a compiler constant or a pure operation.
    RandomDouble,
    EvaluateForm,
    NamespaceInterns,
    DeclareBinding,
    HashUnencodedChars,
    BindingGetterUnboundInit,
    BindingGetterRootSet,
    BindingGetterRootGet,
    SafeIntegerRemainder,
    F64Remainder,
    IdentityUid,
    /// Private exact numeric operations behind core's `quot`, `rem`, `abs`,
    /// `unchecked-*`, `integer?` and `double?` (#335).
    Quot,
    Rem,
    Abs,
    UncheckedAdd,
    UncheckedSubtract,
    UncheckedSubtractPrimitive,
    UncheckedMultiply,
    UncheckedNegate,
    PromoteAdd, PromoteSubtract, PromoteSubtractPrimitive, PromoteMultiply, PromoteNegate,
    ToBigInt, ToBigInteger, MakeRatio, RatioNumerator, RatioDenominator, RatioInteger,
    /// Source max/min distinguish primitive double/double Math operations,
    /// primitive long/long results, and Object-returning overloads (#337).
    Max,
    Min,
    LongMax,
    LongMin,
    DoubleMax,
    DoubleMin,
    LongTest,
    DoubleTest,
    /// Private Java `(long)` narrowing of a number, for counts computed with
    /// doubles, as in `drop`'s `Math/ceil`.
    ToLong,
    /// Private exact count of an integer range, without overflow.
    RangeCount,
    /// Private exact integer parsing for core's reader.
    ParseLong,
    /// Private exact Clojure decimal-string parsing for public core parse-long.
    ParseDecimalLong,
    /// Private Clojure `hasheq` of a number, for core's `hash` (#336).
    HashNumber,
    /// Private Java hashCode for case dispatch; deliberately distinct from hasheq.
    CaseNumberHash,
    /// Private Clojure `=` of scalars: numbers equal only within a category
    /// (#336).
    Equiv,
    /// Private packed primitive arrays for core's constructors: a new zeroed
    /// array of an element kind and length, and an unchecked element store
    /// (#336).
    PackedNew,
    PackedStore,
    PackedTest,
    /// Whether a value is an object array (#378).
    ObjectsTest,
    /// Register PersistentVector's type, by its empty vector (#378).
    VectorType,
    ArrayMapType,
    /// A PersistentVector's count, or undefined for anything else (#378).
    VectorCount,
    /// Copy a range between packed arrays of one element kind (#350).
    PackedCopy,
    /// The set bits of a value's int32, as core's `bit-count` (#443).
    BitCount,
}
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
    /// A raw result from the same checked/coercing boxed operand helper.
    pub(crate) fn raw_export(self) -> Option<&'static str> {
        Some(match self {
            Self::And => "primitive-bit-and-raw",
            Self::Or => "primitive-bit-or-raw",
            Self::Xor => "primitive-bit-xor-raw",
            Self::AndNot => "primitive-bit-and-not-raw",
            Self::Not => "primitive-bit-not-raw",
            Self::Clear => "primitive-bit-clear-raw",
            Self::Flip => "primitive-bit-flip-raw",
            Self::Set => "primitive-bit-set-raw",
            Self::Test => "primitive-bit-test-raw",
            Self::Left => "primitive-bit-shift-left-raw",
            Self::Right => "primitive-bit-shift-right-raw",
            Self::Unsigned => "primitive-unsigned-bit-shift-right-raw",
            Self::Int32 => "int32-int-raw",
            Self::Int32And => "int32-bit-and-raw",
            Self::Int32Or => "int32-bit-or-raw",
            Self::Int32Xor => "int32-bit-xor-raw",
            Self::Int32Left => "int32-bit-shift-left-raw",
            Self::Int32Right => "int32-bit-shift-right-raw",
            Self::Int32Unsigned => "int32-unsigned-bit-shift-right-raw",
            Self::Imul => "int32-imul-raw",
            Self::BitCount => "int32-bit-count-raw",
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
    pub(crate) fn export(self) -> &'static str {
        match self {
            Self::Int => "primitive-int",
            Self::IntPrimitive => "number-cast-int",
            Self::IntFloat => "number-cast-int-float",
            Self::And => "primitive-bit-and",
            Self::Or => "primitive-bit-or",
            Self::Xor => "primitive-bit-xor",
            Self::AndNot => "primitive-bit-and-not",
            Self::Not => "primitive-bit-not",
            Self::Clear => "primitive-bit-clear",
            Self::Flip => "primitive-bit-flip",
            Self::Set => "primitive-bit-set",
            Self::Test => "primitive-bit-test",
            Self::Left => "primitive-bit-shift-left",
            Self::Right => "primitive-bit-shift-right",
            Self::Unsigned => "primitive-unsigned-bit-shift-right",
            Self::Int32 => "int32-int",
            Self::Int32And => "int32-bit-and",
            Self::Int32Or => "int32-bit-or",
            Self::Int32Xor => "int32-bit-xor",
            Self::Int32Left => "int32-bit-shift-left",
            Self::Int32Right => "int32-bit-shift-right",
            Self::Int32Unsigned => "int32-unsigned-bit-shift-right",
            Self::Imul => "int32-imul",
            Self::Cast => "number-cast",
            Self::IntValue => "number-int-value",
            Self::F64Coerce => "primitive-f64-coerce",
            Self::F64Word0 => "primitive-f64-word0",
            Self::F64Word4 => "primitive-f64-word4",
            Self::F64Floor => "primitive-f64-floor",
            Self::F64Ceil => "primitive-f64-ceil",
            Self::F64Finite => "primitive-f64-finite",
            Self::F64SafeInteger => "primitive-f64-safe-integer",
            Self::F64TimeClip => "primitive-f64-time-clip",
            Self::RandomDouble => "random-double",
            Self::EvaluateForm => "evaluate-form",
            Self::NamespaceInterns => "namespace-interns",
            Self::DeclareBinding => "binding-declare",
            Self::HashUnencodedChars => "hash-unencoded-chars",
            Self::BindingGetterUnboundInit => "binding-getter-unbound-init!",
            Self::BindingGetterRootSet => "binding-getter-root-set!",
            Self::BindingGetterRootGet => "binding-getter-root-get",
            Self::SafeIntegerRemainder => "primitive-safe-integer-remainder",
            Self::F64Remainder => "primitive-f64-remainder",
            Self::IdentityUid => "identity-uid",
            Self::Quot => "number-quot",
            Self::Rem => "number-rem",
            Self::Abs => "number-abs",
            Self::UncheckedAdd => "number-unchecked-add",
            Self::UncheckedSubtract => "number-unchecked-subtract",
            Self::UncheckedSubtractPrimitive => "number-unchecked-subtract-primitive",
            Self::UncheckedMultiply => "number-unchecked-multiply",
            Self::UncheckedNegate => "number-unchecked-negate",
            Self::PromoteAdd => "number-promote-add",
            Self::PromoteSubtract => "number-promote-subtract",
            Self::PromoteSubtractPrimitive => "number-promote-subtract-primitive",
            Self::PromoteMultiply => "number-promote-multiply",
            Self::PromoteNegate => "number-promote-negate",
            Self::MakeRatio => "ratio-new",
            Self::RatioNumerator => "ratio-numerator",
            Self::RatioDenominator => "ratio-denominator",
            Self::RatioInteger => "ratio-integer",
            Self::ToBigInt => "integer-bigint",
            Self::ToBigInteger => "integer-biginteger",
            Self::Max | Self::LongMax => "number-max",
            Self::Min | Self::LongMin => "number-min",
            Self::DoubleMax => "number-double-max",
            Self::DoubleMin => "number-double-min",
            Self::LongTest => "number-long?",
            Self::DoubleTest => "number-double?",
            Self::ToLong => "number-to-long",
            Self::RangeCount => "number-range-count",
            Self::ParseLong => "number-parse-long",
            Self::ParseDecimalLong => "number-parse-decimal-long",
            Self::HashNumber => "number-hash",
            Self::CaseNumberHash => "case-number-hash",
            Self::Equiv => "number-equiv",
            Self::PackedNew => "packed-array-new",
            Self::PackedStore => "packed-array-store",
            Self::PackedTest => "packed-array-test",
            Self::ObjectsTest => "object-array-test",
            Self::VectorType => "vector-type-register",
            Self::ArrayMapType => "array-map-type-register",
            Self::VectorCount => "vector-count",
            Self::PackedCopy => "packed-array-copy",
            Self::BitCount => "int32-bit-count",
        }
    }
    pub(crate) fn arity(self) -> usize {
        match self {
            Self::RandomDouble => 0,
            Self::BindingGetterRootSet => 3,
            Self::EvaluateForm | Self::NamespaceInterns | Self::DeclareBinding | Self::HashUnencodedChars | Self::BindingGetterRootGet => 1,
            Self::Int | Self::IntPrimitive | Self::IntFloat
            | Self::Int32
            | Self::Not
            | Self::F64Coerce
            | Self::F64Word0
            | Self::F64Word4
            | Self::F64Floor
            | Self::F64Ceil
            | Self::F64Finite
            | Self::F64SafeInteger
            | Self::F64TimeClip
            | Self::IdentityUid
            | Self::Abs
            | Self::UncheckedNegate
            | Self::PromoteNegate | Self::ToBigInt | Self::ToBigInteger | Self::RatioNumerator | Self::RatioDenominator | Self::RatioInteger
            | Self::LongTest
            | Self::DoubleTest
            | Self::ToLong
            | Self::ParseDecimalLong
            | Self::IntValue
            | Self::HashNumber
            | Self::CaseNumberHash
            | Self::PackedTest
            | Self::ObjectsTest
            | Self::VectorType
            | Self::ArrayMapType
            | Self::VectorCount
            | Self::BitCount => 1,
            Self::PackedCopy => 5,
            Self::ParseLong => 4,
            Self::RangeCount | Self::PackedStore => 3,
            _ => 2,
        }
    }
    pub(crate) fn variadic(self) -> bool {
        matches!(
            self,
            Self::And
                | Self::Or
                | Self::Xor
                | Self::AndNot
                | Self::Int32And
                | Self::Int32Or
                | Self::Int32Xor
        )
    }
    pub(crate) fn result(self) -> Type {
        if matches!(
            self,
            Self::Test
                | Self::F64Finite
                | Self::F64SafeInteger
                | Self::LongTest
                | Self::DoubleTest
                | Self::Equiv
                | Self::PackedTest
                | Self::ObjectsTest
        ) {
            Type::Bool
        } else if matches!(self, Self::ParseLong | Self::ParseDecimalLong | Self::RangeCount | Self::PackedNew | Self::PackedStore | Self::PackedCopy | Self::VectorType | Self::VectorCount | Self::EvaluateForm | Self::NamespaceInterns | Self::DeclareBinding | Self::BindingGetterUnboundInit | Self::BindingGetterRootSet | Self::BindingGetterRootGet) {
            Type::Value
        } else {
            Type::Number
        }
    }
}
/// Original private nominal lowering operations. Arrays here are internal
/// construction storage, never source-language persistent collections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nominal {
    /// Immutable private tests; public predicate cells remain live.
    IsNumber,
    IsBigInt,
    IsRatio,
    IsDecimal,
    IsMathContext,
    DecimalNew,
    DecimalCoerce,
    DecimalContextNew,
    DecimalContextGetter,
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
    /// `hash` of a string (#409): Murmur3's `hashInt` of its Java
    /// `hashCode`, `h = 31h + unit` over its UTF-16 units in int32
    /// arithmetic, as ClojureScript's `(m3-hash-int (hash-string* s))`.
    StringHash,
    /// Element n of a PersistentVector, walked by the runtime, or undefined
    /// for the general path (#378).
    VectorNth,
    /// Internal precondition for virtual literal-vector storage.
    ScalarVectorGuard,
    /// Canonical MapEntry admission/registration (#351).
    ScalarMapEntryGuard,
    MapEntryType,
    /// `map-get(m, k)` (#442): a map's value for a key only its reference
    /// equals, nil when absent, or undefined.
    ArrayMapGet,
    /// `map-contains(m, k)` (#442): true or false, or undefined.
    MapContains,
    /// `map-get-or(m, k, not-found)` (#442): as map-get, not-found when absent.
    MapGetOr,
    /// `map-assoc(m, k, v)` (#443): a hash map with k's value replaced, or
    /// undefined.
    MapAssoc,
    /// `hash-map-types!(m, bitmap-node, array-node, set)` (#442).
    HashMapTypes,
    /// Canonical core chunk witnesses and guarded indexed read/append (#482).
    ChunkTypes,
    ChunkNth,
    ChunkAppend,
    ChunkArray,
    ChunkOffset,
    ChunkSeq,
    /// Owned transient-vector/root/edit witnesses and a guarded tail append.
    TransientVectorTypes,
    TransientVectorAppend,
    TransientMapTypes,
    TransientMapAssoc,
    TransientMapConj,
    /// A `^long` or `^double` parameter's value (#385): Clojure's checked
    /// longCast or doubleCast of the argument, kept as a raw i64 or f64.
    LongCast,
    /// Private addition after an owned loop proves its counters/offsets bounded.
    ChunkIndexAdd,
    /// Owned canonical + over a checked Object[] chunk, or undefined.
    ChunkLongSum,
    DoubleCast,
    /// Fresh Object boxing of a source primitive floating expression.
    BoxDoubleObject,
    /// Clojure num inline: retain nil/Number, otherwise throw an owned error.
    NumCheck,
    /// Core's `unchecked-long` (#448): a raw i64 as LongCast, through its own
    /// cast for anything but a long.
    UncheckedLongCast,
    /// A string, the first operand, followed by the digits of a long, the
    /// second (#388).
    StringAppendLong,
    /// `suss.bootstrap/keyword?` (#361): an object with the interned keywords'
    /// descriptor. Needs no Keyword class, so core can test before defining it.
    IsKeyword,
    IsString,
    IsBoolean,
    /// The runtime's undefined, a fast path's "not here" answer (#442).
    IsUndefined,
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
    /// Private compiled-core access to the real Var root's macro flag.
    BindingGetterMacro,
    BindingGetterMacroSet,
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
    Instance,
    SameNominalType,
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
    NativeObjectFactory,
    IsNativeObject,
    /// `suss.bootstrap/fixed-arity-fn?` (#466): a fn whose arities are all
    /// fixed, as its code struct's maximum arity says.
    FixedArityFn,
    /// Private core sequence callbacks and the native apply boundary (#466).
    ApplySequenceOps,
    ListFunction,
    ApplyCallee,
    ApplySpread,
    ApplyToSeq,
    ApplyFixed,
    IsTypeConstructor,
    ValueConstructor,
    NumericClass(u8),
    /// Reject a numeric Class callee before evaluating its call arguments.
    CheckNumericCallee,
    /// Type value -> its name string, or nil (#304).
    TypeName,
    /// Future or stream -> its display text, or nil (#288).
    DisplayLeaf,
    SourceFunctionName,
    NativeObjectDefaultPrototype,
    /// Dynamically scoped JavaScript receiver for the original `this-as` form.
    CurrentThis,
    NativeObjectGet,
    NativeObjectSet,
    NativeObjectStrictSet,
    CoerceString,
    ObjectCoerceString,
    ConcatString,
    /// The concatenation of an object array's strings, in one allocation
    /// (#446): `str`'s variadic arity.
    JoinStrings,
    ValueAdd,
    StringIndexOf,
    StringSlice,
    StringFromUnit,
    LanguageError,
    IsLanguageError,
    ObjectSet,
    ObjectInvoke,
    Key(usize),
    Dispatcher,
    Set,
    Marker,
    Satisfies,
    NativeSatisfies,
}
impl Nominal {
    pub fn result(self) -> Type {
        match self {
            Self::CoerceString | Self::ObjectCoerceString | Self::ConcatString | Self::JoinStrings | Self::StringSlice | Self::StringFromUnit => Type::String,
            Self::StringIndexOf | Self::ChunkIndexAdd | Self::BoxDoubleObject => Type::Number,
            Self::BindingDefined | Self::BindingGetterMacro
            | Self::IsNumber
            | Self::IsRatio
            | Self::IsBigInt
            | Self::IsRatio
            | Self::IsBigInteger
            | Self::IsDecimal | Self::IsMathContext
            | Self::IsKeyword
            | Self::IsString
            | Self::IsBoolean
            | Self::IsUndefined
            | Self::Identical
            | Self::SameReference
            | Self::AllSmallIntegers
            | Self::IsObject
            | Self::IsDescriptor
            | Self::IsClosure
            | Self::IsNativeObject
            | Self::FixedArityFn
            | Self::IsTypeConstructor
            | Self::IsLanguageError
            | Self::Instance
            | Self::SameNominalType
            | Self::Satisfies
            | Self::NativeSatisfies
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
                Self::Array => true,
                Self::ApplySequenceOps => count == 10,
                Self::ListFunction => count == 5,
                Self::ApplyCallee => count == 1,
                Self::NumCheck => count == 2 && arguments[1] == Type::String,
                Self::DecimalNew => count == 2,
                Self::VarMetadataDefine { macro_flag, .. } => count == if macro_flag.is_some() { 2 } else { 3 },
                Self::DecimalCoerce => count == 1,
                Self::ApplySpread => count >= 2,
                Self::ApplyToSeq | Self::ApplyFixed => count == 2,
                Self::NativeObjectFactory | Self::NativeObjectDefaultPrototype => count == 0,
                Self::CurrentThis => count == 0,
                Self::NumericClass(kind) => count == 0 && usize::from(kind) < crate::runtime_abi::numeric_classes::NAMES.len(),
                Self::Identical | Self::SameReference | Self::ChunkIndexAdd => count == 2,
                Self::AllSmallIntegers => count >= 1,
                Self::NumberHash => count == 1,
                Self::DecimalContextNew => count == 2,
                Self::DecimalContextGetter => count == 1,
                Self::IsObject | Self::IsDescriptor | Self::ScalarVectorGuard
            | Self::ScalarMapEntryGuard | Self::MapEntryType => count == 1,
                Self::IsLongValue | Self::StringHash | Self::LongCast | Self::DoubleCast | Self::BoxDoubleObject | Self::UncheckedLongCast => count == 1,
                Self::PackedGet(_) | Self::VectorNth | Self::ArrayMapGet | Self::MapContains => count == 2,
                Self::ObjectArrayCopy(_) => count == 5,
                Self::HashMapTypes => count == 4,
                Self::TransientMapTypes => count == 5,
                Self::TransientMapAssoc => count == 3,
                Self::TransientMapConj => count == 2,
                Self::ChunkTypes | Self::TransientVectorTypes => count == 3,
                Self::ChunkNth | Self::ChunkAppend | Self::TransientVectorAppend => count == 2,
                Self::ChunkLongSum => count == 6,
                Self::ChunkArray | Self::ChunkOffset | Self::ChunkSeq => count == 1,
                Self::MapGetOr | Self::MapAssoc => count == 3,
                Self::PackedSet(_) => count == 3,
                Self::StringAppendLong => count == 2,
                Self::IsNumber | Self::IsRatio | Self::IsDecimal | Self::IsMathContext | Self::IsBigInt | Self::IsBigInteger | Self::IsKeyword | Self::IsString | Self::IsBoolean | Self::IsUndefined | Self::LanguageError | Self::IsLanguageError | Self::IsClosure | Self::IsNativeObject | Self::FixedArityFn | Self::IsTypeConstructor | Self::ValueConstructor | Self::CheckNumericCallee | Self::TypeName | Self::DisplayLeaf | Self::SourceFunctionName => count == 1,
                Self::BindingDefined | Self::BindingGetter | Self::BindingGetterMacro | Self::BindingSnapshot | Self::CoerceString | Self::ObjectCoerceString | Self::ObjectDescriptor | Self::StringFromUnit | Self::JoinStrings => count == 1,
                Self::BindingRootSet | Self::BindingRootDefine | Self::BindingGetterMacroSet | Self::ConcatString | Self::ValueAdd | Self::StringIndexOf => count == 2,
                Self::StringSlice => count == 3,
                Self::BindCallable | Self::MethodGet | Self::NativeMethodGet | Self::CallableKeyRegister => count == 2,
                Self::DirectLinkDefine(_) | Self::DirectLinkSet(_) | Self::KeywordIntern | Self::KeywordCacheSet(_) => count == 1,
                Self::DirectLinkRead(_) | Self::KeywordCacheGet(_) | Self::KeywordCacheEmpty(_) => count == 0,
                Self::NativeObjectGet => count == 2,
                Self::NativeObjectSet | Self::NativeObjectStrictSet => count == 3,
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
                Self::Construct => count >= 1,
                Self::Instance | Self::SameNominalType | Self::Satisfies | Self::NativeSatisfies | Self::Marker => {
                    count == 2
                }
                Self::Set => count == 3,
                Self::Field(index) | Self::Key(index) => count == 1 && index <= i32::MAX as usize,
                Self::FieldSet(index) => count == 2 && index <= i32::MAX as usize,
                Self::Class | Self::Protocol | Self::Dispatcher | Self::BuiltinClassGuard | Self::BuiltinConstructGuard => count == 1,
            }
    }
}
