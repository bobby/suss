//! Private bootstrap calls that pass boxed arguments directly to the runtime.
//! A boolean returns raw i32. All other results are boxed. Operations requiring
//! extra operands, inline instructions or guards keep their custom lowering.
use super::{VALUE, ValType};
use crate::portable::hir::{Nominal, Type};

macro_rules! leaves {
    ($($(#[$doc:meta])* $op:ident: $source:literal => $export:literal ($arity:literal) -> $ty:ident, $safe:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Leaf { $($(#[$doc])* $op,)* }

        impl Leaf {
            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($source => Some(Self::$op),)*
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
    NativeObjectFactory: "object-factory" => "native-object-factory-function" (0) -> Value, false;
    IsNativeObject: "native-object?" => "native-object?" (1) -> Bool, true;
    /// `suss.bootstrap/fixed-arity-fn?` (#466): a fn whose arities are all
    /// fixed, as its code struct's maximum arity says.
    FixedArityFn: "fixed-arity-fn?" => "fn-fixed-arity?" (1) -> Bool, false;
    /// Private core sequence callbacks and the native apply boundary (#466).
    ApplySequenceOps: "apply-sequence-ops!" => "apply-sequence-ops" (10) -> Value, false;
    ListFunction: "list-function" => "list-function" (5) -> Value, false;
    ApplyCallee: "apply-callee" => "apply-callee" (1) -> Value, false;
    ApplyToSeq: "apply-to-seq" => "apply-to-seq" (2) -> Value, false;
    ApplyFixed: "apply-fixed" => "apply-fixed" (2) -> Value, false;
    IsTypeConstructor: "type-constructor?" => "class-value-is" (1) -> Bool, true;
    ValueConstructor: "value-constructor" => "value-constructor" (1) -> Value, false;
    /// Type value -> its name string, or nil (#304).
    TypeName: "type-name" => "class-value-name" (1) -> Value, false;
    /// Future or stream -> its display text, or nil (#288).
    DisplayLeaf: "display-leaf" => "value-display-text" (1) -> Value, false;
    SourceFunctionName: "function-name" => "closure-source-name" (1) -> Value, false;
    NativeObjectDefaultPrototype: "object-default-prototype" => "native-object-default-prototype" (0) -> Value, false;
    NativeObjectGet: "object-get" => "native-object-property-get" (2) -> Value, false;
    NativeObjectSet: "object-set" => "native-object-property-set" (3) -> Value, false;
    NativeObjectStrictSet: "object-set-strict" => "native-object-property-set-strict" (3) -> Value, false;
}

impl Leaf {
    pub(super) fn check(self, params: &[ValType], results: &[ValType]) {
        assert_eq!(params.len(), self.arity(), "{}", self.export());
        assert!(params.iter().all(|param| *param == VALUE), "{}", self.export());
        let result = if self.result() == Type::Bool { ValType::I32 } else { VALUE };
        assert_eq!(results, [result], "{}", self.export());
    }
}
