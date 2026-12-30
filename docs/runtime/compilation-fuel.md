# Compilation fuel boundaries

This describes the compiled Macro/Runtime preparation pipeline.
Fuel is a work allowance, not a CPU-time, memory or whole-compilation cost measure.

## Inspecting compiled expansion

Use `suss_compile::portable::expansion::Expansion` on the native host.
`Expansion::default().inspect_file(path, roots)` prepares a source file with
the AOT pipeline. `Expansion::default().inspect_input(&mut session, source,
&mut macros)` uses the live REPL environment with script-style top-level
ordering. Both return a trace of successful transformer calls. Each entry
contains the resolved namespace and name, caller data, expansion and available
source path and position. Calls appear as results become available. Generated
forms can have synthetic spans. The trace covers compiled transformers,
including those used to prepare dependencies. It omits primitive syntax
handled directly by the analyzer.

The analyzer resolves the call at its lexical position before invoking the
transformer. This preserves shadowing, `&env`, `&form`, metadata, declaration
order and nested expansion. Macro definitions still compile through the
shared pipeline. Inspection prepares Runtime fragments without instantiating
them. A REPL inspection discards staged declarations. Existing transformer
effects can still happen, so inspecting and then evaluating the same source
are **two** operations. To execute once, use ordinary evaluation or compilation.

## Limiting transformer work

```sh
suss --expansion-fuel 1000000 compile -m app.core -o app.wasm
suss --expansion-fuel 1000000 repl --compile-fuel 10000000
```

