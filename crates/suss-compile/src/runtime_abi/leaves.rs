//! Private bootstrap calls that pass boxed arguments directly to the runtime.
//! A boolean returns raw i32. All other results are boxed. Operations requiring
//! extra operands, inline instructions or guards keep their custom lowering.
use super::{VALUE, ValType};
use crate::portable::hir::{Nominal, Type};

macro_rules! leaves {
    ($($(#[$doc:meta])* $op:ident: $($source:literal)? => $export:literal ($arity:literal) -> $ty:ident, $safe:literal $(boxed $boxed:literal)?;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Leaf { $($(#[$doc])* $op,)* }

        impl Leaf {
            #[cfg(test)]
            const ALL: &'static [Self] = &[$(Self::$op,)*];
            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($($source => Some(Self::$op),)?)*
                    _ => None,
                }
            }
            pub(crate) fn export(self) -> &'static str {
                match self { $(Self::$op => $export,)* }
            }
            pub(crate) fn arity(self) -> usize {
                match self { $(Self::$op => $arity,)* }
            }
            pub(crate) fn result(self) -> Type {
                match self { $(Self::$op => Type::$ty,)* }
            }
            pub(crate) fn loop_safe(self) -> bool {
                match self { $(Self::$op => $safe,)* }
            }
            pub(crate) fn box_arguments(self) -> bool {
                match self { $($(Self::$op => $boxed,)?)*
                    _ => false,
                }
            }
            pub(super) fn from_export(name: &str) -> Option<Self> {
                match name {
                    $($export => Some(Self::$op),)*
                    _ => None,
                }
            }
        }

        // Keep existing HIR constructors available to the analyzer and embedders.
        #[allow(non_upper_case_globals)]
        impl Nominal {
            $(pub const $op: Self = Self::Leaf(Leaf::$op);)*
        }
    }
}

