# Pending ordinary WIT data

The Rust `portable_aot::compile_file_with_options` API compiles a source file
with explicitly mapped asynchronous callable imports and callable exports, selected as
world functions or interface members. Map every selected callable import to a
distinct qualified Runtime source var. Multiple members, provider instances and
aliases of one provider retain separate bindings. A host
operation may suspend; source `await` resumes through compiled continuations.
Arguments and results use the [native WIT mappings](wit-values.md), including
exact integers, Unicode strings, records, tuples, enums, flags, nested variants,
options, results, maps and fixed lists.

Owned-resource async exports also select this continuation pipeline when no
async imports exist. Their source functions return task futures; type-only
resource providers and synchronous resource mappings retain the shared carrier
and Runtime initialization seals. See the [owned resource API](wit-resources.md)
for explicit return ownership, the standalone test command and qualified evidence.
Worlds without owned async exports and without async imports retain their existing route.

For example, the executing packet fixture selects:

```wit
package test:async-data;
world api {
  record packet {
    wide: u64,
    signed: s64,
    label: string,
    points: list<u64>,
    maybe: option<tuple<u64,string>>,
  }
  import exchange: async func(value:packet, fail:bool)->result<packet,string>;
  export run: async func(value:packet, fail:bool)->result<packet,string>;
}
```

With v2 the source uses record updates and explicit Result handling across suspension.

```clojure
(ns app (:require [host] [suss.async] [suss.wit.v2] [suss.result :as result])
  (:require-macros [suss.async :refer [future await]]))
(defn run [packet fail]
  (future
    (let [request (assoc packet :wide (+' (:wide packet) 1)
                               :signed (+' (:signed packet) 1))
          result (await (host/exchange request fail))]
      (if (result/ok? result)
        (let [reply (result/unwrap! result)]
          (result/ok (assoc reply :label (str (:label reply) "|source")
                            :points (conj (:points reply) 9007199254740993))))
        result))))
```

Use `AotOptions` with
`exports: vec![("run".into(), Symbol::namespaced("app", "run"))]` and
`async_imports: vec![AsyncImportMapping { wit_name: "exchange".into(), source:
Symbol::namespaced("host", "exchange") }]`. Pass the source path, WIT path,
`Some("api")`, source paths and these options to `compile_file_with_options`.
The host supplies the selected `exchange` function. The mapping does not grant
host authority to Macro code or allow a mapped namespace to hide a source
module. Import mappings using `suss.core`, `cljs.core` or `clojure.core` are
rejected before user Macro preparation. Initializers run once, in prepared source
order.

Interface paths use the same explicit `instance#function` spelling as synchronous
imports. For `import wire: operations` and `export service: public`, map
`wire#exchange` to `host/exchange` and `service#run` to `app/run`. A canonical
package/interface key retains its version, for example
`example:api/operations@1.0.0#exchange`. The generated component imports/exports
those actual instances, including declared named data types and canonical `use`
dependencies; it does not flatten their functions into root exports. Schema-only
interfaces can accompany the callable imports and exports. Every selected callable must
still have its explicit mapping, and unsupported selected declarations reject
before source macros run. `@external-id` metadata on world functions, imported or
exported interfaces and their members is preserved. Public names remain the
selected WIT names, so source mappings and native name lookups retain the same
paths. External IDs carry host-defined metadata; explicit mappings select the
resolved WIT names.

Import and export signatures may differ, including zero arguments and void results.
Canonical parameter and `task.return` layouts use the pinned resolver's flat
limits and indirect records. Arguments are projected and validated before
canonical transfer allocation. Transfer storage stays owned until the canonical
terminal acknowledgment; a cancelled, unwritten result frame is not read as
returned data. A typed `result::err` is an ordinary source value. Cancelling an
already resolved completion leaves its result unchanged.