The global flag goes before the command. The limit covers one build (including
its selected worlds), or one complete interactive input. It survives REPL
reset. Omitting it leaves the existing compilation allowance in force.
Transformer definition and code generation spend compilation fuel. A project's
directory does not change the amount (#914). A script given by a longer path can
spend slightly more, since macros can read that path. Invoking a
transformer, preparing its arguments, realizing and decoding its result and
copying inspection data also spend the expansion allowance. That allowance
can tighten the parent budget. It can never replenish it. Runtime evaluation
retains its separate allowance.

For the same control in Rust, wrap the synchronous operation with
`Expansion::limited(fuel).run(|| ...)`, or use a limited operation directly
for inspection. Obtain `cancellation()` before consuming the operation.
The handle's `cancel()` requests interruption of an active transformer or
prevents entry to the next one. Cancellation is cooperative at existing host
checks and guest epochs. It cannot interrupt arbitrary Rust or blocking host
code. A handle belongs to one operation and cannot target a later input.

An explicit operation bypasses whole-build output reuse. The compiler still
uses its artifact cache **after** analysis, keyed by compiler, ABI, phase,
source, dependencies and lowering inputs. Reusing emitted bytes cannot skip
transformer effects or their fuel checks. An inspection trace is owned by
the caller and can retain additional copies of source data.

See [compiler memory admission](compiler-memory.md) for separate byte and guest heap controls.

## Request boundaries

An outer [`ExpansionRequest`](../../crates/suss-compile/src/portable/mod.rs)
opens the compilation Macro Session's operation scope. Nested expansion requests,
recursive macro calls, transport helpers and result decoding consume the same
remaining Store fuel. They do not replenish it. Only a new outer operation starts
its configured allowance; RAII guards retire scopes on success, failure and unwind.
See [`Session::budget` and operation scopes](../../crates/suss-compile/src/portable/session/mod.rs).

`Session::eval_with_macros` opens a request before its metered reader, source
handling and preparation of the supplied fragment. Multiple macro calls within
that fragment share its compilation allowance. Evaluation of the prepared result
uses the caller Session's own operation budget.

AOT has a different initial boundary. Its
[`read_script_forms`](../../crates/suss-compile/src/portable/session/repl.rs) native parse
and conditional selection occur before the staged compilation budget.
`prepare_script_compiled_batch` then prepares top-level forms through logical
requests, including source macro definitions. The compilation allowance applies per request. The optional expansion limit spans requests. Separate selected project worlds retain
separate compilation Sessions. Formatting/display can also have its own scope.

[`CompiledMacros::define` and `load_source_namespace`](../../crates/suss-compile/src/portable/macros/host.rs)
establish their own outer guards and charge their metered source/reader work.
When called inside an already active request, their nested guards do not refill.

## Accounted expansion work

The Macro Store allowance covers the metered preparation paths for forms,
analysis/lowering and artifact generation, together with:

- Caller provenance, quotation of `&form`, the `&env` analysis graph and explicit
  argument transport. Proven-unobserved implicit inputs may use the existing nil
  fast paths; this does not authorize dropping observable metadata or arguments.
- Guest constructors/helpers and the transformer invocation through Wasmtime fuel.
- Definition scans for `&env` and `&form` observation, including node visits,
  temporary reference storage and symbol comparisons, before replacement
  evaluation and publication. Their host debits also check cancellation.
- Expanded-result realization and decoding, including captured lazy-sequence
  realization calls on that same Store. This is not a fresh budget per lazy node.
- Explicit conservative host charges for selected visits, byte/element reads,
  copies, allocation work, comparisons and validation. Charges are work units,
  not measured nanoseconds, and do not imply every Rust operation is metered.

See [compiled transformer invocation](../../crates/suss-compile/src/portable/macros/host/transformer.rs),
[`FormBridge` decoding](../../crates/suss-compile/src/portable/macros/data.rs) and
[`consume_host_work`](../../crates/suss-compile/src/portable/session/mod.rs).

## Exhaustion, cancellation and publication

Host debits check the Session interrupt flag and subtract from the active Store;
Wasm execution also observes fuel and epoch interruption. A request received while
idle is cleared when the next operation starts. This is not a deadline for native
work between checks. Nested failures do not silently obtain replacement fuel.

Macro expansion failures report the source call span and the reached stage,
including invocation or expanded-result transport. Preparation failures prevent
publication of the pending caller fragment; AOT writes output only after successful
compilation. Staged macro bindings have explicit restoration paths. Already executed
Macro effects are retained, not rolled back. A later operation can recover with the
same configured allowance. These are not atomic-filesystem or general effect-rollback
promises. See [staging](../../crates/suss-compile/src/portable/session/repl.rs) and
[AOT preparation](../../crates/suss-compile/src/portable/aot/driver.rs).

## Defaults, configuration and limits

Source files, `-e` and builds compile with a default limit of 1,000,000,000 units
per input (#967). A one-line function typically needs 100,000 to 300,000, and a macro
that never returns stops after about a second. `-e` evaluates with a limit of
10,000,000. The REPL and source files have no default evaluation limit, and the
REPL has no compilation limit. A session that Rust code embeds keeps 10,000,000
for both. REPL `--fuel`
sets both; explicit `--compile-fuel` overrides compilation independently of flag
order. AOT `compile --compile-fuel` configures source compilation, not subsequent
artifact execution. See [compiled REPL configuration](compiled-repl.md).

Native library callers can use `Compiler::compile_with_compile_fuel`,
`compile_files_with_compile_fuel`, `compile_for_main_with_compile_fuel`,
`compile_expr_with_compile_fuel`, `prepare_expression_with_compile_fuel` and
`compile_expr_cached_with_compile_fuel` with an `Option<u64>` allowance.
`None` preserves the default; `Some(0)` is an explicit zero allowance.
The original methods keep their defaults. These options do not configure the
Runtime Store that executes the returned component or expression artifact.

Selected semantic tests use a shared 10B compilation allowance so their complete
programs can execute. Caller Runtime allowances, dedicated exhaustion/IRQ tests
and default-fit controls are retained. This is calibration, not a performance win
or proof that every corpus fits. See [test policy and exact selection](compilation-test-fuel.md).

Native file/WIT I/O and parsing, engine JIT work and initial core/bridge setup are
not all covered by this source-request allowance. Declaration provenance is hashed
as a metered stream of the original Form/source/path bytes before publishing the
new definition; host-debit failures retain typed errors and declaration context.
Not every Rust operation has a separate debit, so this remains a performed-work
model rather than a complete native-instruction or whole-compiler bound.

Fuel also does not bound process memory, retained objects, total stack growth or
allocation failure. Decoder `stacker::maybe_grow` calls provide stack-growth
mechanics, not a whole-process stack/OOM guarantee. Checked representation/ABI,
cycle, overflow, malformed-data, provenance and foreign-owner guards remain
separate correctness requirements. Increasing fuel does not repair those failures.
