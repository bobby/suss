# Shared script and AOT source preparation

`portable_aot::prepare_source` accepts complete source text, an optional source
path and source roots. It returns prepared Runtime fragments for component
assembly. Native script execution and AOT source preparation share the reader
and staged compilation routine: namespace/dependency preparation, source spans,
compiled top-level macro definitions, expansion and declaration rollback.

The AOT host starts with the shipped Runtime compiler catalog and an isolated
compiled Macro session. Runtime source initializers execute when the resulting
component is instantiated. Source preparation requires compiler facts and never
constructs a Runtime Session. The temporary Macro session can be dropped once
expansion has produced owned compiler artifacts.

Runtime dependencies are compiled in dependency order and included before their
input fragment. Their Wasm retains its own immutable source/phase identity;
staged catalogs supply the shared cells used by component assembly. AOT starts
with suss.core provided and the user namespace selected, then follows explicit
source namespace declarations. Root source paths retain the caller's supplied
identity; dependency lookup records canonical filesystem paths and exact text
hashes. These catalogs come from compilation rather than raw-Wasm reconstruction.

Two executing tests pass. An inline source macro expands code that references a
real Runtime dependency through its alias; the component preserves macro/path
provenance, once-only initialization, subsequent call effects and GC. A second
source prepares successfully despite an unconditional Runtime throw; actual
component instantiation preserves independently decoded first payload17 rather
than later99. The first dependency-path assertion assumed a noncanonical temp
path; checking the loader contract corrected that test setup and strengthened
its exact source-hash assertion. Production lookup behavior stayed unchanged.

Twenty-four existing AOT/native entrypoint, macro, phase and namespace tests pass,
including compile-failure rollback of macro bindings and preservation of completed
dependencies/effects. Both bootstrap images reproduce byte-for-byte without Java,
bootstrap4 and Python118 pass. This CLI-only change leaves the compiler-source
fingerprint and shared ABI layout unchanged. Independent review added a third executing check: a diamond dependency graph
remains deduplicated across repeated source namespace imports, dependency-first
initializer observations are112 with intermediate11/111, and the isolated Macro
phase records1. All values are called after GC in the assembled component. The
original two tests remain intact. Required full baseline and exact final-head CI
remain acceptance gates.

The source staging code is original Rust. Native CLI file and namespace compilation now use
this source preparation and component assembly. Project, main and component-host
compilation remain legacy. Complete selected-WIT boundaries,
remaining frontend migration, evaluator retirement,
published dependency policy and scheduler/cancellation/live heap acceptance remain
open original M3 work. This API and its focused results do not complete M3.

## Native file compilation and typed invocation

`suss compile app.sus -w wit --wit-world api-world --src src
--export 'test:app/api@1.2.3#calculate=app/calculate' -o app.wasm`
resolves a WIT file or package directory, including dependencies, selects its
world, prepares source with isolated compiled macros and assembles the component.
Each function needs an explicit `--export PATH=VAR` mapping; `^:export` shorthand
is unfinished. Ambiguous world selection and invalid mappings fail before output
is replaced. Runtime initializers execute at component instantiation, including
language exceptions; the compiler host does not execute them.

`suss run app.wasm --invoke 'test:app/api@1.2.3#calculate' -- 19` resolves
the exact interface path and parses arguments against the component signature.
Malformed or out-of-range scalar arguments, wrong arity and missing functions
fail explicitly. Selection, function type, arity and scalar input validation use
the component's uninstantiated export metadata before creating guest instances;
invalid requests therefore cannot run Runtime initializers. With valid requests,
initializer failures still fail the command. Explicit invocation of a function named `run` accepts typed
parameters; ordinary numeric results print and are not process exit statuses.
Default command argv remains a separate path. Async/composite invocation and the
official command-world workflow remain unfinished. Scalar argument parsing also
works for externally supplied components; this does not extend the AOT adapter's
supported WIT types.

Three command/artifact regressions pass. Actual CLI compilation and invocation
cover compiled macros, dependencies, versioned interfaces, mixed scalar values,
once-only initializers, fresh Stores and GC. Selection/mapping failures preserve
prior output; Runtime throw compiles successfully and instantiation preserves
first payload17. Against the previous runner, malformed s32 input actually
succeeded and printed zero; the new runner rejects it. Fifteen affected existing
CLI tests, Python118 and Java-free byte-exact image reproduction/bootstrap4 pass.
CLI-only changes leave compiler fingerprints and bootstrap images unchanged.
Independent review, required unfiltered baseline and final-head CI are still
pending for this increment. This does not complete M3 or retire the evaluator.

## Namespace entrypoints

