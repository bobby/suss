# Mutable array foundation in progress

This page covers JS arrays, made by `array`, `make-array`, `object-array`,
`into-array` and `to-array`. Clojure's primitive arrays, such as `long-array`,
are [packed arrays](packed-arrays.md).

The portable compiler now provides GC-owned mutable arrays as a prerequisite for
the pinned IndexedSeq, list, variadic rest and collection implementations. Source
arrays have their own private descriptor identity; invocation Args arrays remain
internal buffers. This foundation does not implement persistent collections or
complete M2/M4 acceptance.

The pinned reference is c4295f303100bbf5afac449242d30bca1126f1a1. Runtime declarations
are core.cljs251 array?,452 make-array,468 aclone,477 array,538 aget,545 aset and553
alength. Corresponding macro expansions are core.cljc1043 aget,1056 aset,2635 array,
2644 make-array and2748 alength. These twelve declarations have hash-bound partial
reviews. Original Rust implements storage and bounded macro expansion; no upstream
form is copied. Upstream source/copyright/EPL notices remain in the pinned submodule.
The existing four-form source-import artifact and its licenses are unchanged;
its manifest records the updated review overlay hash.

## Storage and execution

A source array uses the unchanged shared ten-type ABI: a UserObject with a private,
rooted descriptor and a field buffer that owns its current mutable element array.
Growth publishes a copied replacement buffer inside the same owner, preserving
array identity and aliases. Construction copies invocation Args instead of exposing
them to source mutation. Shallow clones have independent owners/buffers and retain
the same element values. Assigned values and nested functions remain GC-reachable
through the owning array; no global object registry retains replaced arrays.
One private descriptor global appends after the earlier globals. No ABI version,
recursive prelude or numeric helper/global indices change.

Numeric indexed reads return internal undefined for missing slots, including
negative/fractional missing keys. Nonnegative integer indexed writes return the
assigned value, grow length when necessary and fill intervening holes with undefined.
Nested indexing, shallow cloning, array?/length, first-class runtime functions and
native protocol array-kind dispatch execute through checked storage intrinsics.
Named/coerced host property keys and negative/fractional property writes remain an
explicit typed unsupported boundary, not a completed JS property contract. String
indexed/length access now executes through these intrinsics using UTF-16 units;
see [indexed strings](indexed-strings.md). String writes remain unsupported.

Array creation/growth is bounded to 1,000,000 elements in this bootstrap; a
multidimensional allocation also bounds its total element cells to that limit.
Dimension argument buffers are bounded to 64 entries. Excesses and invalid storage
raise typed language errors before allocation/cast/access, rather than Wasm traps.
Literal compilation has the corresponding size limit. These are explicit resource
bounds, not comparisons against the primary language's maximum array capacity.
An empty outer dimension does not validate or allocate inaccessible inner leaves.

## Macro and runtime distinctions

The make-array macro ignores its compatibility type operand. It evaluates
more-sizes first, then the outer size, matching its pinned list/let expansion.
First-class function calls evaluate their arguments in ordinary source order.
Numeric literal outer sizes expand with the pin's take convention: positive
fractions round up, negative sizes yield an empty array, and literal single-dimension
storage is nil-filled. Dynamic sizes and first-class calls use checked integer
sizes and undefined holes. undefined? distinguishes nil fill from holes.

Nested aget/aset macro lowering executes intermediate reads before subsequent
index/value expressions; exceptions therefore stop later effects. The final aset
value evaluates before an invalid-target assignment error, as established by fresh
primary execution. First-class calls evaluate all arguments before traversal.
Unqualified user runtime definitions hide the auto-referred array macros; explicit
core qualification remains independent of the user var. Lexical locals, aliases,
refers/exclusions and phase identities retain the existing namespace machinery.
These are bounded bootstrap adaptations, not a claim of compiled upstream macros.

## Testing

Use `python3 scripts/oracle.py record jvm-array` to regenerate the
[JVM observations](../../tests/oracle/jvm-array-cases.json). Use
`python3 scripts/oracle.py --check` to verify the corpus without a JVM.
The native array tests cover construction, bounds, mutation, cloning,
array classes and ordered argument effects.
