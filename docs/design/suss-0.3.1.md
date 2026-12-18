# Suss 0.3.1 specification

Status: accepted target design, 2026-09-29. **This describes the intended system,
not features already implemented.** Implementation status lives in
[GitHub milestones and issues](https://github.com/bobby/suss/milestones); the plan is
[the roadmap](../../ROADMAP.md). Execution evidence,
current progress and next work belong on the relevant GitHub issues and PRs.

[ADR-0001](../adr/0001-result-option-and-panic.md), which proposed moving away
from `nil` and `throw`/`catch` to nominal `Result`/`Option` and `panic`
semantics, was **rejected on 2026-12-17** ([#731](https://github.com/bobby/suss/issues/731)).
Suss retains Clojure's `nil` and exception semantics.

This supersedes earlier architecture claims in README, ROADMAP, CLAUDE and
METADATA_DESIGN. Changes to this contract require a dated decision entry below.

## 1. Product and release contract

Suss compiles a portable Clojure to WebAssembly GC.
It supports three artifacts: a WASI command, a component implementing a selected
WIT world, and a browser ES module with typed host bindings. Wasmtime is the
reference server host. Portability means hosts implementing the declared feature
profile and required imports; it does not mean every historical WASI runtime.
The compiler, macro runtime and shipped REPL must not require Java or JavaScript.
JVM Clojure, a JVM ClojureScript compiler and Node may be development-only test
tools; JVM Clojure is the reference for expected behavior.

The behavior contract is Clojure: Clojure's language semantics, exercised by
the vendored jank clojure-test-suite as the behavior conformance suite. The
implementation reference is the `clojurescript/` submodule at
`c4295f303100bbf5afac449242d30bca1126f1a1` (1.12.134). Its portable core source
is imported and adapted, and its host choices define platform-level behavior
where Clojure leaves them to the host: UTF-16 strings and no Java interfaces.
Numbers follow Clojure, not ClojureScript (section 4). ClojureScript implementation details that Clojure leaves
unspecified, such as hash caching, internal fields and protocol implementations
of built-in types, or object identity of compiler data, are not requirements.
JS, npm and Closure interoperability are not source compatibility promises.
Portable public core definitions, their arities, macros and persistent types
are the eventual compatibility target. Exceptions must be individually recorded
with a reason and alternative, never inferred from the presence of `js/` in a
function's implementation.

Release gates:

* WASI alpha (M6): persistent compiled REPL, documented core subset and persistent
  collections, typed WIT interoperability, WASI 0.3.1 including asynchronous I/O.
* Compatibility beta (M7): every portable inventory item implemented and tested;
  source adaptations and deliberate exclusions published.
* Browser beta (M8): shared semantics corpus passes in supported browsers, typed
  bridge and distributable ES modules. Browser feasibility is tested in M0.
* CSP extension (M9): channels and `go` compatibility after futures and streams.

## 2. What survives the prototype

Retain the repository, Rust workspace, reader knowledge, tests and collection
algorithms as references. Replace architecture incrementally at tested boundaries.
The existing backend is a temporary executable baseline, not the new ABI. Do not
maintain two production compilers indefinitely. Delete obsolete paths once their
replacement meets the associated acceptance tests; preserve history in Git.

The audit found repeated condition evaluation, unvalidated component output,
hidden `suss/print-str` imports, incomplete WIT types, bump-only canonical memory,
UTF-8 strings and integer semantics, source-replaying REPL state, and conformance
tests that accepted any GC struct and did not fail on errors. Existing test counts
are not evidence of Clojure or WASI compatibility.

## 3. Compatibility inventory and core import

`docs/compatibility/cljs-core.edn` is generated from pinned source definitions.
The generator records phase, declaration kind, source range and SHA-256. Manual
review belongs in a separate tracked overrides file so regeneration cannot erase
it. Initial `unassessed` entries are an explicit backlog, not exclusions. Protocol
methods and generated constructors must also be accounted for during review.

For each definition, review: public/private visibility, dependencies (including
macros and protocols), portable/adapted/host-specific classification, adaptation
patch, tests and implementation status. Track arities and reader branches.

Import in three layers:

1. Small runtime intrinsics: storage, arithmetic/coercions, dispatch, roots,
   exceptions, scheduling and host calls.
2. Adapted foundations: collections, strings, numbers, protocols and host-facing
   operations with JS implementation details replaced by those intrinsics.
3. Unmodified portable upstream forms evaluated in Suss namespaces.

Retain upstream copyright and EPL notices on copied or adapted source, record
origin and patch hashes, and ship the corresponding license. Do not relabel
upstream code as the repository's MIT/Apache code. Extraction must use forms and
source provenance, not textual deletion of JS-looking lines.

`suss.core` is canonical; `cljs.core` aliases the same bindings. Accept `.sus`,
`.cljs` and `.cljc`; reject ambiguous namespace resolutions. Reader conditional
features are `:suss` and `:default`, taking the first matching branch in source
order; Suss claims neither `:cljs` nor `:clj` (2026-11-06 decision,
[ADR-0003](../adr/0003-clojure-numeric-tower.md), #334), whatever the file's
extension, so a `.cljs` file is read with the same features.
The reader reads tagged literals, `#tag form`, as Clojure's does. One built-in
tag is ClojureScript's `#queue [...]`, a deliberate addition: Clojure has no queue
literal and prints queues as unreadable objects. It reads as a persistent queue
in source, the REPL, quoted data and macro data, so printed queues read back.
As with any tagged literal in Clojure, the queue is a constant: its elements and
metadata are not evaluated (unlike ClojureScript), and neither are those of a
queue a macro returns. The additional reserved `#suss/biginteger "decimal"`
carrier preserves native BigInteger constants in emitted compiler source/data
(2026-11-22 numeric integration). Its payload is a signed decimal string, read
without evaluation or radix inference; ordinary runtime BigInteger printing
remains plain, as in Clojure. Compiler source, native EDN and the Runtime/Macro
readers recognize it, preserving configured runtime/EDN tag-reader precedence.
Unknown tags, malformed BigInteger payloads and `#queue` with anything but a vector
fails with a reader diagnostic ("No reader function for tag ..."), checked after
conditional selection. Unselected branches are not checked, as in Clojure. A
discarded (`#_`) tag is checked only when its target needs conditional
selection; Clojure always checks it.
Namespace aliases, refers, exclusions, phase imports and qualified symbols are
resolved consistently in AOT, macros and REPL. Running programs see namespaces as
Clojure's do. `*ns*` is bound to the namespace being loaded, to the REPL's
namespace, or, in a macro, to the namespace being compiled; its root value is
`suss.core`. `find-ns`, `the-ns`, `ns-name`, `all-ns`, `ns-aliases` and
`ns-refers` read namespaces the compiler publishes in each phase. Native
compiled sessions intern live binding-cell Vars (2026-11-24 decision below).
`ns-refers` retains its qualified-symbol values as a separate platform contract. A runtime
resolution agrees with syntax quote's (`docs/runtime/runtime-namespaces.md`).
Running programs read data with `read-string` and `suss.edn/read-string`,
following `clojure.core/read-string` and `clojure.edn/read-string`, in both
phases and every target, from a reader written in Suss in core. The shipped
`clojure.edn` compatibility namespace exposes the same `read-string` function as
`suss.edn` (2026-11-23). `read-string`
reads code as Clojure's reader does: syntax quote and `::k` resolve against
`*ns*`, record literals construct records while `*read-eval*` is true, and
reader conditionals need `:read-cond`. Neither evaluates code. Their lexical
rules, messages and positions are the compiler reader's; one corpus checks
every reader (`docs/runtime/read-string.md`).

## 4. Observable language semantics

Numbers follow Clojure 1.12: longs, doubles, BigInts, ratios and BigDecimals,
with Clojure's overflow and promotion, contagion, `=` and `==`, hashing,
printing, reader literals and 64-bit bitwise operations. The jank suite's
`:default` expectations and JVM Clojure are the oracle.
[ADR-0003](../adr/0003-clojure-numeric-tower.md) gives the representation, which
keeps numbers unboxed wherever the compiler can, and the staging. Longs and
doubles are distinct values with Clojure's arithmetic, overflow checks,
contagion, `quot`, `rem` and `mod`, reading and printing (#335), and with
Clojure's `=`, `hash`, 64-bit bit operations and range-checked casts (#336).
Exact integer division, arbitrary-precision integers and ratios, and
scale-preserving decimals follow ADR-0003. `type` distinguishes the numeric
categories. Arithmetic (`+ - * /`, `inc`, `dec`,
`quot`, `rem`, `mod`), numeric comparison (`< > <= >= ==`, `min`, `max`) and
`zero?`, `pos?` and `neg?` accept only numbers, as in Clojure: nil, strings,
keywords, collections and other objects throw a catchable language error naming
the operation, never JavaScript coercion. As in Clojure, a comparison evaluates
every operand exactly once, left to right, before comparing, whether inline or
called as a value; a unary comparison is then true without checking, and a
variadic comparison stops comparing at its first false pair.
Source in the `suss.core` namespace keeps the pinned coercing operators
internally (for example, `compare` orders strings and arrays), while core's
public numeric functions check their operands. Unsupported numeric forms must
produce diagnostics. WIT integers use ordinary numeric values; an unsigned
64-bit input above the signed long range is a BigInt.

Strings are sequences of UTF-16 code units. Character literals are one-unit
strings where ClojureScript treats them that way. Test astral characters, lone
surrogates, length, indexing, slicing, comparison, hashing and printing. UTF-8 is
an external encoding, not the internal indexing contract.

Only nil and false are falsey. Evaluate the callee, arguments, collection entries,
conditions and bindings exactly once in source order. Short circuiting must avoid
unselected operands. `recur` is tail-position checked and evaluates all replacement
bindings before assignment. Both `loop` recurrence and function-level `recur`
reuse the recurrence frame without growing the call stack. Wrong arity,
unsupported forms and unresolved names
are errors with source locations, never nil, `Unknown`, invalid Wasm or a trap
used in place of a language diagnostic.

Persistent lists, vectors/subvectors, array/hash/sorted maps, hash/sorted sets,
queues, records, sequences, lazy/chunked sequences and map entries must implement
upstream observable equality, hash, metadata and ordering contracts. Sequential
equality crosses sequential types. Map/set equality is order independent. A
collection's hash must agree with its equality. Test collision nodes, trie
boundaries, structural sharing and metadata preservation. Transients enforce their
lifecycle and error after persistence. Reduced values stop reduction without
forcing subsequent sequence elements. Implement all reduction/transducer arities.

Core also includes atoms (validators, watches and identity-based CAS), volatiles,
delays, dynamic bindings, protocols, multimethods, exceptions, printing and portable
macros. Laziness and chunking are observable through effects and must follow the
pinned reference, not just produce the same final values.

## 5. Compiler pipeline

One pipeline serves AOT, REPL and compiled macros:

```
source -> reader forms + spans + metadata -> phase/namespace resolution
       -> macro expansion -> HIR -> explicit evaluation-order/control-flow IR
       -> closure and async lowering -> WasmGC -> target bindings -> validation
```

Keep reader metadata separate from runtime metadata; the runtime `read-string`
attaches no position metadata, as Clojure's does not. HIR retains binding identity,
source location, inferred information and resolved globals. Normalize every effectful
operand to a temporary before lowering branching, dispatch and ABI conversions.
No backend instruction emitter may re-emit an operand to inspect its type.

The control-flow IR has explicit blocks, values, branches, calls, throws and
suspension points. Verify dominance, arities, tail positions, types and effects
before code generation. Runtime tests use descriptor identity; Wasm structural
`ref.test` alone is not a nominal type test. Reachability may remove unused host
imports. Optimization must preserve effect ordering and exceptions.

## 6. Shared GC runtime ABI (version 3)

Use a small stable, versioned recursive type group imported by every compiled
fragment. `Value` is a nullable eqref: nil is null, false, true and undefined
are singleton sentinel structs, a long is an i31 when it fits and a boxed
`i64` otherwise, a double is a boxed `f64` ([ABI v3](../runtime/abi-v3.md),
ADR-0003), and the group holds UTF-16 arrays and typed runtime objects.
Calls follow [ADR-0004](../adr/0004-calling-convention.md) from ABI version 4:
a closure is a subtype of one shared closure type, holding its captures and its
function's immutable code struct of typed entries, called with `call_ref`.
There is one entry per fixed arity up to eight and a spread entry for more
arguments, `apply` and the host. Calls use WasmGC as designed rather than
routing around one engine's present costs. An arity a function lacks is an entry that
throws Clojure's `ArityException` message, so neither call sites nor entries
check arity, and nothing fills missing parameters or drops surplus operands.
Callables other than closures, unbound vars and non-callables take one
out-of-line runtime path per arity. `undefined` is only the internal marker
of an unbound cell and never reaches a call. Until M15-06 lands, ABI 3's
universal `(environment, argument-array) -> Value` closure remains.

A user-defined object carries a stable type descriptor and a field array rather
than introducing a new cross-fragment Wasm struct layout for each `deftype`.
Descriptors hold nominal identity, fields, protocol implementations and the
type's name.
Closures, binding cells, exception values and dynamic binding frames have stable
layouts. Published compiled artifacts record compiler, runtime ABI and dependency
versions and fail early on mismatch. Generated module type indices are never
public ABI identifiers.

GC owns language objects. Canonical ABI linear memory is separately allocated and
freed; component resources require explicit lifetime management. GC finalization
must not be the correctness mechanism for file handles or other host resources.

## 7. Persistent compiled REPL and macros

A session owns one long-lived Wasmtime Store, shared runtime, binding cells,
namespaces, loaded modules and scheduler. Compile each input as an incremental
core module importing that runtime. Existing atoms, closures, types and values
remain rooted and usable across fragments. Global lookups observe redefinitions;
a previously captured function value retains its original behavior.

Never rebuild session state by replaying source. Initializers and `defonce` run
once. A compile error changes no session bindings. A failed definition initializer
leaves its previous binding; arbitrary effects performed before a runtime error
are not rolled back. Runtime exceptions return control to the prompt. Define
explicit reset and cancellation behavior. The interactive REPL bounds no input
by default, as Clojure's does: interruption uses engine epochs, not fuel, and
`--fuel`/`--compile-fuel` set opt-in per-input limits whose exhaustion names the
budget and its flag. Unattended compilation and embedded sessions keep finite
default budgets. Fuel bounds computation, not memory. Track resident generated code separately
from live GC memory; first release may retain fragment code until session reset.

Macros run as compiled Suss in an isolated compile-time session with separate
phase namespaces, `&form`, `&env`, syntax quote, unquote/splicing and deterministic
gensyms. Use a bounded bootstrap expander and reproducible, versioned bootstrap
artifacts to break the compiler/core cycle. Remove the tree-walking macro evaluator
when compiled bootstrap tests pass. Cache keys include source, compiler/runtime
ABI, macro dependency graph, target profile and flags. Persistent caches live in
a build directory (`docs/runtime/build-cache.md`): validated native code, emitted
fragments and whole builds keyed by every observed input. Analysis and macro
expansion are always recomputed, never restored, so their effects and gensym
order are preserved. No JVM in the shipped path.

M0 must first prove cross-module recursive GC type sharing, roots across GC,
closures called across fragments and new nominal types. If the selected engine
cannot support this, record a decision before implementing the REPL architecture.

## 8. WIT boundary

Resolve arbitrary selected WIT worlds with upstream tooling; generate adapters
from the resolved type graph. A hand-maintained table of WASI function names is
not the architecture. Preserve dependency package versions from official WIT.
Support imports/exports, interfaces, constructors, methods, statics, resources,
all scalar and composite types, maps, adopted `implements`/external-id semantics,
async functions, futures and streams. Compile-time unsupported-feature errors are
acceptable during development; release claims require interoperability tests.

The table uses [WIT source bindings](../runtime/wit-values.md#source-bindings)
and [ADR-0003's numeric mapping](../runtime/wit-numbers.md). All components
use the same source representations, regardless of namespace imports.

| WIT type | Suss boundary value |
| --- | --- |
| bool | Boolean |
| s8–s64, u8–u32 | Long, range-checked when leaving Suss |
| u64 | Long up to 2^63 − 1, BigInt above; range-checked when leaving Suss |
| f32/f64 | Double; f32 rounds when leaving Suss |
| string | UTF-16 string; reject lone surrogates when producing Unicode WIT strings |
| char | One Unicode scalar, distinct validation from ordinary character indexing |
| list | Persistent vector, also accepting supported packed numeric arrays on output |
| tuple | Persistent Suss list in declaration order, with exact arity |
| record | Generated nominal `defrecord` with exactly the declared keyword fields |
| enum; flags | Keyword; keyword set |
| variant | Tagged vector `[:case]` or `[:case payload]` |
| option | nil or its payload, wrapping present values in `Present` whenever the resolved payload can lift to nil |
| result | Nominal `Ok` or `Err` with the declared zero or one payload |
| map<K,V> | Persistent map; validate allowed keys; last incoming duplicate wins |
| own/borrow resource | Opaque handle with ownership/lifetime tracking |
| future/stream | Typed asynchronous wrapper |

A WIT map is a boundary type, not a replacement for persistent HAMTs. Do not
promise ordering or zero-copy transfer. Reject unknown keys, missing required
fields, malformed variants and out-of-range values with boundary diagnostics.
Canonical resources cannot escape borrow lifetimes or be reused after move/close.
Provide explicit close and lexical scope APIs, including exceptional cleanup.

Implement alignment, checked memory growth, realloc that preserves old contents,
free, post-return and async transfer lifetimes. Test invalid guest/host data,
allocations on error and cancellation, and repeated calls. Use canonical ABI
machinery and generated fixtures as the reference rather than inventing encodings.
Pure components have exactly their selected world imports; printing must not add
a private hidden import to every artifact.

## 9. Asynchronous execution

Start with futures and streams; CSP channels and `go` are M9. `suss.async/future`
is a macro forming a suspendable body. `suss.async/await` is legal inside such a
body; reject it elsewhere. Provide resolved/rejected futures, completion and
`cancel!`. Async WIT imports return futures; async exports use a declared future
result. A future returned as a WIT value is not implicitly flattened.

Use stackless continuations and the canonical callback ABI, not experimental
stackful switching or OS threads. Lower locals, exception handlers and dynamic
bindings live across suspension into rooted GC continuation objects. A cooperative
scheduler tracks Pending, Ready, Failed and Cancelled tasks and resumes each
continuation at most once. Preserve try/finally, dynamic scope and cleanup across
all transitions. Reentrancy and cancellation races require explicit tests.

Streams provide bounded asynchronous chunk reads/writes, backpressure and explicit
EOF distinct from a nil element. Define single ownership of read/write endpoints,
close, errors and cancellation. A WIT `result::err` is an ordinary typed value,
not automatically a task failure. Runtime traps remain distinguishable from
language exceptions and typed host errors. Fairness tests ensure a task cannot
starve completed I/O. Host adapters must obey the same scheduler contracts.

## 10. Targets and public interfaces

Planned commands (not all implemented):

```
suss repl
suss -e '(+ 1 2)'
suss script.sus
suss -m app.core arg1 arg2
suss compile -m app.core -o app.wasm
suss compile -n library.core -w api.wit --wit-world api -o library.wasm
suss compile --target browser -n app.core -o dist/
suss run app.wasm
suss check
suss doctor
```

Project configuration records source paths, target, entry namespace, selected WIT
world, dependency lock and explicit imported/exported WIT path to Suss var mappings.
`^:export` is shorthand only for unambiguous freestanding exports. CLI command
bindings use the official asynchronous command world. `-main` receives argument
strings; normal completion succeeds, uncaught exceptions fail, and explicit exit
uses the command's documented status policy. Do not silently treat every returned
number as a process exit code.

Bind all capabilities in the WASI 0.3.1 release package graph, including CLI,
filesystem, clocks, random, sockets, HTTP service/middleware and async I/O. Use
host-granted capabilities with explicit configuration. Probe every actual import
and feature; a version string alone is not proof. Candidate toolchain: Wasmtime
51.0.0-rc.1 (#403: its component type builder accepts concrete GC heap types in
core module types), with wasm-tools libraries 0.258.0 and wit-bindgen 0.61.1.
These are candidates until M0 probes pass; the existing prototype uses older
versions. Lock the tested versions and WIT content hashes, not floating branches.

Browser output is ES modules, declarations, Wasm and explicit initialization.
Use the same runtime and continuation semantics, adapting futures to Promises and
streams/events to typed wrappers. Provide console, timers, fetch and minimal typed
DOM/event bindings. Unsupported filesystem/socket capabilities produce capability
errors. Direct core-Wasm + ES module loading does not depend on a complete browser
WASI implementation. Jco component transpilation is an optional separately tested
packaging route. Browser bridge interop is explicit, not unrestricted JS syntax.

## 11. Verification and CI

The test oracle must decode actual values independently of Suss equality or
printing. Use lossless tagged values (including float bits, UTF-16 units, maps,
sets, sequences and exceptions) and ordered effect traces. Decoder errors,
unknown tags, missing files, malformed cases and missing expected results fail.
Never accept an opaque GC object as a wildcard. Explicit tracked known failures
must distinguish wrong output, compile failure, validation, trap and decode error;
an unexpected pass requires updating the baseline.

Required suites:

* The jank clojure-test-suite conformance corpus; differential values/effects,
  using pinned ClojureScript recordings where they agree with Clojure semantics;
  every public portable arity, condition effects exactly once, left-to-right
  calls, reduce/map/transducer edge cases.
* Numeric and UTF-16 boundaries, metadata, collision nodes, equality/hash,
  persistent sharing, transient invalidation, lazy/chunked effects.
* Session persistence, redefinition, defonce, old closures/new types, macro phases,
  compile error isolation, runtime exception recovery and interruption during I/O.
* Rust-to-Suss and Suss-to-Rust fixtures for every WIT type and nested combinations,
  resources, exact integers, maps, async imports/exports, nested future/stream values.
* Cancellation, reentrancy, backpressure, EOF, exceptional cleanup; 10,000 varied
  calls with allocation/resource counters returning to baseline after cleanup.
* Official WASI world scenarios, exact import shape, validation under the declared
  profile, reproducible bootstrap without Java installed, browser shared corpus.

Reuse engines and cached core analysis. Bound fuel/time/memory and parallelism.
Use lean debug/test profiles locally; large stress tests can run in dedicated CI.
A green legacy suite is not a completed release gate. Publish passing, failing,
skipped and unassessed counts separately.

## 12. Session protocol and decisions

Read this spec, ROADMAP, inventory and the relevant GitHub issue before
implementation. Select an unblocked issue; add a regression before fixing behavior. Implement a bounded
vertical slice, validate it, then update known failures and post evidence and the
next concrete step on the GitHub issue. Every milestone closes only when its acceptance evidence exists.
Record deviations here and change affected tests/docs in the same change.

Decisions accepted 2026-09-29: ClojureScript contract; WASI first; WasmGC required;
persistent compiled REPL in the first release; no shipped JVM; futures/streams
before CSP; explicit browser bridge; incremental replacement of the prototype.

2026-10-10 MLIR evaluation decision: defer compiler adoption. Keep the existing
Rust frontend/IR, lowering, WasmGC emitter and Wasmtime runtime as the shipped
path; retain the bounded MLIR experiment as evidence, without adding a shipped
MLIR/LLVM dependency or claiming a migration. The executed slice demonstrated
real WasmGC and source/effect checks but no ongoing maintenance saving, and still
depends on local semantic validation, ABI adaptation and the existing backend.
Reconsider only through a separate reviewed decision supported by a concrete
maintenance case and full-cost, reproducible evidence. This decision does not
change the portable source contract, M4 collection criteria, or future adoption
gates. See [ADR-0002](../adr/0002-defer-mlir-adoption.md) and its linked evidence.

2026-09-29 evidence clarification: WebAssembly arithmetic producing a canonical
NaN permits either sign. The differential observation comparator accepts this
sign difference while retaining raw bits; changed NaN payloads, finite bits and
signed zero still fail. Storage and boundary round-trip tests check NaN bits
exactly. This does not change language equality or make NaN equal to itself.
See the [WebAssembly floating-point rules](https://www.w3.org/TR/wasm-core/).

2026-10-01 identity-hashing ABI decision: advance the prototype shared runtime
ABI from1 to2 before collection hashing integration. Append one mutable Value
slot to closures, descriptors, ordinary objects and exceptions, initialized nil
and assigned a numeric UID lazily. Existing data/metadata/cause offsets and the
single ten-type recursive group remain intact. This supplies GC-owned identity
for the pinned default IHash dependency without a global table retaining hashed
objects. UID identity is not structural equality and does not replace Murmur3.
Artifact manifests reject ABI1 before initialization; actual incompatible Wasm
layouts also fail linking. Existing generated artifacts must be rebuilt. The
universal invocation, source semantics and release gates do not change. Evidence
and remaining limits belong in docs/runtime/identity-hashing.md and per-run evidence.

2026-10-01 collection literal ordering decision: preserve textual evaluation
order for vector, map and set literals. In a map, evaluate each key followed by
its value before advancing to the next pair, regardless of collection size.
In a set, evaluate entries in textual order. Each expression runs exactly once;
a thrown entry prevents later entries and construction. This clarifies section4
and deliberately differs from incidental reader hash iteration and the pinned
compiler's large-map all-keys-before-values emission. It does not specify map/set
iteration order or change equality/hash semantics. Differential evidence must
retain exact, separately asserted Suss and pinned results for these variances;
they are not compatibility matches or skipped cases. See
[collection literal evidence](../runtime/collection-literals.md).

2026-10-05 recurrence clarification: explicit `recur` to an enclosing `loop` or
function guarantees constant call-stack usage. Evaluate replacement operands
exactly once in source order into temporaries before assigning any recurrence
binding, then transfer control back to that recurrence target. This makes the
portable ClojureScript requirement explicit: the pinned compiler's `:recur`
emitter in `clojurescript/src/main/clojure/cljs/compiler.cljc` evaluates temporaries,
assigns the frame parameters and emits `continue`. The existing tail-position and
arity diagnostics remain required. General optimization of ordinary recursive
calls is not added by this clarification. Executing evidence and validation gates
belong in the runtime docs and per-run evidence; this entry does not claim M3 complete.

2026-10-25 behavior oracle and immutable macro data decision: Suss is a
well-behaved Clojure. Clojure semantics and the vendored jank clojure-test-suite
are the behavior oracle; pinned ClojureScript is an implementation reference, not
an oracle for its implementation details. This supersedes the 2026-09-29
"ClojureScript contract" while keeping its platform choices: binary64 numbers,
UTF-16 strings, the `cljs.core` alias, the `:cljs` reader feature and porting
core from pinned source. Pinned ClojureScript recordings remain usable test
evidence where they agree with Clojure semantics. Consequences:

* Core `hash` and `=` handle built-in types natively, as ClojureScript's own core
  functions special-case built-ins before protocol dispatch: nil, booleans,
  numbers, strings, keywords, symbols and persistent collections. IHash and
  IEquiv dispatch applies to user types. Built-in hash caches are private, so
  their initialization and warming are unobservable.
* Built-in type internals are not accessible to user code: collection backing
  storage, identifier hash caches and other implementation fields. User
  `deftype` and `defrecord` fields follow Clojure: fields are public and final
  unless declared `^:mutable`, and assigning an immutable field fails. Mutable
  fields, including a record's hash cache, are private to their type: only the
  type's own inline method bodies, and closures created in them, can read or
  `set!` them, on any instance of that type. `extend-type` and
  `extend-protocol` bodies outside the definition are not part of the type.
  Each descriptor carries its mutable field names, and named access checks the
  caller's type at run time. Dynamic property access (`unchecked-get`, `aget`)
  never reaches user type fields.
  Methods of built-in instances stay public. Built-in classes accept no writes
  and expose only whitelisted statics of user-facing collections, such as
  `EMPTY` and `fromArray`; node classes and prototypes stay private, like
  Clojure's package-private implementation classes. The exact WIT integer
  wrappers keep their documented scalar words public.
* Shipped core is direct-linked, as Clojure core has been since 1.8: core's own
  references to its non-dynamic definitions are fixed when core defines them.
  Redefining or `with-redefs` of a public core var affects user call sites
  only. Dynamic and `^:redef` vars stay live; a core var first defined dynamic
  stays live even if later redefined without `:dynamic`.
* AOT builds (`suss compile`) direct-link user code too, as Clojure does with
  `-Dclojure.compiler.direct-linking=true` (#360). A call of a user var whose
  definition is a function with no captures calls that function's entry
  statically, across fragments. `with-redefs`, `set!` and other changes to the
  var's root don't reach such calls. A later `defn` of the var in the same
  build does, as the JVM loads the newest class of the same name: each
  linked definition writes the var's link slot, and a call compares the
  slot's closure with the definition it was compiled against before calling
  the entry. A value use of the var (`(map f xs)`) reads its root. Dynamic
  and `^:redef` vars stay live, and the REPL and source sessions don't
  direct-link, so every call there reads the live var.
* Native protocol extension (`extend-type` of `default`, `nil`, `string`,
  `array` and the other native kinds) installs on the protocol value and method
  functions its `defprotocol` created, never on whatever the public vars hold
  now (#279). Aliasing a core protocol or method var into a user protocol
  therefore cannot change core dispatch. As with Clojure protocol fns, a
  captured method keeps dispatching after its var is redefined, and
  `satisfies?` reads the protocol var's current value.
* User code cannot construct built-in types with private internals: their
  constructors and generated `->Type` factories are private to suss.core, as
  the persistent collection, node, keyword and symbol constructors of Clojure
  are not public. `MapEntry`, `LazySeq` and `RecordIter` constructors stay
  callable, since Clojure's are public and core macro expansions use them, but
  no built-in can be constructed with a preset hash cache.
* Persistent values built from a caller's array follow Clojure. `vec` of an
  array, `PersistentVector/fromArray` with no-clone and
  `PersistentArrayMap/createAsIfByAssoc` adopt the array, as Clojure's `vec`
  and `createAsIfByAssoc` do; `vec`'s contract is that the array must not be
  modified afterwards. `array-map` copies its arguments, so
  `(apply array-map (array-seq a))` does not share `a`, as in Clojure.
* These guarantees cover ordinary Clojure use. Deliberate circumvention of core
  implementation details is undefined behavior, as reflection on Clojure's
  internals is on the JVM: for example modifying an array after adopting it as
  vector storage. Such programs stay memory safe and cannot corrupt compiler
  state, which the host keeps authoritatively and transports afresh on each
  macro call.
* Compiler-produced macro data is immutable Clojure data: `&form`, `&env`,
  analyzer ASTs and captured namespace/declaration data. The compiler may share
  or cache it and needs no defense against guest mutation. Object identity of
  this data across macro invocations is unspecified beyond Clojure's guarantees;
  tests compare it with `=`.
* Macro transport has no fixed form-size limit. `&form`, `&env`, explicit
  arguments and the expanded result are transported in full, with metadata and
  source positions, and the work is charged to the macro call's compilation
  allowance. A macro whose definition cannot reference `&form` or `&env` (no
  lexical mention and no source macro expanded while compiling its body)
  receives `nil` for it, which it cannot observe. Compiler-catalog macros
  always receive a materialized `&env`.

Tests that assert pinned ClojureScript observations of these details are removed
or rewritten to Clojure semantics: memo initialization or provenance, writes
through custom hash methods on built-in types, poisoning of retained guest
storage, and cross-invocation identity. The first-use certification and memo
provenance work for #257, #261 and #264 is retired with them. The 2026-10-01
identity-hashing UID slot remains the identity hash for user objects.

2026-11-01 type-name decision (#304): every type descriptor carries its type's
name, so values that are not data print as Clojure prints them without a host
import. The name goes in the descriptor's existing slot 3, which type
descriptors never used; the recursive type group and runtime ABI version 2 are
unchanged. The descriptor constructors take the name as a third argument, and
compiled artifacts move to format 3 (`+portable.3`), so older artifacts fail
before initialization. A name is Clojure's class name: `namespace-munge` of the
namespace and `munge` of the type name, so `my-ns/T` is `my_ns.T`. The same
name prints type values, `#object[...]` forms, `Name@hex` strings and record
literals, so `#my_ns.R{...}` reads back and `#my-ns.R{...}` does not, as in
Clojure. Details are in docs/runtime/type-names.md.

2026-11-06 numeric semantics and reader features decision (#295): numbers follow Clojure, not
ClojureScript. Suss adopts Clojure 1.12's longs, doubles, BigInts, ratios and
BigDecimals with Clojure's arithmetic, equality, hashing, printing, reader and
bitwise behavior, as section 4 states, guided by WIT's numeric types and
WasmGC's native `i64`, `f64` and i31 values. This supersedes the binary64 number and
`:cljs` reader-feature platform choices kept by the 2026-10-25 decision; its other
platform choices are unchanged.
The jank suite's `:default` expectations and JVM Clojure are the numeric oracle,
and ClojureScript recordings that contain numbers are not evidence for it.
[ADR-0003](../adr/0003-clojure-numeric-tower.md), accepted the same day, sets the
representation (unboxed wherever possible, i31 small longs, no narrow boxed
types), the WIT mapping, the `:suss`/`:default` reader features, the explicit
copying collector and the staging; until it is implemented, the binary64
implementation is a known gap.

2026-12-05 negative vector index deviation (#597, #622): `assoc` with a negative
index throws for every vector, subvectors included. JVM Clojure's
`SubVector.assocN` has no lower bound check of its own; it passes `start + i` to
the backing vector, which throws only when that is negative. So when `-i` is at
most the view's start, `(assoc (subvec v 1 3) -1 x)` for example, it writes the
backing vector outside the view and returns a subvector whose visible elements
are unchanged. Suss doesn't copy that unchecked case; it rejects the index as
Clojure does for plain vectors and as `nth` does for subvectors.
The `assoc-negative` case in `tests/oracle/subvector-cases.json` keeps Suss's
throw as its expected value.

2026-12-17 ADR-0001 rejection and Clojure identity decision (#731): Suss locks
in its identity as a well-behaved Clojure with respect to `nil`, nil-punning,
truthiness, and `try`/`catch`/`throw` exceptions. [ADR-0001](../adr/0001-result-option-and-panic.md)
is rejected and [Milestone 11](https://github.com/bobby/suss/milestone/11) and its tracking issues (`#50`–`#57`) are closed
as not planned; any non-nil-punning dialect experiment belongs in a separate
fork. Replacing tagged vectors with dedicated nominal `deftype`s specifically
for WIT `option`/`result` boundary values may still be considered separately as
a bounded WIT-boundary refinement without changing Clojure semantics inside
Suss.

2026-12-17 WIT source bindings decision ([#739](https://github.com/bobby/suss/issues/739),
[#741](https://github.com/bobby/suss/issues/741)). Use one source
contract for the selected world across all adapters. Generate record types
from resolved declarations and use persistent lists for tuples. Preserve
every option discriminant, including nested absence and present false.
Represent results with two immutable Suss `deftype` cases and ordinary
functions. Only explicit `suss.result/unwrap!` converts Err to an exception.
Keep core binding forms, truthiness, protocols, task semantics and the
canonical ABI unchanged. Follow [ADR-0006](../adr/0006-implementation-boundaries.md)
for source behavior, schema generation and ABI implementation.

2026-12-18 WIT source bindings clarification ([#742](https://github.com/bobby/suss/pull/742)).
Apply the contract unconditionally. Suss has no source compatibility
requirement for the previous representations. Remove the opt-in and the
alternative codecs. Namespace aliases affect spelling only.

## Primary references

* [ClojureScript differences](https://clojurescript.org/about/differences)
* [Pinned core source](https://github.com/clojure/clojurescript/tree/c4295f303100bbf5afac449242d30bca1126f1a1/src/main)
* [WASI Preview 3](https://wasi.dev/releases/wasi-p3)
* [Component Model WIT](https://github.com/WebAssembly/component-model/blob/main/design/mvp/WIT.md)
* [Component Model concurrency](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md)
* [Wasmtime 49.0.1 dependencies](https://github.com/bytecodealliance/wasmtime/blob/v49.0.1/Cargo.toml)
* [Jco transpilation](https://bytecodealliance.github.io/jco/transpiling.html)

Upstream proposals and tool releases move. Recheck these sources when executing
M0 and record actual tested revisions; do not equate an open proposal with support.


2026-11-24 native Var decision (#515): public `var` and definition results
refer to the native session's actual persistent binding cells. Intern one
nominal Var per canonical phase/namespace/name in a compiler-owned hidden cell;
its compiled getter reads the original live binding cell, including dynamic
bindings, without retaining a root-value snapshot. Repeated lookup and eval
return the same object across fragments and GC. Metadata belongs to that Var;
redefinition retains identity while updating declaration metadata. Use the
existing source-backed Var class and callable protocol machinery. This extends
the earlier absence of runtime Vars; changing ns-refers' symbol-valued platform
contract is separate work. A core Var's public qualified Symbol uses
`clojure.core`, matching literal source data and Clojure's `symbol`/Var printing;
its canonical binding key and metadata namespace object remain `suss.core`.
Converting a Var constructs a fresh qualified Symbol without copying declaration
metadata. Pure AOT does not acquire a hidden compiler service.
