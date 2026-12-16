# Public compiler pipeline migration

The native `Compiler::compile(source, wit)` entry now uses the compiled source
macro host and portable AOT pipeline. It resolves one unambiguous WIT world and
checks implemented adapter capabilities before any Macro-phase execution. It
prepares source and dependencies using the default `src` search path, infers
unambiguous freestanding `^:export` mappings, and validates component assembly.
Runtime initializers execute only when the component is instantiated.

Macros receive the same actual lexical `&env` data as the native session. Ordinary
`defn` executes as a compiled macro in the isolated Macro Store. Its adaptation
preserves docs, attribute precedence and argument lists, and uses existing native
function lowering for fixed and variadic signatures. Core aliases, lexical
shadowing, core exclusions and user-defined macro precedence have executing coverage. Source attribution, hashes, adaptations and
the distributed EPL text are recorded in
[the provenance record](../compatibility/compiled-defn-provenance.json).
Complete portable `defn` and analyzer-schema acceptance remain open.

The public component regressions independently decode typed scalar results,
retain atom state across calls and GC, and inspect the actual language exception
payload from a deferred throwing initializer. Deep loop and function recurrence
execute at least100000 iterations under an explicit2MiB Wasm stack limit, with
simultaneous argument swapping and bounded fuel per call. Scalar async exports
execute through the canonical async adapter. This does not establish source
suspension, rooted continuations or cancellation during pending I/O.

Unsupported WIT shapes produce named capability diagnostics before effectful
macros run. Mapping and component failures retain separate error categories.
Pure components have no hidden printing import. Generic WIT adapters remain M5
work; unsupported shapes are still tested explicitly. Wasm-host macro execution
for this public entry is reported unsupported rather than invoking a fallback.

The native `Compiler::compile_for_main(source, namespace)` now uses shared
compiled command preparation. It validates the requested leading namespace
before executing macros and resolves dependencies from `src`. File-mode command
compilation delegates to the same internal helper while retaining its source
path. The artifact exports the official asynchronous `wasi:cli/run@0.3.1`
function and imports the reachable environment/exit capabilities. `-main`
receives only user argument strings. Normal values, including numbers, false,
nil and NaN, complete successfully; uncaught exceptions fail. Explicit exit
uses the checked u8 status policy, with invalid statuses catchable as language
errors. Runtime initialization remains deferred to artifact instantiation.

`compile_for_main_with_compile_fuel(source, namespace, allowance)` configures
compilation independently: `None` keeps the default, and `Some(0)` is explicit.
Namespace validation still precedes Macro execution. The option does not change
Runtime execution limits; `compile_for_main` continues to use the default.

File callers can use `compile_files_with_compile_fuel(source_path, wit_path,
allowance)` while retaining filename provenance, typed I/O/WIT errors and
preflight validation before Macro execution. Uncached expression callers can use
`compile_expr_with_compile_fuel(source, allowance)`. Both accept `None` for the
default and `Some(0)` for explicit zero; `compile_files` and
`compile_expr_with_info` keep their original defaults. Returned components and
expression artifacts still initialize Runtime state only when executed.

Seven new command regressions execute the public library output, covering real
lexical macro data, ordered empty/Unicode arguments, phase capability isolation,
normal and explicit exit behavior, retained state across repeated typed calls
and GC, and independently decoded initializer exception payload42. Six failed
on the unchanged parent and pass on the replacement; the phase-isolation test
already passed. Existing typed and CLI command fixtures also pass. Independent
review, the full baseline and final-head CI remain required for this increment.

The file/project increment routes native `Compiler::compile_files`,
`Compiler::compile_with_namespaces` and `Compiler::compile_project` through the
same compiled source preparation and portable AOT assembly. File origins and
configured namespace search paths are retained. Project selection uses the
configured WIT world and explicit export mappings and returns artifacts without
publishing them. Published dependency loading remains unsupported and is
diagnosed rather than silently ignored. Typed I/O, parse, WIT, capability,
mapping and assembly errors are preserved at the public library boundary.

All nine final file/project regressions fail on the unchanged reviewed parent
and pass on the replacement. The unsupported-type fixture uses
list<map<string,u32>> because list<u32> is now supported. They cover
actual typed exports in fresh Stores, retained atom effects across calls and GC,
source macro origins and lexical data, namespace dependencies, project selection,
diagnostic ordering and decoded initializer exception payloads. Both bootstrap
pairs regenerate and reproduce byte-exact without Java/Node; all four bootstrap
tests pass.

All thirty existing component tests now pass, including a new file-compiled
exact-integer execution regression covering endpoints, values beyond2^53,
low-word carries, signed overflow and GC. Fixtures use the accepted tagged-option
and exact-integer contracts, canonical namespace paths, declarations and typed
catch syntax; original host assertions remain. Earlier adapter and fixture
failures are recorded in [archived execution notes][execution-archive]. Independent review, the full workspace
baseline and final-head CI remain required for this increment.

Independent file/project review found two existing full-baseline regressions:
ordinary recursive file exports exhausted the stack, and the retained `mod`
dependency was absent. Eligible calls now tail-transfer their already evaluated
callee/arguments through the shared invocation and closure dispatch paths. New
file tests execute 100,000 ordinary tail calls, retain outer and per-frame finally
cleanup, and observe a live redefinition through a captured old function.
The pinned two-argument `mod` algorithm/docstring is retained with a hash-bound
bootstrap patch and EPL source provenance; negative divisors, fractions and signed
zero execute correctly. The original 320 `compile_expr` assertions and its 12
manual ignores now pass unchanged; all 30 component, 12 file/project and 12 public
pipeline tests pass. The initial failed full baseline remains recorded; the
replacement full baseline and final-head CI are still required.

Expression and cache entry points still use prototype paths. Production
evaluator retirement is incomplete, including the component-target CLI route.
Issues #12–#15 and M3 remain open. Each increment requires independent review,
the unfiltered workspace baseline and final reviewed-head CI before readiness.

Focused commands:

```sh
cargo test --locked -p suss-compile --test pipeline -- public_compiled_pipeline:: --test-threads=2
cargo test --locked -p suss-compile --test portable -- toolchain_profile:: --test-threads=2
cargo test --locked -p suss-compile --test portable -- portable_command:: --test-threads=2
cargo test --locked -p suss-cli --test cli_misc -- public_compiled_command:: --test-threads=2
cargo test --locked -p suss-cli --test cli_compiled -- compiled_official_command:: --test-threads=2
cargo test --locked -p suss-compile --test pipeline -- public_compiled_files:: --test-threads=2
sh scripts/verify-bootstrap.sh
```

[Archived execution notes][execution-archive] record actual failures and terminal results. Next migrate the
remaining public artifact boundaries while preserving executing value assertions,
then remove the production evaluator and complete pending-I/O lifecycle and
live-memory accounting. No issue closure follows from these focused tests.

[execution-archive]: https://github.com/bobby/suss/blob/915be2fb1b8892b99a830d15bdf8a405e479c5f6/docs/roadmap/handoff.md
