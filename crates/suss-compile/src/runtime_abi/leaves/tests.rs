//! Every emitted export needs a caller classification. Host-only exports
//! support native sessions and macro transport. Glue includes low-level
//! helpers, shared types' entry points, globals and component adapters.
use super::*;
use std::collections::BTreeSet;

const HOST_ONLY: &str = "
bigint-limbs-new binding-delay-error binding-getter-cell binding-new binding-read-unforced
binding-unbound closure-value-test coerce-number decimal-context decimal-context-test dynamic-frame
dynamic-namespace-input-owner evaluation-direct-literal-test evaluation-source-install
fixed-named-property-get long-box long-unbox native-identity-capability native-identity-install
native-object-default-new native-value-install native-value-operation numeric-scratch-memory
numeric-stack-pointer object-array-elements object-method-key packed-array-clone packed-array-get
packed-array-set protocol-method-get source-constructor-new
";

const GLUE_ONLY: &str = "
apply apply-arguments apply-bounded-length apply-cons apply-count apply-first apply-fixed-arguments
apply-fold apply-ifn? apply-join apply-list-arguments apply-next apply-nth apply-object apply-seq
args-new arithmetic-add arithmetic-divide arithmetic-multiply arithmetic-subtract arity-error
arity-error-0 arity-error-1 arity-error-2 arity-error-3 arity-error-4 arity-error-5 arity-error-6
arity-error-7 arity-error-8 arity-throw array-clone array-clone-function array-constructor
array-function array-get array-get-function array-get-indices array-length-args
array-length-function array-make-function array-predicate-function array-set array-set-function
array-set-indices array-storage async-array-append async-snapshot-check async-wake-install
async-wake-notify bigint-abs bigint-add bigint-compare bigint-divrem bigint-double bigint-fits-long
bigint-fits-u64 bigint-from-long bigint-from-u64 bigint-gcd bigint-hash bigint-low-long
bigint-magnitude-compare bigint-multiply bigint-multiply-gc bigint-multiply-helper bigint-negate
bigint-new bigint-quot bigint-rem bigint-string bigint-subtract bigint-test bigint-word-hash
binding-bound binding-defined binding-force binding-get binding-get-unforced binding-getter
binding-import-initialization binding-read binding-restore-in binding-root-define binding-root-set
binding-set binding-set-in binding-snapshot bitwise-current-reducer bitwise-long-operand
boolean-constructor builtin-construct-guard builtin-extension-guard builtin-internal-get-guard
builtin-internal-set-guard call-0 call-1 call-2 call-3 call-4 call-5 call-6 call-7 call-8
call-entry-0 call-entry-1 call-entry-2 call-entry-3 call-entry-4 call-entry-5 call-entry-6
call-entry-7 call-entry-8 call-fallback-0 call-fallback-1 call-fallback-2 call-fallback-3
call-fallback-4 call-fallback-5 call-fallback-6 call-fallback-7 call-fallback-8 call-spread
callable-bind callable-key-register callable-property-get checked-add checked-divide
checked-divide-primitive checked-identity-add checked-identity-multiply checked-multiply
checked-negate checked-subtract checked-subtract-primitive class-value-new closure-apply-method
closure-call-method closure-environment closure-internal-property-get closure-internal-property-set
closure-invoke-with-this closure-named-get closure-new closure-property-fields closure-property-get
closure-property-lookup closure-property-set closure-source-name-initialize coerce-int32
coercion-primitive? comparison-case-equal comparison-greater comparison-greater-equal
comparison-greater-equal-function comparison-greater-function comparison-less comparison-less-equal
comparison-less-equal-function comparison-less-function comparison-number-equal
comparison-number-greater comparison-number-greater-equal comparison-number-less
comparison-number-less-equal comparison-number-negative comparison-number-positive
comparison-number-zero comparison-strict-equal comparison-strict-equal-function construct-site-admit
constructor-descriptor constructor-new current-this decimal-abs decimal-add decimal-add-rounded
decimal-case-equal decimal-compare decimal-compare-values decimal-context-digit decimal-context-impl
decimal-context-parse decimal-context-string decimal-divide decimal-divide-core decimal-double
decimal-double-impl decimal-exact-multiply decimal-exact-subtract decimal-float decimal-from-number
decimal-hash decimal-integer-precision decimal-literal decimal-low-long decimal-multiply
decimal-negate decimal-new decimal-power-ten decimal-quot decimal-quot-core decimal-rem
decimal-round decimal-rounded-quotient decimal-string decimal-subtract decimal-test
descriptor-js-boolean descriptor-method-get descriptor-new descriptor-new-core
descriptor-new-core-closed descriptor-new-core-constructible descriptor-new-core-statics
descriptor-same-value double-string double-test dynamic-cell-check dynamic-entries-roots
dynamic-find dynamic-fork dynamic-frame-check dynamic-invoke dynamic-pop dynamic-push
error-constructor error-to-string-method false fixed-named-property-set float-string fraction-add
fraction-compare fraction-denominator fraction-divide fraction-multiply fraction-numerator
fraction-quot fraction-rem fraction-subtract hash-scalar-number-value identical-value
ifn-apply-method ifn-call-method ifn-live-dispatcher-new instance-site-test integer-bigint-base
integer-compare integer-float integer-test invoke invoke-arithmetic-add invoke-arithmetic-divide
invoke-arithmetic-multiply invoke-arithmetic-subtract js-delete-function js-method-invoke
keyword-intern language-error-canonical? language-exception list-captured list-owner-env
long-box-f64 long-box-i32 long-box-u32 long-string long-test map-assoc-node map-lookup
named-field-slot named-property-get named-property-set named-site-get named-site-set nan-value
native-identical-test native-local-field-set native-object-chain-get native-object-check-chain
native-object-descriptor-check native-object-fields native-object-legacy-define
native-object-legacy-lookup native-object-new native-object-own-define native-object-own-descriptor
native-object-own-get native-object-own-set native-object-own-slot native-object-own-store
native-object-property-descriptor native-object-property-get-with-receiver
native-object-proto-accessor native-object-proto-write native-object-prototype
native-object-prototype-set native-object-prototype-step native-object-table
native-prototype-carrier-valid native-satisfies-function native-value-kind
native-var-metadata-define nil nominal-source-constructor-new nominal-source-constructor-plan
nominal-source-object-new not-callable-descriptor number-add number-box number-cast-byte
number-cast-byte-object number-cast-byte-object-raw number-cast-byte-raw number-cast-char-float
number-cast-char-float-raw number-cast-char-object number-cast-char-object-raw
number-cast-char-primitive number-cast-char-primitive-raw number-cast-double number-cast-double-raw
number-cast-float number-cast-float-long number-cast-float-long-raw number-cast-float-raw
number-cast-int-float-raw number-cast-int-object number-cast-int-object-raw number-cast-int-raw
number-cast-long number-cast-long-raw number-cast-short number-cast-short-object
number-cast-short-object-raw number-cast-short-raw number-cast-unchecked-byte
number-cast-unchecked-byte-raw number-cast-unchecked-float number-cast-unchecked-float-raw
number-cast-unchecked-int number-cast-unchecked-int-raw number-cast-unchecked-long
number-cast-unchecked-long-raw number-cast-unchecked-short number-cast-unchecked-short-raw
number-constructor number-divide number-multiply number-negate number-subtract
number-subtract-primitive number-test number-unbox numeric-class-index numeric-class-instance
numeric-class-value numeric-reserve numeric-value-class object-array-copy object-array-copy-backward
object-array-copy-forward object-array-dimension object-array-make object-array-make-args
object-coerce-number object-constructor object-descriptor object-field-get object-field-set
object-instance object-method-call-0 object-method-call-1 object-method-call-2 object-method-call-3
object-method-call-4 object-method-call-5 object-method-call-6 object-method-call-7
object-method-invoke object-method-invoke-0 object-method-invoke-1 object-method-invoke-2
object-method-invoke-3 object-method-invoke-4 object-method-invoke-5 object-method-invoke-6
object-method-invoke-7 object-method-invoke-dispatch object-method-set object-method-site-0
object-method-site-1 object-method-site-2 object-method-site-3 object-method-site-4
object-method-site-5 object-method-site-6 object-method-site-7 object-new object-static-initialize
object-static-initialize-implementation object-to-primitive owned-constructor-prototype
owned-constructor-prototype-implementation owned-descriptor-prototype
owned-descriptor-prototype-implementation owned-error-ancestry owned-error-ancestry-implementation
owned-error-backing owned-instance-property-get owned-instance-property-get-implementation
owned-prototype-instance owned-prototype-instance-implementation owned-type-error
owned-type-error-implementation packed-array-get-2 packed-array-length packed-array-set-3
packed-array-type-byte packed-array-type-double packed-array-type-float packed-array-type-int
packed-array-type-long packed-array-type-object packed-array-type-short packed-array?
predicate-false predicate-function predicate-identical predicate-nil predicate-number
predicate-string predicate-true predicate-undefined primitive-bit-and-function
primitive-bit-and-not-function primitive-bit-clear-function primitive-bit-flip-function
primitive-bit-not-function primitive-bit-or-function primitive-bit-set-function
primitive-bit-shift-left-function primitive-bit-shift-right-function primitive-bit-test-function
primitive-bit-xor-function primitive-int-function primitive-unsigned-bit-shift-right-function
property-field-name-supported property-find property-key property-key-equal property-native-name
protocol-class-method-get protocol-dispatcher-new protocol-epoch protocol-key
protocol-live-dispatcher-new protocol-marker-satisfies protocol-marker-set protocol-method-set
protocol-native-base-kind protocol-native-invoke protocol-native-kind protocol-native-marker-set
protocol-native-method protocol-native-method-set protocol-native-property-truthy
protocol-native-satisfies protocol-satisfies protocol-value-descriptor protocol-value-new
random-double-raw random-source-install range-error-constructor range-error? ratio-abs ratio-double
ratio-double-implementation ratio-hash ratio-literal ratio-negate ratio-string ratio-test
root-redefs-frame? root-redefs-invoke root-redefs-push scalar-map-entry-guard scalar-vector-guard
sentinel-false sentinel-true sentinel-undefined source-construct-from-plan source-constructor-plan
string-char-at string-char-at-method string-char-code-at string-char-code-at-method
string-constructor string-length string-new string-set-unit string-unit transient-map-bitmap-new
transient-map-leaf-new transient-map-promote transient-map-split true try-invoke
type-error-constructor undefined-value user-field-get-guard user-field-set-guard user-named-site-get
value-divide value-multiply value-negate value-subtract var-metadata-define
";

#[test]
fn runtime_exports_are_registered_or_reserved_for_host_or_glue() {
    let mut expected = BTreeSet::new();
    for leaf in Leaf::ALL {
        assert!(expected.insert(leaf.export()));
    }
    for operation in Bitwise::ALL {
        // Primitive overloads may share an entry.
        expected.insert(operation.export());
        expected.extend(operation.raw_export());
    }
    for name in HOST_ONLY.split_whitespace().chain(GLUE_ONLY.split_whitespace()) {
        assert!(expected.insert(name), "duplicate classification for {name}");
    }
    let bytes = crate::runtime_abi::module();
    for section in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::ExportSection(exports) = section.unwrap() {
            for export in exports {
                let name = export.unwrap().name;
                assert!(expected.remove(name), "unclassified runtime export {name}");
            }
        }
    }
    assert!(expected.is_empty(), "exports no longer emitted: {expected:?}");
}