leaves! {
    SchedulerWake: => "async-source-wake" (0) -> Value, false;
    SchedulerSave: "dynamic-save" => "dynamic-save" (0) -> Value, false;
    SchedulerSwitch: "dynamic-switch" => "dynamic-switch" (1) -> Value, false;
    DynamicCopy: "dynamic-copy" => "dynamic-copy" (2) -> Value, false;
    SchedulerArray: => "object-array-new" (1) -> Value, false;
    SchedulerStorage: => "array-storage" (1) -> Value, false;
    SchedulerAppend: => "async-array-append" (2) -> Value, false;
    /// `hash` of a string (#409): Murmur3's `hashInt` of its Java
    /// `hashCode`, `h = 31h + unit` over its UTF-16 units in int32
    /// arithmetic, as ClojureScript's `(m3-hash-int (hash-string* s))`.
    StringHash: "string-hash" => "string-hash" (1) -> Value, true;
    /// Element n of a PersistentVector, walked by the runtime, or undefined
    /// for the general path (#378).
    VectorNth: "vector-nth" => "vector-nth" (2) -> Value, true;
    /// `hash-map-types!(m, bitmap-node, array-node, set)` (#442).
    HashMapTypes: "hash-map-types!" => "hash-map-type-register" (4) -> Value, false;
    SameNominalType: "same-nominal-type?" => "object-same-descriptor" (2) -> Bool, true;
    MapEntryType: "map-entry-type!" => "map-entry-type-register" (1) -> Value, false;
    DecimalNew: "decimal-from-integer" => "decimal-from-integer" (2) -> Value, true;
    DecimalCoerce: "as-decimal" => "decimal-coerce" (1) -> Value, false;
    /// `suss.bootstrap/keyword?` (#361): an object with the interned keywords'
    /// descriptor. Needs no Keyword class, so core can test before defining it.
    IsKeyword: "keyword?" => "keyword-test" (1) -> Bool, true;
    /// A string, the first operand, followed by the digits of a long, the
    /// second (#388).
    StringAppendLong: => "string-append-long" (2) -> Value, true;
    /// `map-assoc(m, k, v)` (#443): a hash map with k's value replaced, or
    /// undefined.
    MapAssoc: => "map-assoc" (3) -> Value, true;
    /// Canonical core chunk witnesses and guarded indexed read/append (#482).
    ChunkTypes: "chunk-types!" => "chunk-types-register" (3) -> Value, false boxed true;
    /// Owned canonical + over a checked Object[] chunk, or undefined.
    ChunkLongSum: "chunk-long-sum" => "chunk-long-sum" (6) -> Value, false boxed true;
    /// Owned transient-vector/root/edit witnesses and a guarded tail append.
    TransientVectorTypes: "transient-vector-types!" => "transient-vector-types-register" (3) -> Value, false boxed true;
    TransientVectorAppend: "transient-vector-append" => "transient-vector-append" (2) -> Value, false boxed true;
    TransientMapTypes: "transient-map-types!" => "transient-map-types-register" (5) -> Value, false boxed true;
    TransientMapAssoc: "transient-map-assoc" => "transient-map-assoc" (3) -> Value, false boxed true;
    TransientMapConj: "transient-map-conj" => "transient-map-conj" (2) -> Value, false boxed true;
    ChunkNth: "chunk-nth" => "chunk-nth" (2) -> Value, false boxed true;
    ChunkArray: "chunk-array" => "chunk-array" (1) -> Value, false boxed true;
    ChunkOffset: "chunk-offset" => "chunk-offset" (1) -> Value, false boxed true;
    ChunkSeq: "chunk-seq" => "chunk-seq" (1) -> Value, false boxed true;
    ChunkAppend: "chunk-append" => "chunk-buffer-append" (2) -> Value, false boxed true;
    /// Private compiled-core access to the real Var root's macro flag.
    BindingGetterMacro: "binding-getter-macro?" => "binding-getter-macro?" (1) -> Bool, false;
    BindingGetterMacroSet: "binding-getter-macro-set!" => "binding-getter-macro-set!" (2) -> Value, false;
    DecimalContextNew: "math-context-new" => "decimal-context-new" (2) -> Value, false;
    DecimalContextGetter: "decimal-context-getter-install" => "decimal-context-getter-install" (1) -> Value, false;
    CoerceString: "coerce-string" => "coerce-string" (1) -> String, false;
    ObjectCoerceString: "object-coerce-string" => "object-coerce-string" (1) -> String, false;
    ConcatString: "concat-string" => "string-concat" (2) -> String, true;
    /// The concatenation of an object array's strings, in one allocation
    /// (#446): `str`'s variadic arity.
    JoinStrings: "join-strings" => "string-join" (1) -> String, true;
    ValueAdd: "value-add" => "value-add" (2) -> Value, false;
    StringIndexOf: "string-index-of" => "string-index-of" (2) -> Number, true;
    StringSlice: "string-slice" => "string-slice" (3) -> String, true;
    StringFromUnit: "string-from-unit" => "string-from-unit" (1) -> String, true;
    LanguageError: "error" => "language-error-new" (1) -> Value, true;
    IsLanguageError: "error?" => "language-error-is" (1) -> Bool, true;
    /// `suss.bootstrap/fixed-arity-fn?` (#466): a fn whose arities are all
    /// fixed, as its code struct's maximum arity says.
    FixedArityFn: "fixed-arity-fn?" => "fn-fixed-arity?" (1) -> Bool, false;
    /// Private core sequence callbacks and the native apply boundary (#466).
    ApplySequenceOps: "apply-sequence-ops!" => "apply-sequence-ops" (10) -> Value, false;
    ListFunction: "list-function" => "list-function" (5) -> Value, false;
    ApplyCallee: "apply-callee" => "apply-callee" (1) -> Value, false;
    ApplyToSeq: "apply-to-seq" => "apply-to-seq" (2) -> Value, false;
    ApplyFixed: "apply-fixed" => "apply-fixed" (2) -> Value, false;
    ExceptionInfoInstall: => "exception-info-install" (1) -> Value, false;
    MissingMethodInstall: "missing-method-install" => "missing-method-install" (1) -> Value, false;
    IsTypeConstructor: "type-constructor?" => "class-value-is" (1) -> Bool, true;
    ValueConstructor: "value-constructor" => "value-constructor" (1) -> Value, false;
    /// Type value -> its name string, or nil (#304).
    TypeName: "type-name" => "class-value-name" (1) -> Value, false;
    /// Future or stream -> its display text, or nil (#288).
    SourceFunctionName: "function-name" => "closure-source-name" (1) -> Value, false;
}

impl Leaf {
    pub(super) fn check(self, params: &[ValType], results: &[ValType]) {
        assert_eq!(params.len(), self.arity(), "{}", self.export());
        assert!(params.iter().all(|param| *param == VALUE), "{}", self.export());
        let result = if self.result() == Type::Bool { ValType::I32 } else { VALUE };
        assert_eq!(results, [result], "{}", self.export());
    }
}