Operations on different imported functions or providers may be pending inside one
exported invocation, including opposite completion orders. The current transport
bounds outstanding operations to 64 per callable import. Native-host GC controls retain both continuations and exact
data. A rejected later argument, invalid nested value or wrong arity never enters
the import-frame allocator or provider; source argument effects retain their
normal order. Calling an async import from an initializer raises a catchable
source authority error before allocation or provider effects. Mapped import roots cannot be replaced while Runtime initializers run. A direct
`set!`, a helper performing the write, or public `alter-var-root` raises the catchable
language error `Mapped host import cannot be replaced during initialization`;
each native callable stays installed, including imports from other provider instances. Literal definitions of mapped import Vars
reject during source preparation, before their initializer or later user Macro
expansion. After successful initialization, ordinary invocation-time `set!` and
`with-redefs` use normal Var behavior, including scope restoration. Initializers
are not replayed by subsequent invocations. Typed host errors remain normal values
and execute source `finally`; unexpected provider faults escape source handlers
and require consuming their failed Store without retry.

The experimental mixed route also accepts synchronous mappings in `AotOptions.imports`
alongside `async_imports`. A synchronous mapped var returns its ordinary boundary
value; an async mapped var returns a source future. Synchronous imports are
installed after Runtime core and before user initialization, so initializers can
call them. Their roots are protected until initialization finishes, just like
async import roots. The executing root-function fixture calls a synchronous tuple
function during initialization and before/after two pending async functions,
including both completion orders, exact u64/Unicode values and live GC. Run it
with `cargo +stable test --locked -p suss-compile --test aot_wit -- compiled_wit_mixed_imports:: --test-threads=2`.
Mixed root functions, members of one selected interface, mixed root/interface
calls, canonical versioned providers and repeated aliases have executing native
coverage. Map synchronous members in `imports` and asynchronous members in
`async_imports` using the same `instance#function` paths. Supply every selected
member, even when source does not invoke it. Each mapped cell is protected during
initialization and supports ordinary invocation-time rebinding afterward. Public
names and `implements`/external-ID metadata remain attached to the selected
interfaces/functions, including an interface export. The source-qualified initial
and path captures are `mixed-imports-initial-assembly/` and
`mixed-imports-selected-paths/`. Nested record/list/option/result calls also
execute10,000varied scopes in each original and observed component, including
exact integers, typed sync/async errors, source exceptions, pending cancellation,
settled-cancellation no-ops, awaited async cleanup followed by synchronous cleanup
and once-only initialization. Observed retirement checks cover canonical memory,
operation roots, bounded slots and driver state. That capture is
`mixed-imports-composite-retirement/`. The unmodified locked WASI0.3.1 monotonic-clock and random interfaces also
execute through explicit generic mappings, with all selected functions/type
aliases retained. This exercises four synchronous and two pending asynchronous
members, zero arguments/void results, canonical version/use identities and both
completion orders. The native fixture uses a monotonic virtual clock and OS
randomness; no automatic capability-name route supplies these calls. Its
source-qualified capture is `mixed-imports-wasi-counter-capture-fixed/`. All ordinary scalar and composite shapes also execute through mixed synchronous
and asynchronous calls with independently checked native arguments/results,
including floats, characters, flags, variants, maps, fixed lists and nested
options/results. Pinned-resolver assertions require indirect argument and return
layouts. Zero-argument/void synchronous initialization runs once; pending and
immediate async results retire all observed state. The capture is
`mixed-imports-all-shapes-abi-kind-fixed/`. Mixed cleanup also has an executing
Returned/source-cancellation ordering control: synchronous calls run before and
after awaited async cleanup, while the real returned payload retires and source
remains cancelled. Its source-qualified capture is
`mixed-imports-returned-receipt-order-fixed/`; validated predecessors and the
test-only compiled-source ordering wrapper are separately qualified. An actual canonical event6 caller also drains synchronous calls around awaited
async cleanup before cancellation acknowledgment, with dynamic data, GC and
native operation disposal. Its capture is `mixed-imports-canonical-event6/`;
validated predecessors, the explicit test-only witness and nested execution are
qualified separately. Complete source mapping/phase checks are retained in
`mixed-imports-current-authority-diagnostic-fixed/`. Real shared allocator and
async-frame counters compare invalid calls against identical export controls in
`mixed-imports-allocation-export-control/`. Native/VM error controls, including
synchronous errors in the source body and cleanup, retain exact call/drop prefixes
and consume failed Stores in `mixed-imports-native-vm-errors/`; an error during an
already running finally preserves its earlier legitimate effects. Full affected
and workspace verification remain separate gates.

