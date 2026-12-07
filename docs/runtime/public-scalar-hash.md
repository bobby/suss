# Retained public scalar hashing

The complete pinned core.cljs1054–1090 hash form is extracted with its EPL1
notice and source SHA256. The explicit fixed-defn patch retains every cond
branch and its order. Numeric finite/safe-integer/floor/remainder operations use
existing private scalar adapters; number infinity/NaN handling uses the reviewed
scalar case bootstrap. String hashing retains live hash-string/Murmur helpers.
Direct IHash wins before primitive cases; default identity uses the retained
extension and root-object special case. No hashing algorithm is replaced.

The Date branch remains present. Original BootstrapDate storage uses the existing
shared nominal descriptor/object layouts and an Object valueOf method. An internal
numeric milliseconds constructor calls a checked scalar TimeClip intrinsic.
The [ECMAScript TimeClip rule](https://tc39.es/ecma262/multipage/numbers-and-dates.html#sec-timeclip)
rejects nonfinite values and magnitudes above8640000000000000, truncates finite
milliseconds and normalizes zero. The intrinsic accepts Number storage only;
unsupported string/object constructor inputs produce a language exception.
It allocates no linear-memory buffer and changes no shared ABI layout.

This is an explicit host-storage adaptation, not general JS Date interoperability.
Calendar/timezone parsing, Date mutation, reader instants, complete Inst and Date
equality/comparison/printing remain pending. Bootstrap declaration privacy and
runtime Var metadata are unfinished: internal names currently resolve through
ordinary namespace bindings, like existing loader helpers. Full collection hash
composition, compiled macro bootstrap and M2–M9 release gates remain required.

Initial regression30006 failed101 on unresolved Runtime hash,
/private/tmp/suss-public-hash-initial-regression.log. First implementation75868
failed101 because private definition attributes are unsupported; internal helper
attributes were removed and that limitation remains explicit. Next43270 and
localized90709/32208 failed101 on generated fragment validation: the new TimeClip
export was missing its unary import signature in the emitter. Adding that
signature fixed the validation defect. Third59391 ended0/native3; strengthened
Date49538 ended0/native3. These failures were not ignored or converted to nil.

Fresh83231 ended0:42 exact pinned/native observations and4 native tests,
/private/tmp/suss-public-hash-primary42.log. Inputs include signed zero, safe
integer modulus, fractional/subnormal/non-safe numbers, infinities/NaN, empty and
UTF16 strings, captured/qualified calls, custom direct IHash, default/root owners,
selector effects and clipped/invalid Date milliseconds. Development-only date-ms
uses reader conditionals to select the pinned host Date or the native numeric
storage adapter. Expected values were provisional until this fresh reference
and independent raw Number/Boolean decoding passed. Root-obj access produces the
expected development oracle private-var warning; no shipped JVM/Node dependency.
Native Date guards also cover live valueOf and IHash priority, typed rejection,
throw recovery and forced GC. No full public compatibility acceptance is claimed.

Core selection98/artifacts102;193 partial reviews/872 unassessed. Source extraction,
patch provenance, sequence setup5 and diff checks pass. Parent47829 terminal0: case5/default3/identity4; Python82 pass. Full61362
ended0 through final reader doc tests, /private/tmp/suss-public-hash-full.log; independent review and exact reviewed-head CI gate any PR readiness.

Since #597 `tests/oracle/public-hash-cases.json` is recorded on JVM Clojure by
`scripts/oracle.py`, with dates built as `java.util.Date`. A date's hash differs
from `Date.hashCode` for negative milliseconds and for values of 2^32 or more
(#658); the cases that depend on JavaScript's TimeClip, the IHash protocol or
core internals keep Suss's pinned values.

Commands (shared target/build2; no RUSTFLAGS):

```
python3 scripts/oracle.py --check
cargo test -p suss-cli --test portable_public_hash --locked -- --test-threads=2
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/core_import.py --check
python3 scripts/sequence_provenance.py
cargo test --workspace --locked -- --test-threads=2
```

Next finish validation/review, then retained ordered/unordered collection hash
composition and complete remaining Date/core/collection/macro acceptance. Deferred
algorithm evaluation remains issue98; no roadmap issue closes from this slice.

Independent PR111 review preserves the original42 corpus objects and adds five
freshly certified observations: safe integer endpoints, captured hash with live
string helpers, direct IHash exception effects and negative submillisecond Date.
Reviewer oracle87183 ended0 with47 exact observations/native5;
/private/tmp/suss-pr111-review-oracle47.log. Compiler25619 ended0/3, including
TimeClip malformed HIR/IR arity and result type guards. Native probes independently
decode ordered effects, positive zero normalization, reject nil/booleans/string/
closure storage, preserve throw recovery and reject invalid unary/first-class
adapter use before publication. Python82/import102/setup5/reviews193+872/diff
passed42267. No significant production defect found. Required independent full
27630 ended0 through final suss_reader doc tests,
/private/tmp/suss-pr111-review-full.log. All reviewer handles are terminal;
exact final reviewed-head CI still gates readiness.