// Scalar operations have custom lowering for unboxed operands, casts and
// variadic folds. A source name is present only for a direct bootstrap call.
// Public bit macros and restricted long operations have their own resolution.
macro_rules! scalars {
    ($($(#[$doc:meta])* $op:ident $($source:literal)? => $export:literal ($arity:literal) -> $ty:ident
        $(raw $raw:literal)? $(fold $fold:literal)? $(effects $effects:literal)?;)*) => {
        /// Checked scalar primitives, including source-selected overloads.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Bitwise { $($(#[$doc])* $op,)* }

        impl Bitwise {
            pub(crate) fn bootstrap(name: &str) -> Option<Self> {
                match name {
                    $($($source => Some(Self::$op),)?)*
                    _ => None,
                }
            }
            pub(crate) fn export(self) -> &'static str {
                match self { $(Self::$op => $export,)* }
            }
            pub(crate) fn raw_export(self) -> Option<&'static str> {
                match self {
                    $($(Self::$op => Some($raw),)?)*
                    _ => None,
                }
            }
            pub(crate) fn arity(self) -> usize {
                match self { $(Self::$op => $arity,)* }
            }
            pub(crate) fn result(self) -> Type {
                match self { $(Self::$op => Type::$ty,)* }
            }
            pub(crate) fn variadic(self) -> bool {
                match self { $($(Self::$op => $fold,)?)*
                    _ => false,
                }
            }
            pub(crate) fn loop_safe(self) -> bool {
                match self { $($(Self::$op => !$effects,)?)*
                    _ => true,
                }
            }
            const ALL: &'static [Self] = &[$(Self::$op,)*];
        }
    }
}