`suss compile -n app.core -w wit --wit-world api-world --src src
--export 'test:app/api@1.2.3#calculate=app.core/calculate' -o app.wasm`
uses canonical namespace lookup across `.sus`, `.cljs` and `.cljc` files. The
default source directory is `src`; repeated roots naming the same physical file
are deduplicated, while distinct matching sources fail as ambiguous. Source
conditional selection follows the portable ClojureScript branch. The leading
namespace must match the requested identity before a Macro session is created.
Validation and compilation consume the same immutable text and selected forms,
using the dependency loader's header grammar and declaration matching. Combining
`--namespace` with a positional file or `--main` is an explicit error.

Three executing command/component regressions pass. A macro imported from a
separate namespace and a dependency shared across Macro and Runtime phases
preserve once-only effects. Typed interface calls remain correct after GC in two
fresh Stores. Missing/wrong declarations, missing/ambiguous source and conflicting
entry modes preserve prior output. Runtime throw compiles successfully; actual
instantiation independently decodes first17 rather than later99 in fresh Stores.
The controlled previous-code namespace regression fails. Both phase images have
been regenerated for the compiler helper and reproduce byte-for-byte without
Java; bootstrap4 passes. Independent review, unfiltered full baseline and exact
final-head CI remain pending for this increment. Explicit export mappings remain
required; project/main/component-host migration and evaluator retirement are open.

Independent namespace review also rejects missing `--wit` before project routing
and rejects project-only `--world`/`--config` options in namespace mode. Actual
before regressions exposed legacy project fallback and ignored selection options;
all four namespace checks and four parent file checks pass after the guards.
Required full baseline and exact final-head CI remain pending.


## Compilation fuel

All native `suss compile` modes (file, namespace, main and project) accept
`--compile-fuel N`. For example:

```sh
suss compile app.sus -w api.wit --compile-fuel 10000000000 -o app.wasm
```