Multiple async exports and
ordinary synchronous exports share the same source environment and initialization.
Calls to the same or different async exports may overlap after suspension; a sync
export may run between those suspensions. The executing scalar fixture checks
both completion orders, shared source globals, live GC and native operation drops
(`export-groups-initial/`). Rich interface/use/alias exports also execute exact
u64/s64/Unicode/nested values, per-task bindings, typed errors, source-caught
exceptions and once-only finally effects, with synchronous rich-data exports
between suspensions. `export-groups-rich-runtime-configured/` retains the complete
eight-test target with an explicit 16-scope override per rich variant. The separate
`export-groups-rich-stress/` capture executes 10,000 varied overlapping scopes in
each original/observed variant (80,000 native primary calls total), with canonical
allocations, operation roots and invocation roots returning to baseline after
every observed scope. That command selects only the two rich tests. Its nine
fresh failed Stores release four pending native owners each after an unexpected
native or actual returned-data-free VM error, without source recovery, replay or
diagnostic Wasm reentry. Compiled immutable components may be reused, while every
fatal case uses a fresh Store. The current context registry and each import
journal have 64 slots; exhausted capacity and invocation-key exhaustion trap.
Actual canonical event6 cancellation also isolates one of two pending exports,
including cancellation during already-awaited cleanup. Original and observed
variants execute same/different export calls, require target cleanup/drop before
acknowledgment and keep the sibling pending until observation; its later exact
result retires all observed state. That focused capture is
`export-canonical-pair-concurrent-observers/`; its test-only canonical callers
contain the exact generated callees. Observation uses the concurrent API after
suspension rather than reentry from a synchronous native callback. Source
cancellation of an owned child may be caught by its source caller and returned
as a typed result; it cancels only that call's work and drains awaited cleanup
while its sibling export remains pending. `export-source-cancel-stress/` executes
10,000 varied pair scopes per original/observed variant, with 100,000 native
owner drops and zero retired allocations/operation/driver roots at 192 slots.
The fairness fixture uses native futures that are Ready on their first poll:
completed sibling I/O resumes after one call during bursts of 64, 257 and 4,096
calls in both variants. It also diagnoses synchronous API reentry before guest
entry, preserves successful source reentry calls and retires all observed state.
The executing capture is `export-fairness-scaled-fuel/`; a prior too-small fixed
fuel budget remains recorded as a failure, separately from the successful repair.