scalars! {
    Int => "primitive-int" (1) -> Number;
    /// Source-selected primitive overloads; all three retain source int kind.
    IntPrimitive => "number-cast-int" (1) -> Number;
    IntFloat => "number-cast-int-float" (1) -> Number;
    And => "primitive-bit-and" (2) -> Number raw "primitive-bit-and-raw" fold true;
    Or => "primitive-bit-or" (2) -> Number raw "primitive-bit-or-raw" fold true;
    Xor => "primitive-bit-xor" (2) -> Number raw "primitive-bit-xor-raw" fold true;
    AndNot => "primitive-bit-and-not" (2) -> Number raw "primitive-bit-and-not-raw" fold true;
    Not => "primitive-bit-not" (1) -> Number raw "primitive-bit-not-raw";
    Clear => "primitive-bit-clear" (2) -> Number raw "primitive-bit-clear-raw";
    Flip => "primitive-bit-flip" (2) -> Number raw "primitive-bit-flip-raw";
    Set => "primitive-bit-set" (2) -> Number raw "primitive-bit-set-raw";
    Test => "primitive-bit-test" (2) -> Bool raw "primitive-bit-test-raw";
    Left => "primitive-bit-shift-left" (2) -> Number raw "primitive-bit-shift-left-raw";
    Right => "primitive-bit-shift-right" (2) -> Number raw "primitive-bit-shift-right-raw";
    Unsigned => "primitive-unsigned-bit-shift-right" (2) -> Number raw "primitive-unsigned-bit-shift-right-raw";
    /// Shipped core's private 32-bit operations, as ClojureScript's, which
    /// its hashing and collection tries depend on (#336).
    Int32 => "int32-int" (1) -> Number raw "int32-int-raw";
    Int32And => "int32-bit-and" (2) -> Number raw "int32-bit-and-raw" fold true;
    Int32Or => "int32-bit-or" (2) -> Number raw "int32-bit-or-raw" fold true;
    Int32Xor => "int32-bit-xor" (2) -> Number raw "int32-bit-xor-raw" fold true;
    Int32Left => "int32-bit-shift-left" (2) -> Number raw "int32-bit-shift-left-raw";
    Int32Right => "int32-bit-shift-right" (2) -> Number raw "int32-bit-shift-right-raw";
    Int32Unsigned => "int32-unsigned-bit-shift-right" (2) -> Number raw "int32-unsigned-bit-shift-right-raw";
    Imul => "int32-imul" (2) -> Number raw "int32-imul-raw";
    /// Private Clojure numeric casts: the operand and a `CASTS` index (#336).
    Cast "cast" => "number-cast" (2) -> Number;
    /// Private Java Number.intValue conversion for Clojure comparators.
    IntValue "int-value" => "number-int-value" (1) -> Number;
    /// Private scalar binary64 storage adapters; never public bitwise macros.
    F64Coerce "f64-coerce" => "primitive-f64-coerce" (1) -> Number;
    F64Bits "f64-bits" => "primitive-f64-bits" (1) -> Number;
    F64FromBits "f64-from-bits" => "primitive-f64-from-bits" (1) -> Number;
    F64Word0 "f64-word0" => "primitive-f64-word0" (1) -> Number;
    F64Word4 "f64-word4" => "primitive-f64-word4" (1) -> Number;
    F64Floor "f64-floor" => "primitive-f64-floor" (1) -> Number;
    F64Ceil "f64-ceil" => "primitive-f64-ceil" (1) -> Number;
    F64Sqrt "f64-sqrt" => "primitive-f64-sqrt" (1) -> Number;
    F64Nearest "f64-nearest" => "primitive-f64-nearest" (1) -> Number;
    F64CopySign "f64-copy-sign" => "primitive-f64-copy-sign" (2) -> Number;
    F64Finite "f64-finite" => "primitive-f64-finite" (1) -> Bool;
    F64SafeInteger "f64-safe-integer" => "primitive-f64-safe-integer" (1) -> Bool;
    F64TimeClip "f64-time-clip" => "primitive-f64-time-clip" (1) -> Number;
    /// Execution-time entropy; never a compiler constant or a pure operation.
    RandomDouble "random-double" => "random-double" (0) -> Number effects true;
    EvaluateForm "evaluate-form" => "evaluate-form" (1) -> Value effects true;
    NamespaceVar "namespace-var" => "namespace-var" (2) -> Value effects true;
    NamespaceInterns "namespace-interns" => "namespace-interns" (1) -> Value effects true;
    BindingEligible => "binding-eligible" (1) -> Bool effects true;
    EnableBinding => "binding-enable" (1) -> Value effects true;
    DisableBinding => "binding-disable" (1) -> Value effects true;
    DeclareBinding => "binding-declare" (1) -> Value effects true;
    HashUnencodedChars "hash-unencoded-chars" => "hash-unencoded-chars" (1) -> Number effects true;
    BindingGetterEligible "binding-getter-eligible?" => "binding-getter-eligible?" (1) -> Bool effects true;
    BindingGetterUnboundInit "binding-getter-unbound-init!" => "binding-getter-unbound-init!" (2) -> Value effects true;
    BindingGetterRootSet "binding-getter-root-set!" => "binding-getter-root-set!" (3) -> Value effects true;
    BindingScopeInvoke "binding-scope-invoke" => "binding-scope-invoke" (2) -> Value effects true;
    BindingRootsInvoke "binding-roots-invoke" => "binding-roots-invoke" (2) -> Value effects true;
    BindingParent "binding-parent" => "binding-parent" (1) -> Value effects true;
    BindingMarkers "binding-markers" => "binding-markers" (1) -> Value effects true;
    KeywordFind "keyword-find" => "keyword-find" (2) -> Value effects true;
    BindingGetterRootGet "binding-getter-root-get" => "binding-getter-root-get" (1) -> Value effects true;
    SafeIntegerRemainder "safe-integer-remainder" => "primitive-safe-integer-remainder" (2) -> Number;
    F64Remainder "f64-remainder" => "primitive-f64-remainder" (2) -> Number;
    IdentityUid "identity-uid" => "identity-uid" (1) -> Number;
    /// Private exact numeric operations behind core's `quot`, `rem`, `abs`,
    /// `unchecked-*`, `integer?` and `double?` (#335).
    Quot "quot" => "number-quot" (2) -> Number;
    Rem "rem" => "number-rem" (2) -> Number;
    Abs "abs" => "number-abs" (1) -> Number;
    UncheckedAdd "unchecked-add" => "number-unchecked-add" (2) -> Number;
    UncheckedSubtract "unchecked-subtract" => "number-unchecked-subtract" (2) -> Number;
    UncheckedSubtractPrimitive => "number-unchecked-subtract-primitive" (2) -> Number;
    UncheckedMultiply "unchecked-multiply" => "number-unchecked-multiply" (2) -> Number;
    UncheckedNegate "unchecked-negate" => "number-unchecked-negate" (1) -> Number;
    PromoteAdd "promote-add" => "number-promote-add" (2) -> Number;
    PromoteSubtract "promote-subtract" => "number-promote-subtract" (2) -> Number;
    PromoteSubtractPrimitive => "number-promote-subtract-primitive" (2) -> Number;
    PromoteMultiply "promote-multiply" => "number-promote-multiply" (2) -> Number;
    PromoteNegate "promote-negate" => "number-promote-negate" (1) -> Number;
    MakeRatio "ratio" => "ratio-new" (2) -> Number;
    RatioNumerator "ratio-numerator" => "ratio-numerator" (1) -> Number;
    RatioDenominator "ratio-denominator" => "ratio-denominator" (1) -> Number;
    RatioInteger "ratio-integer" => "ratio-integer" (1) -> Number;
    ToBigInt "as-bigint" => "integer-bigint" (1) -> Number;
    ToBigInteger "as-biginteger" => "integer-biginteger" (1) -> Number;
    /// Source max/min distinguish primitive double/double Math operations,
    /// primitive long/long results, and Object-returning overloads (#337).
    Max "max" => "number-max" (2) -> Number;
    LongMax => "number-max" (2) -> Number;
    Min "min" => "number-min" (2) -> Number;
    LongMin => "number-min" (2) -> Number;
    DoubleMax => "number-double-max" (2) -> Number;
    DoubleMin => "number-double-min" (2) -> Number;
    LongTest "long?" => "number-long?" (1) -> Bool;
    DoubleTest "double?" => "number-double?" (1) -> Bool;
    /// Private Java `(long)` narrowing of a number, for counts computed with
    /// doubles, as in `drop`'s `Math/ceil`.
    ToLong "to-long" => "number-to-long" (1) -> Number;
    /// Private exact count of an integer range, without overflow.
    RangeCount "range-count" => "number-range-count" (3) -> Value;
    /// Private exact integer parsing for core's reader.
    ParseLong "parse-long" => "number-parse-long" (4) -> Value;
    /// Private exact Clojure decimal-string parsing for public core parse-long.
    ParseDecimalLong "parse-decimal-long" => "number-parse-decimal-long" (1) -> Value;
    /// Private Clojure `hasheq` of a number, for core's `hash` (#336).
    HashNumber "hash-number" => "number-hash" (1) -> Number;
    /// Private Java hashCode for case dispatch; deliberately distinct from hasheq.
    CaseNumberHash "case-number-hash" => "case-number-hash" (1) -> Number;
    /// Private Clojure `=` of scalars: numbers equal only within a category
    /// (#336).
    Equiv "equiv" => "number-equiv" (2) -> Bool;
    /// Private packed primitive arrays for core's constructors: a new zeroed
    /// array of an element kind and length, and an unchecked element store
    /// (#336).
    PackedNew "packed-array" => "packed-array-new" (2) -> Value;
    PackedStore "packed-store" => "packed-array-store" (3) -> Value;
    PackedTest "packed-array?" => "packed-array-test" (1) -> Bool;
    /// Whether a value is an object array (#378).
    ObjectsTest "object-array?" => "object-array-test" (1) -> Bool;
    /// Register PersistentVector's type, by its empty vector (#378).
    VectorType "vector-type!" => "vector-type-register" (1) -> Value;
    ArrayMapType "array-map-type!" => "array-map-type-register" (1) -> Number;
    /// A PersistentVector's count, or undefined for anything else (#378).
    VectorCount "vector-count" => "vector-count" (1) -> Value;
    /// Copy a range between packed arrays of one element kind (#350).
    PackedCopy "packed-copy" => "packed-array-copy" (5) -> Value;
    /// The set bits of a value's int32, as core's `bit-count` (#443).
    BitCount "bit-count" => "int32-bit-count" (1) -> Number raw "int32-bit-count-raw";
}

pub(super) fn check(name: &str, params: &[ValType], results: &[ValType]) {
    if let Some(leaf) = Leaf::from_export(name) {
        leaf.check(params, results);
    } else if let Some(op) = Bitwise::ALL.iter().find(|op| op.export() == name) {
        assert_eq!(params.len(), op.arity(), "{name}");
        assert!(params.iter().all(|param| *param == VALUE), "{name}");
        assert_eq!(results, [VALUE], "{name}");
    } else if let Some(op) = Bitwise::ALL.iter().find(|op| op.raw_export() == Some(name)) {
        assert_eq!(params, vec![VALUE; op.arity()], "{name}");
        let raw = if op.result() == Type::Bool { ValType::I32 } else { ValType::I64 };
        assert_eq!(results, [raw], "{name}");
    }
}

#[cfg(test)]
mod tests;