Omitting the option retains the default allowance of 1,000,000,000 units (#967).
An explicit zero is honored. The override configures the existing Macro Session
before selected-source preparation, covering its accounted reader/HIR/IR and
macro work; nested work consumes the same cumulative operation budget. Each
project world retains its own compilation session. This is not a whole-build
aggregate budget or a bound on native file/WIT parsing, JIT time or process memory.
It does not change the generated component's Runtime execution limits.

Deferred builds charge the original graph verification and cache-key work
during source preparation, even on a cache hit. When linking rewrites a unit,
additional lowering, verification and cache-key work draw from the allowance
remaining after the request finishes preparing its sources. The entry and
its dependencies share that balance. An explicit unpruned build reuses the
original key.

Library callers can set `AotOptions::compile_fuel` for file/namespace compilation,
or use `compile_main_with_compile_fuel` and `compile_project_with_compile_fuel`.
Existing default wrappers preserve their prior behavior. Exhaustive `AotOptions`
struct literals must supply the new optional field or use `..Default::default()`.

## Runtime reachability

Browser WIT worlds specialize the Runtime image by default. Ordinary WIT
component builds default to the full image. Set `SUSS_AOT_CORE=pruned` or
`SUSS_AOT_CORE=full` for a CLI build, or set `AotOptions.prune_core` for a
Rust invocation. The CLI includes this choice in its build request alongside
the selected world and mappings. The input manifest tracks changes in project
configuration, WIT and transitive sources. The policy operates independently
of Binaryen. Command builds, standalone sessions and Macro images are unchanged.

After preparation, the assembler checks that the first fragment is the
verified Runtime image. It lowers a private copy of the same bootstrap catalog
with the original core source and import manifest. It never evaluates source
to discover which paths were taken. The resulting image has its own verified
body digest. No application-specific state enters the shipped catalog.

* WIT bindings and every import of the application, dependency and generated
  schema modules are roots. This covers callbacks even when no ordinary
  source call reaches them. Application code and its initializers stay intact.
* The compiler follows SSA operands, captures, all methods and continuations,
  variadic rest classes, binding cell identities and writes to direct-link
  slots until no new dependencies remain. It keeps control flow, reads that
  can throw, calls, dynamic operations and writes to uncertain receivers.
* Installing a method on a fresh private class or a property on a fresh
  closure depends on that owner. Any use of the owner retains every such
  installation. The pass makes no receiver prediction for indirect calls.
  It keeps native registration and extensions through existing cells.
* Surviving operations keep their original order. The assembler exports
  direct links across module boundaries and allocates the union of referenced
  cells once per instance. The separate bindings module also supplies its
  required intrinsic and scheduler cells.

This conservatively retains some entire families, including those reachable
only from protocol implementations. The shared low-level runtime, scheduler
and user-defined functions are outside the scope of this pass.

### Whole-program source linking

Use `--tree-shake` on `suss compile` to link source definitions together
before pruning core. This works independently of Binaryen. It applies to
file, namespace, command and project compilation. Without an explicit
selection, the existing browser and component core policies still apply.

```sh
suss compile -n app.core -w api.wit --tree-shake -o app.wasm
suss compile --main app.core --keep-var handlers/on-event --keep-ns plugins -o app.wasm
```

* Repeat `--keep-var ns/name` to retain named Runtime Vars and their
  dependencies. Use canonical names, not aliases local to the caller.
* Repeat `--keep-ns ns` to retain all Runtime definitions in a namespace,
  including private helpers. Additional namespaces load after the selected
  sources, in sorted root order with dependencies first. The ordinary Runtime
  loader resolves them using the project's source paths. Keeping a Var does
  not expose it as a WIT export.
* Either retention option implies tree-shaking. `--no-tree-shake` disables
  both source and core pruning and conflicts with manual retention. Explicit
  choices override the default browser policy and `SUSS_AOT_CORE`.
* Rust callers use `portable::aot::LinkOptions` through `AotOptions.link`,
  `compile_main_with_link_options` or `compile_project_with_link_options`.
  Exhaustive `AotOptions` literals need the new field.

The compiler analyzes all active source forms and verifies the lowered
Runtime code before linking. It follows references from the selected world,
ordered initialization and opaque adapter schemas through binding cells,
direct-link slots, closure bodies and continuations. A function that is only
called by other dead functions can disappear along with its imports. The
ordered loader discards initializer results, so a trailing definition is not
implicitly exported. Calls, possible exceptions, namespace publication and
mutations through unknown receivers are retained in their original order.
Unused definitions initialized with collection literals, `extend-type` on a
named type, multimethods with their `defmethod` bodies and native protocol
markers are currently retained too.
Surviving code receives a new artifact digest with its original source and
macro provenance.

Closed synchronous WIT worlds can omit scheduler initialization and unused
intrinsic bindings. Imports, async exports, resource plans and surviving
scheduler requests keep the full scheduler. Incremental sessions, Macro
execution and the shared bootstrap image stay unchanged. Source declarations
may still contribute namespace metadata when their implementations disappear.

Use `--link-report` to emit a JSON object on stderr after a successful build.
Use repeated `--why-kept ns/name` to restrict the report to specific Vars.
Queries do not load libraries or keep definitions. Either flag enables linking
by default, conflicts with `--no-tree-shake` or `:tree-shake false` and bypasses the build cache so the compiler
can trace the actual graph.

Each entry in `links` reports pre-optimization bootstrap and source fragment
bytes, mapped roots and publication decisions. Direct links and Var cells can
have different decisions for the same name. A retained publication has one
path from a root, with source byte ranges and the original unit and value
indices. A removed publication has reason `removed`. A query without a matching
publication has no definition entry. Bootstrap paths stop at the importing
module boundary. Initializer roots include operations whose effects are unknown.

The report's `source_registrations` counts retained and removed initializer
instructions for dispatchers, protocol and Object methods, and markers.
These are static counts for source units. A branch may skip an installation
at runtime, and a closure can install additional methods when called.

Native extensions attach to the protocol's original method wrapper. A
reachable wrapper keeps every matching extension in source order, including
replacements and fallback methods. The linker can discard a native method
on an unreachable wrapper when the compiler has proved the dispatch table
was initialized unconditionally. It preserves protocol membership markers,
uncertain mutations and ordinary registration calls such as `defmethod`.
Passing an implementation to such a call keeps the implementation alive.

For standalone Runtime modules, the linker follows the assembled modules'
Runtime imports, component aliases, global function references, direct calls,
tail calls and function references. It renumbers surviving Runtime functions
and validates the component again. The recursive types, globals, exception
tag, memory and numeric data stay shared. Profiling builds with
`SUSS_FUNCTION_NAMES=1` retain the full Runtime so names remain accurate.
Merged builds use Binaryen for low-level function elimination.

The report's `component` object describes the final Wasm before browser
packaging. It lists outer imports and exports, including interface names,
and reports the byte count for each top-level core module in order. The
remaining bytes are counted once in `other_bytes`. A fixed contract can
require an import even if no live Suss call uses it. Retention flags do
not select providers, change host grants or authorize calls.

An explicit `--no-tree-shake` build prepares the same ordered Runtime units
and emits all of them before adapter assembly, without the reachability pass.
Omitting the option and all roots preserves the previous immediate emission
path. Macro expansion and analysis still run before fragment cache lookup.
Only verified emission is reusable, keyed by the selected forms, origin,
compiler and ABI, phase, dependencies and resulting IR. A changed keep set
invalidates the final build and can still reuse unaffected fragments.