An uncaught failed or cancelled exported root cannot supply an ordinary WIT
payload. Its fatal boundary consumes the entire Store, including unrelated
pending native operations; do not reenter that Store to retry or inspect guest
state. Catch source cancellation and return a declared typed result when the
caller needs an ordinary value. [Canonical task.cancel](https://github.com/WebAssembly/component-model/blob/main/design/mvp/canonical-abi/definitions.py)
is an acknowledgment of a delivered caller cancellation request, not a way for
an ordinary u32 export to send unsolicited cancellation. The source-root negative
fixture retains cleanup/drop and failed-Store evidence; its initially incorrect
positive expectation remains recorded.

An independent pinned wit-bindgen Rust consumer executes the mixed export
surface through generated asynchronous bindings: two calls to the same or
different Suss exports remain pending while an ordinary synchronous export reads
shared source state. Both genuine native completion orders, once-only
initialization, exact results, live GC, native disposal and observed retirement
execute in original/observed compositions. Each composition contains the exact
Rust consumer and exact generated Suss component; the native test gate belongs
only to the caller world. The capture is `export-rust-consumer-execution-initial/`.
The checked component and source manifest are exercised by the normal integration
target, with no rebuild of the Rust Wasm guest required. Rebuild instructions are
in [the fixture README](../../tests/fixtures/wit-export-consumer-rust/README.md).
All ordinary boundary value kinds also execute through concurrent exports,
including maps, fixed lists, nested options/results, exact wide integers and
Unicode. Mixed export worlds support indirect record arguments/results, zero
arguments, void asynchronous results and distinct multi-argument signatures;
a synchronous indirect export can run while asynchronous calls remain pending.
The capture is `export-shapes-initial/`.

Root functions may coexist with multiple exported instances of a versioned
interface. External IDs, `implements` identities and member Sync/Async kinds
remain attached to their selected public paths. Source mapping option order does
not change those paths. Rebinding a source function Var affects later calls
through either alias; suspended continuations retain their original captures,
and restoration affects subsequent calls. `export-metadata-initial/` executes
these cases with five calls pending simultaneously.

Source import arguments are evaluated once in order and checked completely
before transfer allocations or provider effects. Earlier/later, nested and arity
failures remain catchable source errors while a sibling export keeps real native
I/O pending. Actual allocator/import-frame counters compare invalid calls with
identical export-only controls and valid transfers, with source order and final
retirement checked. The capture is `export-argument-guards-initial/`; its counted
variant modifies only the real allocator and selected import codec, leaving all
original instructions unchanged except four counter instructions at entry.
These allocation counts qualify the fixture rather than an API allocation or
zero-copy guarantee. Broader bidirectional Rust lifetime/memory obligations
retain separate acceptance criteria. Worlds whose exports are all synchronous also initialize
once and retain selected pending imports; a direct pending-import call from a
synchronous export rejects before provider effects. The executing capture is
`export-sync-only-initial/`. See [resource handles](wit-resources.md) and
[error contexts](wit-error-contexts.md) for their distinct lifetime rules.
See [typed futures](wit-futures.md) and [typed streams](wit-streams.md)
for the public reader and writer APIs. These use unoptimized file AOT. Source pending cancellation has executing retirement
coverage. A controlled Returned-receipt race invokes compiled source cancellation
before the production callback: the source completion stays cancelled while the
returned dynamic payload is freed. Its normal-callback control returns the data.
A canonical event-6 caller also exercises dynamic body/finally data, pending-child
cleanup, GC and operation disposal before cancellation acknowledgment. These
controls retain the original source/runtime/codec/bridge core modules unchanged.
Unexpected engine/canonical faults quarantine the invocation and require Store
retirement; they are not catchable source errors and must not trigger replay of
uncertain calls or frees. An executing fault-injection control traps immediately
after recursive returned-data cleanup, verifies the VM fault in the generated
codec, and consumes the Store without entering source catch/finally or retrying
cleanup. Its original and observation-only controls complete normally. A selected
`error-context` declaration enables its runtime bindings even when unused.
Unsupported future and stream payloads fail before source macros run.

Run the complete mixed-export controls (including both 10,000-scope original/
observed data and source-cancellation corpora) with:

```sh
cargo test --locked -p suss-compile --test aot_wit -- compiled_wit_export_groups:: --test-threads=2
```

Run the executing Rust-host controls with:

```sh
cargo +stable test --locked -p suss-compile --test async_runtime -- compiled_async_wit_data:: --test-threads=2
```

Run the selected-interface native Rust fixtures with:

```sh
cargo +stable test --locked -p suss-compile --test async_runtime -- compiled_async_wit_interfaces:: --test-threads=2
```

Source-qualified commands, original failures and actual executing artifacts live
under `results/m5-wit-adapters/async-{data,interface}-*/`. The original and observed stress
components each execute 10,000 scopes; only the observed component exposes
read-only canonical-memory and async-root counters. These test observations do
not add imports or exports to the original selected WIT world.


For experimental imported-resource `own<T>` parameters/results on asynchronous
freestanding calls, see [resource lifetimes](wit-resources.md). The adapter shares
the opaque carrier and recursive codecs with synchronous resource operations.
Executing direct handoffs and cancellation of a Ready/unclaimed imported owner
have focused original/observed controls; the broader cancellation, nested-data,
memory, Rust and full-suite acceptance corpus is still required. Borrowed async
transport and async resource members/local implementations remain unsupported.


## Source completions without asynchronous imports

Unoptimized file AOT can schedule source task futures on ordinary asynchronous
freestanding exports even when the selected world has no asynchronous imports.
Root `^:export` metadata and plain, non-suspending bodies retain the same selected
WIT surface. For example, an async `run(value: u64) -> u64` can return
`(future (await (future value)))`; it does not need a dummy provider call.

A source completion may also wait for a synchronous export to call
`suss.async/resolve!`. Settlement queues work; it does not evaluate the waiting
continuation inline. The driver uses a private canonical `future<void>` signal
and callback to resume source work, with no host imports or provider I/O. Wake
signals are bounded by the existing invocation limit and coalesced until their
read event is consumed. Retirement finishes an unused unit signal, detaches its
reader, consumes/cancels the read and drops both endpoints before dropping the
invocation waitable set. This private signal does not implement public typed WIT
future/stream/error-context values.

The executing ordinary controls cover plain values, nested source futures,
directly returned completions, canonical guest signaling and repeated native
signaling with GC. The read-only observed variant checks wake/driver roots after
each native call and preserves the exact original component prefix. Canonical
caller compositions preserve both caller core modules and embed the exact source
component. See [the source-qualified capture](../../results/m5-wit-adapters/ordinary-standalone-wake-unit-retirement/README.md),
including the earlier deadlock, joined-read cancellation and unwritten-writer
failures. The ordinary source-future route requires unoptimized AOT; its legacy
optimized bridge does not schedule returned source futures. The focused controls have separate source qualifications below. Independent
generated Rust and long-running memory behavior require their own execution.

```sh
cargo test --locked -p suss-compile --test async_runtime -- compiled_async_wit_standalone:: --test-threads=2
```

The [checked-GC six-test control](../../results/m5-wit-adapters/ordinary-restacked-checked-gc-current-six/README.md)
also executes all ordinary value categories through root functions, two named
aliases and a versioned canonical interface, with exactly the selected callable
and type bags. The 288 independently decoded native calls cover signed/unsigned
extremes, float bits, Unicode/NUL, flags/enums/variants, nested records/tuples/lists/
options/results, maps and fixed lists. Source uses standard `assoc`, `str` and
`conj`; zero/void signatures and once-only initialization execute. These schema
components are unobserved; the separate repeated scalar completion variant retains
its wake/driver counters. Generated Rust, long-running memory and complete
workspace acceptance remain separate.

Earlier ordinary native/schema captures invoked asynchronous GC while discarding
its Result; their per-run README qualifies GC as invocation rather than checked
successful collection. The current helpers propagate GC errors and retire a
failed Store before Rust-only error reporting. Original raw evidence is retained.


The source-only completion corpus executes two concurrent calls to the same or
different exports. A synchronous control settles their body gates in either
order, then settles awaited cleanup gates in the opposite order. Source dynamic
bindings, nested wide-integer/Unicode data, typed errors, caught body exceptions
and rejected completions remain isolated. Settlement checks that continuations
do not run inline and a second settlement returns false. Native checks perform
successful collections while both bodies and both cleanups are Pending, then
after return, and observe zero retained source gates, wake/driver rows and
canonical allocations. The default stress command uses10,000 pairs for each
same/different and original/observed configuration; the
[small executing control](../../results/m5-wit-adapters/ordinary-manual-concurrent-catch-fixed/README.md)
explicitly overrides that count to16 pairs and does not certify the stress count.

[The manual cancellation caller](../../results/m5-wit-adapters/ordinary-manual-canonical-cancel-fixture-fixed/README.md)
executes64 real canonical event6 cases across the same four configurations. A
Pending task enters finally and awaits a separate completion before acknowledging
cancellation; the sibling remains Pending at acknowledgment and subsequently
returns its exact value. Original and observed complete compositions preserve
both caller core modules and the exact nested Source component. The Source world
has zero imports; only the outer test caller imports a successful-GC observer.
These bounded controls keep the separate stress and complete verification gates.


[The complete native eight-test corpus](../../results/m5-wit-adapters/ordinary-concurrent-current-eight-default/README.md)
executes the default 10,000 pairs for each original/observed and same/different
export configuration: 80,000 calls total, with independently decoded outcomes,
80,000 checked Pending collections and 40,000 checked return collections. It
also executes the cancellation, scalar and complete ordinary schema controls on
the same frozen compiler. Source gates retire per pair, and the observed shared
wake, both drivers and canonical allocations retire per healthy pair. These
observations do not measure whole-process RSS.

[The generated Rust caller](../../tests/fixtures/wit-standalone-ordinary-rust/README.md)
uses pinned wit-bindgen 0.61.1 and the canonical versioned interface. Its actual
locked build and componentization are distinct from
[the executing default corpus](../../results/m5-wit-adapters/ordinary-generated-rust-pending-default/README.md):
10,000 calls each original/observed independently check exact wide/Unicode/nested
data, Source `str`/`assoc`/`conj` transformations and separate outcome cycles.
The native controller settles Source-only body and finally completions after
checked Pending collections; each healthy return receives another checked
collection and lifetime-counter check. Both exact nested components are retained
without outer imports. Counters measure Source/boundary retirement, not the
entire generated Rust guest heap. Set `SUSS_STANDALONE_ORDINARY_RUST_SCOPES=16`
for the small control; leave it unset for the default count.

The ordinary selection guard checks complete schemas and explicit mappings before
effectful user Macros, including selected/unused typed endpoints and unsupported
borrowed profiles. Valid explicit and metadata selections reach the throwing
Macro in the positive controls. Metadata-selected mutable exports execute plain
bodies, replacement source futures and restored plain bodies against the same
live var. Two independent Stores per original/observed variant initialize once
and preserve exact effect counts after checked GC. See
[selection evidence](../../results/m5-wit-adapters/ordinary-standalone-selection-profile-diagnostic/README.md)
and the separately qualified
[mutable control and initial diagnostic mismatch](../../results/m5-wit-adapters/ordinary-standalone-selection-mutable-initial/README.md).


The ordinary fatal-error control uses exactly one synchronous probe import and
zero async imports. Body and awaited-cleanup native failures, plus real VM traps
after result WRITE and recursive FREE, consume the complete failed Store with an
unreleased Pending sibling before native-only trace inspection. Source catch and
recovery probes never run after a fatal error; healthy source-language catches
and checked GC/retirement have separate positive controls. The
[captured fault corpus](../../results/m5-wit-adapters/ordinary-native-vm-faults-flat-return/README.md)
retains both original/observed runs and independent byte proofs for two actual
unreachable instructions, preserving every original instruction and other core
module. Observer queries and collection run only on healthy outcomes.

The supported legacy optimized scalar profile has a separate executing
[Binaryen matrix](../../results/m5-wit-adapters/ordinary-optimized-profile-canonical-exception/README.md):
plain root/named-interface calls preserve exact wide integers, initialization and
live effects. Source task futures require the unoptimized route; the legacy
optimized bridge rejects them with an uncaught exception at the canonical
boundary. An uncaught source exception crossing that boundary is reported as
Wasmtime `Trap::UncaughtException`. The failed Store is consumed before native
classification, without guest diagnostics. This is an explicit unsupported
profile, not optimized pending transport.

```sh
SUSS_WASM_OPT=/path/to/wasm-opt BINARYEN_CORES=2 \
cargo run --profile test --locked -p suss-compile \
  --example wit_ordinary_optimized -- target/ordinary-optimized-artifacts
```

The example requires Binaryen and never skips unavailable tools. An optional
second positional case name selects one focused case; omission runs all five.
Its per-run source/tool hashes and actual component validation/execution remain
separate from ordinary Cargo integration tests.
