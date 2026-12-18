# Host WIT resource handles

Synchronous imported constructors, methods and statics use the same explicit
Runtime mappings as [ordinary WIT imports](wit-imports.md). Constructors return
opaque GC values. Methods borrow a live owner during the call; statics use their
declared ordinary arguments. `suss.resource/close!` releases an owned handle and
returns nil. Closing invalidates every alias of that handle.

```wit
package example:counters;
world api {
  import storage: interface {
    resource counter {
      constructor(value: u64);
      read: func() -> u64;
      echo: static func(value: u64) -> u64;
    }
  }
  export run: func(value: u64) -> u64;
}
```

```clojure
(ns app)
(defn run [value]
  (let [handle (host/open value)
        result (host/read handle)]
    (suss.resource/close! handle)
    (host/echo result)))
```

Map the resolved member paths, quoting bracketed names in a shell:

```sh
suss compile app.sus -w api.wit --wit-world api \
  --import 'storage#[constructor]counter=host/open' \
  --import 'storage#[method]counter.read=host/read' \
  --import 'storage#[static]counter.echo=host/echo' \
  --export run=app/run -o app.wasm
```

The embedding host supplies the declared resource type, its destructor and the
interface functions. The executing Rust fixture is
`crates/suss-compile/tests/portable_aot_wit_resources.rs`. A type declaration
alone does not supply a host storage implementation.

The separately generated Rust guest in `tests/fixtures/wit-resource-rust/`
exercises canonical resource tables and destructors through a Rust host and
compiled Suss. Its normal Cargo target is `wit_interop_rust_resources`;
`scripts/test-wit-interop.sh` rebuilds and executes the independent data and
resource guests. The fixture README documents the counter and allocator checks.

Handles retain a private declared-type check and ownership state. Numeric values
cannot stand in for them. Reuse after close or an ownership move raises a language boundary error
before a host call. GC keeps carrier state alive; finalization does not close
host resources. Keep ownership explicit. A canonical host trap requires Store
retirement as described in the import guide.

An imported `own<resource>` parameter transfers ownership to the host. Every
alias of the previous owner becomes unusable before the host is called. An owned
result creates a new owner, including when the host returns the same physical
resource. A typed `result::err` does not undo an ownership transfer.

All source arguments are projected and validated before canonical allocation.
The adapter also checks for conflicting aliases across the complete argument
set, including nested records, tuples, lists and option/result payloads. Passing
one owner twice, or both owning and borrowing that owner in one call, raises a
language boundary error and leaves the owner usable. Repeated borrows are valid.
A malformed later argument likewise leaves earlier owners unchanged. Canonical
buffers are written before the complete move is committed at handoff; collection
of individual arguments does not change their ownership.

Use `suss.resource/call-with-scope` for explicit lexical cleanup. It takes a
zero-arity function and returns that function's value:

```clojure
(suss.resource/call-with-scope
  (fn []
    (let [handle (host/open value)]
      (host/read handle))))
```

Every owned result created inside the scope is registered for cleanup, including
owners nested in returned data. On normal return or a language exception, live
owners close in reverse creation order. Already closed or moved owners are
skipped. Nested scopes restore the outer scope before running destructors.
Escaping an owner from its scope leaves a closed handle; subsequent operations
raise a boundary error. Owners created outside the scope keep their explicit
close/move lifetime. This API executes a synchronous body; it does not extend a
scope across asynchronous suspension or provide cancellation cleanup.

## Task-scoped cleanup

For cleanup across suspension, import `call-with-task-scope` from the
`suss.async` macros and use it inside a compiled task. The following
example uses an imported constructor and an async method.

```clojure
(ns app
  (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))

(defn run [value ticket]
  (future
    (call-with-task-scope
      (fn []
        (let [owner (host/open value)]
          (await (host/read-async owner ticket)))))))
```

The macro requires a literal zero-argument `(fn [] ...)` with a body.
It compiles the body in the enclosing task. `await` suspends that task,
and the scope returns the body's value after cleanup. Child tasks have
independent scope stacks. Each child that needs automatic cleanup should
enter its own scope.

* Owners created inside the scope register with the innermost scope.
  A synchronous `call-with-scope` inside it still closes its own owners
  before return. Passing an existing owner into the body leaves its lifetime
  unchanged. A borrowed view never acquires a longer lifetime.
* Async imports can return owners nested in data. First claiming the
  result registers these owners in the claiming task's current scope.
  Until then, the pending result retains them. Abandoning the result
  invokes the existing unclaimed-result cleanup.
* On exit the task restores the outer scope, then visits owners in reverse
  creation or claim order. Closed and moved owners are skipped. An
  outstanding loan delays destruction until the loan retires. After a shared
  waiter resolves, rejects or is cancelled, cleanup checks the actual loan
  count again. If a peer never completes an operation, scope exit can also
  wait indefinitely.
  Cancellation cannot bypass entered cleanup.
* Returning a scoped owner, even inside another value, leaves a stale
  alias. Transfer the owner before exit if another component should keep it.
  When a native destructor or the VM traps, discard the Store. Guest cleanup
  after that failure cannot be assumed or replayed.

## Asynchronous loans

Pending imported resource methods map through `AotOptions::async_imports`, for
example `storage#[method]counter.read-async=host/read-async`. Their implicit
receiver borrows the existing opaque Source owner. The private carrier counts
outstanding loans, and the canonical operation journal retains the projected
arguments until the subtask joins/drops. Explicit close and own-transfer reject
while any loan remains. Ending one of two concurrent loans leaves the other
loan active; synchronous reads remain usable and final close succeeds after all
loans retire.

A task-scoped or unscoped Source owner, or a live incoming asynchronous
borrowed view, can start this loan. Incoming async views share their enclosing invocation's private token;
the adapter keeps that token across suspension and retires its borrowed canonical
entries after Source cleanup and nested imports drain. The caller keeps ownership
and disposes its own resources. Retiring one call expires its saved views without
expiring a Pending sibling. Synchronous incoming views and owners created inside
`suss.resource/call-with-scope` reject before native entry rather than extending
a synchronous lifetime across suspension. Malformed later
arguments reject before handoff. The
[incoming async borrow baseline](../../results/m5-wit-adapters/async-borrowed-export-complete-provider-baseline/README.md)
verifies the actual selected paths and upstream function kinds before eight public
file-AOT calls reject exported resource handles at compiler d3750145. Root
scalar/nested, implicit receiver method and static nested signatures produce no
component or program runtime in that capture. The earlier mapping-only failure
is separate; world-level type use adds its canonical provider dependency.
 The [first executing incoming-borrow controls](../../results/m5-wit-adapters/async-borrowed-export-first-native-rust-controls/README.md)
cover16native and16independent generated Rust pairs per original/observed variant
at compiler4f4f3910, including caller-only disposal, nested Pending borrows and
actual expiry before native entry. Eight root/member/static signatures validate;
member/static program runtime, cancellation/ACK, invalid-input allocator/fault
matrices and10,000-scope defaults remain separate validation. Local async resource
implementations, task-spanning lexical scopes and typed boundary endpoints retain
their separate adapters.

Incoming borrowed root exports also work with zero selected async imports.
A caller can keep two calls pending on `suss.async/completion`, resolve them
through synchronous exports and dispose each caller-owned resource after its
borrow scope retires. The adapter adds no private external wake import.
The [native Source-completion control](../../results/m5-wit-adapters/async-borrowed-export-no-async-imports-initial/README.md)
executes16overlapping pairs per original/observed variant at compiler5917f74a,
including no inline/duplicate completion, checked GC, expiry before native reads,
explicit caller disposal with a Pending sibling and empty observed private state.
It performs no native async I/O. This command selects that focused control:

```sh
SUSS_ASYNC_BORROWED_EXPORT_NO_IMPORT_SCOPES=16 cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_borrowed_exports::lifetimes::no_imports:: -- --test-threads=2 --nocapture
```

Omitting the override selects10,000pairs per variant; the retained command above
establishes16, not the default stress count. Generated Rust in this zero-async-import
profile, nested/member borrowed program runtime and cancellation/fault matrices
retain separate validation.

Exported `AsyncMethod` functions receive the implicit borrowed receiver through
the same incoming invocation scope. The [native method control](../../results/m5-wit-adapters/async-borrowed-export-methods-native-provider-aliases/README.md)
executes `inspect` through `service`/`mirror` aliases and named/canonical imported
providers, forwarding that view into real Pending native borrowed `read-async`.
It covers16pairs per original/observed/provider configuration (64pairs total),
independent caller disposal/expiry, same/distinct aliases, both completion orders,
wide values, checked GC and empty private state. Two selected async imports give
an exact fixed journal capacity128; live operation records still return to0.
The other exported read-async methods in this fixture validate but are unexecuted.

```sh
SUSS_ASYNC_BORROWED_EXPORT_SCOPES=16 cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_borrowed_exports::lifetimes::methods:: -- --test-threads=2 --nocapture
```

The retained command also executes affected root and zero-async-import controls
with their own16-pair overrides. These focused native cases are separate from
its generated Rust method callers, nested/static borrowed runtime, cancellation/
ACK, malformed/nominal/allocator/fault and10,000default acceptance.

Incoming views can also appear repeatedly in records, lists, options, results
and tuples. [Recursive native controls](../../results/m5-wit-adapters/async-borrowed-export-nested-named-member-scope/README.md)
execute freestanding and static `inspect` exports through both interface aliases
and named/canonical providers:16pairs in each original/observed/provider/kind
configuration. All1,216incoming leaves stay live through nested Pending I/O and
Source finally, then individually expire before native access. Normal typed
results, caught Source errors, wide/Unicode/NUL data and assoc/conj on projected
reports preserve independently decoded values; caller-only disposal, GC and an
unrelated Pending sibling pass. All private driver/adapter state retires.

An async interface containing synchronous resource constructors/readers uses the
same named-resource retyping wrapper as async resource members. The retained
pre-repair command executes static controls, then fails actual freestanding AOT
because its constructor lacked that name scope; it is not a passing full test.

```sh
SUSS_ASYNC_BORROWED_EXPORT_NESTED_SCOPES=16 cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_borrowed_exports::lifetimes::nested:: -- --test-threads=2 --nocapture
```

This retained native command establishes128pairs/256caller disposals/256native
I/O, not10,000defaults. Generated Rust recursive/static callers, malformed/nominal/
allocator, cancellation/ACK and fault matrices remain separate validation.

The [public-AOT preimplementation probe](../../results/m5-wit-adapters/async-borrowed-import-method-preimplementation/README.md)
retains the earlier unsupported diagnostic with zero components/Stores. The
[executing owner-pin control](../../results/m5-wit-adapters/async-borrowed-import-owner-pin-export-visibility/README.md),
[two-loan control](../../results/m5-wit-adapters/async-borrowed-overlap-both-orders/README.md)
and [scope/argument guards](../../results/m5-wit-adapters/async-borrowed-scope-and-later-argument-guards/README.md)
retain exact native physical identity, wide values, externally released Pending
I/O, checked GC and original/observed artifacts. Each is a16-scope-per-variant
control; cancellation, nested inputs, errors, faults, generated Rust and the
10,000-scope default retain separate acceptance requirements.

```sh
SUSS_ASYNC_BORROWED_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources async_borrowed_imports \
  -- --test-threads=2 --nocapture
```

Leave `SUSS_ASYNC_BORROWED_SCOPES` unset for10,000scopes per test/variant.

The [nested borrowed-input control](../../results/m5-wit-adapters/async-borrowed-nested-explicit-inputs/README.md)
executes freestanding and static imports through named and canonical providers.
Borrowed owners repeat through records, lists, options, results and tuples. All
128scopes retain physical native identity through Pending I/O and checked GC,
then preserve owner readability after ordinary, typed-error or caught Source-error
completion. Returned ordinary reports support Source `assoc`/`conj` updates.
Eight original/observed components and four exact prefixes are retained. This is
16scopes per configuration; cancellation, malformed/nominal/allocator-entry,
fault, generated-Rust/default and complete workspace gates remain separate.

The [Source-requested cancellation control](../../results/m5-wit-adapters/async-borrowed-source-cancel-native-retirement/README.md)
executes32scopes across original/observed components. Cancellation of one imported
method leaves the second native loan Pending. After the first native operation
retires and the observed import journal contains only its sibling, Source still
cannot close or move the owner. Duplicate cancellation is false and Source
progress does not advance inline. Releasing the sibling permits final close;
all32backings/64operations retire with checked GC. This is16scopes per variant,
with earlier host-API and timing/poisoned-destructor failures retained. It does
not establish an external composed caller's canonical event6/ACK or awaited
cancellation-cleanup profile.

The [complete argument matrix](../../results/m5-wit-adapters/async-borrowed-mixed-arguments-initial/README.md)
executes mixed owning and repeated borrowed inputs through named and versioned
canonical providers. Twelve malformed/closed/mixed-alias/later-argument and Source
argument-exception cases preserve earlier owners and Source evaluation order,
then execute a valid pending transfer. The separate
[allocator-entry control](../../results/m5-wit-adapters/async-borrowed-mixed-arguments-allocation-attempts/README.md)
pairs every invalid case with identical valid payload/cleanup. Invalid calls add
zero measured canonical or import-frame allocator entries. Counted derivatives
retain independent instruction-preservation proofs; their production inputs and
original/observed execution keep separate qualifications.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_imports::arguments:: -- --test-threads=2 --nocapture
```

A world with pending imports can also export synchronous functions that receive
or return imported resources, through the same explicit `AotOptions::exports` mappings. A synchronous export
can return an owned handle or receive a call-scoped borrowed handle, using the
existing carrier, move rules and synchronous scope adapter. Its Source function
returns an ordinary value. An incoming view expires when the call returns;
retaining it in an atom does not grant an asynchronous loan.

The [mixed synchronous boundary control](../../results/m5-wit-adapters/async-borrowed-nominal-shared-sync-boundaries/README.md)
executes a physical owning round trip and a real borrowed export before each
pending Source task. The moved Source alias stays invalid. After the borrowed
call returns and GC runs, Source rejects reads, retirement waits and pending
handoffs of its retained view. A separately declared interface and native wrapper
check wrong nominal owning and borrowed inputs before and after a valid pending
transfer. The preceding public-AOT refusal remains retained. The separate
[nominal/expired allocator control](../../results/m5-wit-adapters/async-borrowed-nominal-expired-allocation-attempts/README.md)
checks actual entry counts with matched healthy calls and independent patch
proofs. Both executing captures use16scopes per original/observed variant;
10,000-scope defaults and other boundary profiles retain separate evidence.

```sh
SUSS_ASYNC_BORROWED_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources async_borrowed_imports::nominal:: \
  -- --test-threads=2 --nocapture
```

The [borrowed-call fault controls](../../results/m5-wit-adapters/async-borrowed-native-vm-faults-initial/README.md)
execute native operation/destructor errors and real result WRITE, READ and FREE
traps while an unrelated sibling remains Pending. Consume the entire failed
Store before native-only diagnostics; guest recovery, GC or replay after these
unexpected failures is unsupported. Both physical owners and owning donors
retire exactly once on Store disposal. Separately healthy controls exercise
ordinary Source catch/finally and measure healthy boundary state. Independent
byte proofs retain the exact single-instruction VM patches. The
[default-provider control](../../results/m5-wit-adapters/async-borrowed-fault-helper-ordinary-control/README.md)
preserves the complete12-case argument matrix after the test fixture refactor.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_imports::faults:: -- --test-threads=2 --nocapture
```

An imported asynchronous method can borrow its receiver while moving a distinct
owning argument and returning ownership. The receiver loan and returned owner
have independent lifetimes. Awaiting the result claims the returned owner, which
must be moved onward or explicitly closed. An ordinary imported result can be
retained for a first claim after its initiating task returns successfully.
Cancellation or failure of that task releases an unclaimed owning result.
[Typed endpoint reads](wit-futures.md) also release unclaimed owners on
successful task exit. The future keeps its first Ready status. Awaiting it
later cannot restore a resource whose ownership has already retired.

The [Ready owning-result control](../../results/m5-wit-adapters/async-borrowed-own-result-producer-rows/README.md)
executes 32 overlapping pairs across original/observed components, alternating
normal claim and Source-child cancellation after the import is Ready. The target
receiver and actual returned donor dispose before the Pending sibling is
released. All 128 physical backings and 64 native operations retire. The observed
result rows include producers whose operations are still Pending: two before
target control, one after target retirement, and zero after sibling completion.
The preserved first run expected the wrong row count. These explicit 16-scope
variants establish this Source-cancellation profile; generated Rust, default
stress and external canonical cancellation of this combination need their own
executing evidence.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_imports::owned_results:: -- --test-threads=2 --nocapture
```

The [generated Rust borrowed-method control](../../results/m5-wit-adapters/async-borrowed-generated-rust-driver-names/README.md)
executes an independent Rust caller through exact Source AOT bytes to a Rust
provider's generated async method. Both receiver and donor retain their actual
physical identity across Pending I/O. Wide results, Unicode/NUL typed errors and
caught Source errors are decoded independently. Target disposal precedes release
of a two-resource sibling. Original/observed variants each execute 16 pairs,
retiring 128 backings and 64 native operations overall. Exact nested component
bytes, SDK source hashes and the one observed driver are verified separately.
The locked SDK build is a separate receipt and establishes no runtime behavior.
The following test defaults to 10,000 pairs per variant; the linked focused
receipt uses an explicit 16-pair override.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_imports::generated:: -- --test-threads=2 --nocapture
```

The [generated Rust default corpus with suspended GC](../../results/m5-wit-adapters/async-borrowed-generated-rust-suspended-gc-default/README.md)
executes 10,000 overlapping pairs per original/observed variant, disposing 80,000
physical backings and 40,000 native operations. Each pair collects after both
operations have actually polled Pending and again after target disposal while the
sibling stays Pending. All 40,000 gate collections pass, in addition to callback
entry and final collections. Independently decoded values/outcomes, exact physical
identity, sibling isolation and empty healthy observed roots/drivers remain
asserted. The earlier focused/default receipts qualify their callback-entry GC
separately. This corpus does not establish cancellation of this Rust profile or
complete final-head workspace/review acceptance.

`(suss.resource/await-borrows owner)` returns a Source future that yields nil
when all outstanding canonical loans on that owner have retired. An owner with
no loans returns an already-ready future. It accepts a live task-scoped or unscoped owned
handle; incoming borrowed views do not own this API. Closing or
moving the owner still rejects while any loan remains; settling or canceling a
waiter does not release a loan. A later call can wait again after an abandoned
waiter. Concurrent callers can share a waiter; future identity is unspecified.

Source cancellation can reach `finally` before the imported operation's
canonical borrow retires. Request cancellation of the import, await loan
retirement, then close the owner explicitly:

```clojure
(defn run [value ticket]
  (future
    (let [owner (host/open value)
          request (host/read-async owner ticket)]
      (try
        (await request)
        (finally
          (suss.async/cancel! request)
          (await (suss.resource/await-borrows owner))
          (suss.resource/close! owner))))))
```

The wait does not itself cancel an operation or close an owner. A new borrow
started after the future resolves needs its own retirement wait. Awaited cleanup
may start another borrowed operation on the same owner after the previous loan
retires. Synchronous lexical scopes keep their synchronous lifetime.

The [canonical cancellation control](../../results/m5-wit-adapters/async-borrowed-canonical-event6-retirement-future/README.md)
executes twelve original/observed, same/distinct-export cases with an unrelated
Pending sibling. Actual canonical cancellation/ACK waits for owner disposal,
including cleanup that starts after cancellation or was already awaiting native
I/O. The preceding failed close-order probes and unresolved API attempt remain
retained. Exact Source embeddings and the caller's original core modules are
checked separately from encoding-only templates.
The [waiter epoch control](../../results/m5-wit-adapters/async-borrowed-quiescence-promise-epochs/README.md)
checks both loan completion orders, abandoned/manually settled waiters, concurrent
replacement waiters and an already-idle owner. These are focused controls;
malformed/nominal/allocator-entry, fatal faults, generated Rust, default stress
and complete workspace verification retain their own evidence requirements.

## Asynchronous static exports

An exported interface can expose asynchronous static resource functions backed
by a selected imported provider. Map each resolved export path explicitly, for
example `service#[static]counter.make=app/make`, and return a Source task future
from its implementation. Imported static paths still use `AotOptions::async_imports`;
exported paths use `AotOptions::exports`. Every selected callable requires a mapping.
The generated nested interface scope names the resource before publishing member
signatures and substitutes the imported resource identity. It reuses the same
resource naming adapter as synchronous constructors, methods and statics.

The [native Rust control](../../results/m5-wit-adapters/async-resource-static-exports-named-interface-wrapper/README.md)
executes factories, owning relays and consumers through two selected export
instances. Returned owners can move to the other exported interface while
retaining their original physical backing. Named and versioned canonical
providers both execute with exactly the selected public imports/exports, no
synchronous callable mappings, exact wide integers, externally gated Pending I/O,
checked GC, native consumption and explicit caller disposal. The initial observed control queries canonical/journal/lease and first-driver
retirement. The complete current control linked below checks all six drivers;
whole heaps remain unmeasured.

```sh
SUSS_ASYNC_STATIC_EXPORT_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources \
  async_resource_static_exports_preserve_imported_owner_identity -- --test-threads=2
```

The [complete current control](../../results/m5-wit-adapters/async-resource-static-exports-current-three-control/README.md)
also rejects moved aliases before/after results and enforces initialization
async authority and mapped-root seals. Its ordinary-data profile sends nested
tuple/list/option values and Unicode/NUL through both static export instances,
with Source transformations, typed host errors and caught Source exceptions.
The authority matrix checks 20 invalid configurations before Macro effects and
two valid named/canonical Macro witnesses. Observed ownership checks all six
export drivers; the data profile checks both of its drivers.

The [default three-test run](../../results/m5-wit-adapters/async-resource-static-exports-current-three-default/README.md)
executes 10,000 scopes per original/observed and named/canonical configuration:
40,000 physical owning lifecycles plus 40,000 ordinary-data scopes. All 80,000 data
Pending/return collections succeed, and the authority matrix passes in the same
command. Exact source/artifact and source-preserving restack proofs are retained.
This run precedes the separate nested-owning test below.

The [nested-owner native control](../../results/m5-wit-adapters/async-resource-static-exports-nested-typed-poll/README.md)
transfers optional lists of records with owned resources and tuple data through
both static export interfaces. None, empty, single and paired owners preserve
physical identity and exact wide/Unicode/NUL fields. Typed errors consume moved
owners; a caught Source exception closes claimed returned owners in finally.
Old aliases stay invalid before/after completion. The 16-scope control checks
Pending/return GC, two reusable native slots and both observed driver counters.
Set `SUSS_ASYNC_STATIC_EXPORT_NESTED_SCOPES=16` for this focused control; the
fixture default is 10,000, which this small control does not certify.

```sh
SUSS_ASYNC_STATIC_EXPORT_NESTED_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources \
  async_resource_static_exports_nested_owners -- --test-threads=2
```


The [nested default run](../../results/m5-wit-adapters/async-resource-static-exports-nested-default/README.md)
leaves `SUSS_ASYNC_STATIC_EXPORT_NESTED_SCOPES` unset and passes 10,000 scopes
per four provider/observer configurations. All 40,000 Pending transfers and
return collections pass, with 30,000 physical backings disposed. Both export
aliases, none/empty/single/pair shapes, wide/Unicode/NUL data, independent typed
and caught Source errors, stale aliases and healthy lifetime bounds execute.
Four actual components retain exact per-run identities, separate from the
earlier small control. This measures boundary retirement and native-slot reuse; whole heaps/RSS are unmeasured.

The [complete argument matrix](../../results/m5-wit-adapters/async-resource-static-exports-argument-order-fifteen/README.md)
checks 15 malformed-input cases through both static export aliases and all four
provider/observer configurations. Every rejected call is followed by a real
Pending transfer of surviving owners. Missing/unknown fields, malformed nested
data, duplicate/closed/nil/numeric owners and bad later arguments reject before
native handoff. Source argument order remains `ptm` for a bad later value and
`pt` when the second argument throws. The closed-second-owner case retains the
first owner for a valid transfer. Allocator attempt counts and distinct nominal
wrong-provider inputs are separate checks. The receipt explicitly qualifies an
old printed alias-index error; call routing used the correct 15-case grouping.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_exports_nested_arguments -- --test-threads=1
```

The [paired allocation-attempt control](../../results/m5-wit-adapters/async-resource-static-exports-allocation-attempts-observer-order/README.md)
compares every malformed call against the same valid payload/shape/outcome.
All120pairs have equal real canonical allocator entry deltas. Each valid call
enters its import-frame allocator once, with no entries in the other export codec;
invalid calls add no attempts. Lifetime observers run before counters change the
allocator's shape. The counted variants intentionally add a counter global/getter
and four instructions at each allocator entry; independent byte checks preserve
all original instructions and all other functions. This measures allocation
attempts rather than net memory.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_exports_invalid_arguments_allocate_no_extra_transfer \
  -- --test-threads=1
```

The [nominal-provider control](../../results/m5-wit-adapters/async-resource-static-exports-nominal-providers-initial/README.md)
uses a second explicit static provider with a different resource type and an
independent native wrapper. Passing its owner to the main relay, or the main
owner to that provider's relay, rejects before native entry both before and after
valid moves. Correct owners remain usable; the main id/address/wide payload is
independently checked after export. Both aliases and all provider/observer
configurations execute with true Pending I/O, GC and exact disposal. This differs
from two generative instances of the same interface.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_exports_reject_distinct_nominal_provider_owners \
  -- --test-threads=1
```

The [independently generated Rust consumer](../../results/m5-wit-adapters/async-resource-static-exports-generated-rust-default/README.md)
uses pinned wit-bindgen0.61.1 resource-associated async make/relay/consume and Rust
resource drop. Two instances bind to the selected service/mirror exports. Native
providers establish actual Pending I/O and independently witness physical
id/address/type and wide values. The default executes10,000scopes per four
provider/observer configurations, retaining exact Source/Rust embeddings and
checked fixture source/build identities. Source boundary lifetimes and all six
drivers retire per scope; the whole generated Rust guest heap/RSS is unmeasured.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_exports_generated_rust_calls -- --test-threads=1
```

For a small control, set `SUSS_ASYNC_STATIC_EXPORT_RUST_SCOPES=16`; the linked
[executed control](../../results/m5-wit-adapters/async-resource-static-exports-generated-rust-control/README.md)
records64Rust calls. The checked fixture's `build.py` rebuilds the locked guest and
standard componentization separately; successful build/encoding alone is not a
runtime pass.

The [Source cancellation control](../../results/m5-wit-adapters/async-resource-static-exports-source-cancel-same-and-cleanup/README.md)
uses explicit synchronous `cancel`/`status` exports beside two owning static
transfer interfaces. Two calls remain Pending together. Cancelling one Source
child waits for its separate asynchronous finally transfer and closes that result
before the target response; the sibling stays Pending with its original owners.
Both same-export and distinct-export calls execute, and repeated cancellation
during protected cleanup remains a no-op. Four provider/observer configurations
execute 16 pairs each, with checked GC and healthy lifetime/slot bounds. These
are Source-child cancellation cases; canonical event-6 acknowledgment and native/VM
fault controls retain separate acceptance evidence.

```sh
SUSS_ASYNC_STATIC_EXPORT_CANCEL_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources \
  async_resource_static_exports_cancel_child -- --test-threads=1
```

The [native/VM failure control](../../results/m5-wit-adapters/async-resource-static-exports-native-vm-faults-root-linker/README.md)
executes five fatal modes in original and observed components with a distinct
Pending sibling. A synchronous root probe proves healthy Source catch is
observable; native operation/destructor failures and three actual codec traps
never recover through Source. Consume the complete failed Store before native
trace inspection, without guest diagnostics or GC. All four physical backings
and both operations retire in every failed Store. The serializer trap follows
normal Source finally; earlier traps do not run it. This profile uses the
canonical provider; named-provider failures remain separately qualified.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_exports_native_vm_faults -- --test-threads=1
```

The [canonical cancellation controls](../../results/m5-wit-adapters/async-resource-static-exports-canonical-event6-rooted-records/README.md)
execute actual `subtask.cancel`/event6 and cancellation acknowledgment through
same and distinct static export aliases. A Pending target drains owning cleanup
before ACK; a Ready owning root preserves its first Source outcome until explicit
close. Both keep an unrelated sibling Pending. The sibling later transfers the
same physical storage counter through the caller's canonical `task.return`.
Checked Pending/final GC and healthy allocation/operation/lease/driver bounds
pass. The explicit storage and static namespace providers both participate in
Source execution; marker namespace handles are not instantiated. Original caller
core bytes and exact Source embeddings are verified independently.

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_resource_static_export_event6 -- --test-threads=1
```

Leave the scope override unset for the fixture's 10,000-scope default. The linked
executed control uses 16 per configuration. Borrowed asynchronous methods, local
asynchronous resource implementations and public typed endpoints require their
separate adapters. Cancellation/fault, malformed argument, generated Rust and
complete workspace evidence remain distinct from this initial native control.

## Asynchronous static imports

An imported resource may declare asynchronous static functions:

```wit
interface storage {
  resource counter {
    make: static async func(value: u64) -> own<counter>;
    relay: static async func(value: own<counter>) -> own<counter>;
  }
}
world api { import storage; export run: async func(value: u64) -> u64; }
```

The file-AOT API maps these through `AotOptions::async_imports`, using paths such
as `storage#[static]counter.make`. The mapped Runtime function returns a Source
task future. Await it inside `suss.async/future`; ownership transfers use the
same opaque handle, move checks, canonical journal and explicit close API as
freestanding async calls. Named and versioned canonical provider paths retain
their selected resource identity. A type and static functions can share one
provider without synchronous callable mappings.

Imported statics retain their pending owning/data route. Borrowed input loans
and receiver methods use the owner-retention rules above. Local implementations
and public typed endpoints retain separate adapters. Exported static calls over imported resource identities use
the named resource scope described below. The executing
[static-import control](../../results/m5-wit-adapters/async-resource-statics-borrowed-kind/README.md)
checks factories, owning relays and consumers, actual Pending I/O, wide values,
physical identity, GC and normal cleanup in 16 scopes per original/observed and
named/canonical configuration. The separate [ordinary-data control](../../results/m5-wit-adapters/async-resource-static-data-inline/README.md)
executes exact wide/Unicode nested tuple/list/option values, typed errors and a
caught Source exception through a static call, with Pending/return GC and
read-only lifetime observations. Both controls retain separate qualifications
from default stress, authority and unexpected faults.

Owned static results retain the shared task lease through Source cancellation.
Ready unclaimed results retire at task completion; a finally body may create and
await a new owned result, claim/close it, or leave it for terminal cleanup. The
[Source cancellation matrix](../../results/m5-wit-adapters/async-resource-static-owned-cancellation-applied/README.md)
checks these paths with an unrelated Pending sibling, exact physical disposal,
GC and bounded reusable state. This is Source-task cancellation; it is not a
separate composed canonical event6 caller result. The
[freestanding affected controls](../../results/m5-wit-adapters/async-resource-static-refactor-freestanding-controls/README.md)
exercise the shared fixture's existing selection with explicit small overrides.

```sh
cargo test --locked -p suss-compile --test compiled_wit_async_owned_resources async_resource_statics:: -- --test-threads=2
```

Static owning parameters/results may nest in the supported record, tuple, list,
option and result projections. Complete argument validation precedes move commit
and transfer allocation, preserving earlier owners after malformed or later
argument failures and preserving source evaluation order. The
[nested static controls](../../results/m5-wit-adapters/async-resource-static-nested-boundaries-wrapper/README.md)
execute independent native identities, typed/caught Source outcomes, pending
siblings, 14 complete-argument cases and actual native/VM failures. Fatal failures
consume the whole Store before native-only diagnostics; guest recovery or replay
is not supported. The counted allocator and trap variants retain separate
instrumentation qualifications. Existing
[freestanding and generated-Rust controls](../../results/m5-wit-adapters/async-resource-static-nested-freestanding-controls/README.md)
exercise the shared test fixtures with explicit small overrides.

`SUSS_ASYNC_STATIC_SCOPES` and `SUSS_ASYNC_STATIC_DATA_SCOPES` set the owned and
ordinary-data test scope counts; both default to 10,000 per original/observed and
named/canonical variant and require at least 16. Earlier 16-scope captures retain
their executed source qualification. The authority matrix separately checks
complete selected mappings, kind/schema declarations and namespace ownership
before user Macro effects, with positive witnesses for both provider forms.

## Imported resources around ordinary async I/O

The embedding file-AOT API can combine synchronous imported resource operations
in `AotOptions.imports` with ordinary pending calls in `async_imports`. Keep the
constructor/method/static mappings above and map an ordinary WIT declaration
such as `wait: async func(value: u64) -> u64` to `host/wait` with
`AsyncImportMapping`. An ordinary async export can retain the opaque owner in
its compiled continuation:

```clojure
(ns app
  (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await]]))
(defn run [value]
  (future
    (let [owner (host/open value)]
      (try
        (await (host/wait value))
        (host/read owner)
        (finally (suss.resource/close! owner))))))
```

The resource operations remain synchronous. The ordinary async call does not
transport a resource handle in its WIT arguments or result. Async resource
members, async own/borrow transport and local resource declarations in this
profile still reject before user Macro effects. The synchronous lexical scope
API above does not extend through a returned future.

Run the Native Rust and independent generated Rust-provider controls with:

```sh
cargo test --locked -p suss-compile --test aot_wit -- compiled_wit_mixed_resources:: --test-threads=2
```

The initial executing corpus preserves exact wide values and physical identity
through real pending I/O and GC, rejects a moved carrier before provider effects,
and checks explicit finally-close, independent lifetime counters and canonical
retirement. Its command, actual artifacts and original/observer/nested-component
qualifications are in `results/m5-wit-adapters/mixed-resource-initial/`. That
initial corpus does not establish concurrent resource-owner, cancellation,
fault or stress acceptance. The normal test verifies the checked Rust provider
and source manifest; `scripts/test-wit-interop.sh` also rebuilds that provider
and executes these mixed-resource controls with the fresh component.

The separate `mixed-resource-pairs-stress/` corpus executes 10,000 varied scopes
per original/observed component. Two owners overlap on the same or distinct
exports, finish in both orders and retain exact values through typed errors,
caught source errors and awaited cleanup while the sibling stays pending.
Constructors, methods, a static call and close also execute during once-only
user initialization. Native backing/destructor/I/O counters return to baseline
after every scope; the native backing table reuses two slots. The observed
component additionally checks canonical allocation, operation and driver-root
retirement at 128 journal slots. Its original is an exact byte prefix. The raw
original log's unconditional `canonical-live=0` label is qualified in the
capture: canonical allocations are measured only in the observed variant.
These scopes do not exercise cancellation, malformed complete-argument
atomicity, contextual/dependency/type-only providers or native/VM faults.


Actual canonical event6 cancellation executes eight original/observed,
same/different-export body/already-awaited-cleanup pair cases in
`mixed-resource-canonical-cancel-initial/`. Independent generated Rust counters
show the target owner destroyed before acknowledgment while its sibling stays
live; the sibling closes after release. The caller's Core modules are identical
to the existing event6 fixture. `mixed-resource-source-cancel-stress/` separately
executes caught child cancellation for 10,000 scopes per original/observed
variant: 40,000 resource destructions and 100,000 native-operation drops. Source
cleanup finishes before the parent's declared error result while its sibling
remains pending. Observed canonical allocations, operation and driver roots
retire after every scope at 192 bounded slots. Exact executing Rust/Suss/caller
bytes, observer prefixes and nested-component proofs are retained. These
commands do not certify malformed argument atomicity, broader provider shapes
or failed-Store retirement.


`mixed-resource-faults-core-async/` executes six failure cases in each original/
observed component: unexpected native operation, awaited cleanup, read and
destructor errors, plus real core `unreachable` traps during read/destruction.
All 12 failed Stores are discarded before independent Rust trace inspection.
Their 24 backing objects and 26 native operations drop without source recovery
or replay. Destructor faults record one canonical attempt; Store retirement
releases the sibling backing without calling its canonical destructor. Actual
core/Suss artifacts are retained. Earlier compile and synchronous-core-API
failures are preserved separately and do not count as VM-trap evidence.

`mixed-resource-scopes-initial/` executes normal and exceptional lexical scopes
in an ordinary async world. Both original/observed components close owners in
reverse order before the returned future starts native I/O. Escaped carriers
remain closed after the wait: reads fail as caught boundary errors before
provider effects. Two calls finish in opposite order, all eight backing owners
and four native operations retire, and observed healthy allocations/roots
return to baseline. This does not provide a task-spanning scope API.


`mixed-resource-arguments-initial/` checks complete synchronous resource calls
while a sibling export retains an owner through pending ordinary I/O. Twenty
invalid argument cases per original/observed/counted component leave independent
Rust provider counters and earlier owners unchanged. Wrong resource types,
closed/moved aliases, own/borrow conflicts, duplicate owners and malformed
later/nested arguments reject atomically with source evaluation order preserved.
Only the counted variant measures actual allocator attempts: invalid calls match
the exported no-op control, while a valid nested transfer adds allocations. Its
single changed allocator body retains every original instruction after a
four-instruction counter prefix; all other modules remain byte-identical.
Successful nested transfers consume three owners; typed result errors also
commit ownership. All 21 Rust resources and three native operations retire.
Actual executing components/provider/compositions and precise counter proofs
are retained. The original/observed terminal allocation label is qualified as
unmeasured; neither has an allocator-attempt counter.


`mixed-resource-contexts-native-types/` executes two named resource aliases,
a canonical dependency view and a type-only resource provider/factory alongside
ordinary pending async I/O. Independent native Rust types enforce four nominal
resource identities. Exact versioned imports and the selected public exports
are checked. Wrong-context and moved-alias calls reject before host effects;
valid moves keep physical resource rows and exact wide payloads. Across both
original/observed components, 18 backing resources and two native operations
retire, with observed canonical allocations/operation/driver roots at baseline.
Actual bytes and the exact observer prefix are retained. The preceding helper
compile failure remains separately qualified.

A type-only provider also works when there are no selected synchronous callable
imports. `mixed-resource-type-only-no-sync/` executes the shared resource scope
API during user Runtime initialization and preserves exact u64 values across
ordinary pending I/O and GC. Original and observed components retire both native
operations and their observed adapter state. This one-test run is separate from
the preceding complete ten-test resource run; the current target has eleven tests.

`mixed-resource-current-affected/` retains an intentionally stopped affected run:
six complete targets passed 36 tests, including all ten mixed-resource tests.
The command stopped after two legacy guards failed in earlier CI, so its exit101
and unreached suites remain explicit. `mixed-resource-ci-guard-failures/` retains
those actual CI failures. The corrected guards in
`mixed-resource-guard-alignment/` both pass: synchronous mappings reject async
function kinds, and an async borrowed signature still rejects before Macro
effects. The type-only declaration previously used as a negative is supported.
Fresh emitted artifacts, precise instrumentation relations and qualifications
for older log-only artifacts are retained with the partial run.

`mixed-resource-source-ci-b2/` retains complete source CI with all407unique
integration targets executed:2590tests pass, one obsolete mixed-authority guard
fails,14existing tests remain ignored and none are filtered. All11mixed-resource
tests pass, as does foundation/static/bootstrap verification. The actual checkout
adds only12parent per-run evidence files to b2; all other tracked paths match.
The old negative incorrectly rejected a supported type-only resource. Its
separate correction in `mixed-resource-type-only-authority-guard/` reaches a
positive Macro witness for that declaration and rejects a real async borrow
before effects. The focused test passes at the unchanged compiler4e12e225;
it does not turn the failed complete CI run into a success.

Synchronous exported functions can receive `borrow<resource>` values, including
borrows nested in records and other data. The resource keeps its declared
provider identity. A source borrow is valid through the entire call, including
result projection. It cannot be closed or passed to an `own` parameter. At call
end its token expires and the adapter releases the canonical borrow entries;
the host's owned resource remains alive. Keeping a borrow in an atom or closure
does not extend its lifetime. It stays expired even during a later call that
borrows the same host resource again.

Language exceptions run the adapter's cleanup before propagating. At the pinned
Wasmtime component boundary an uncaught exception becomes `UncaughtException`,
with its original pending exception available for inspection in the Store.
Inspect the error, then retire that Store. Ordinary WIT result errors and caught
language exceptions remain normal values/returns.

Synchronous exports also accept and return `own<resource>`, including nested
values. An incoming owner belongs to Suss until it is explicitly closed or
moved. It may be retained in an atom across calls and GC; returning from the
export does not implicitly close it. Use `try`/`finally` to close an incoming
owner after temporary use. The lexical scope API only registers owners created
inside its body.

Returning an owner transfers it to the host and invalidates every old Suss
alias, preserving the physical host resource identity. All result values and
ownership aliases are checked before canonical result allocation. Result moves
commit after any borrowed-input cleanup, immediately before return. A list
containing the same owner twice rejects before ownership is handed off.

Source functions can implement synchronous resource constructors, methods and
statics when the resource type comes from a selected imported provider. Export
the same interface and map each member path to a source var:

```wit
package example:member-exports;
interface counters {
  resource counter {
    constructor(value: u64);
    read: func() -> u64;
  }
}
world api { import raw: counters; export api: counters; }
```

```clojure
(ns app)
(defn make [value] (provider/open (+ value 1)))
(defn read [self] (+ 100 (provider/read self)))
```

```sh
suss compile app.sus -w api.wit --wit-world api \
  --import 'raw#[constructor]counter=provider/open' \
  --import 'raw#[method]counter.read=provider/read' \
  --export 'api#[constructor]counter=app/make' \
  --export 'api#[method]counter.read=app/read' -o app.wasm
```

The method's implicit `self` is its first source argument and expires when the
call ends. Constructor results follow the ordinary owned-result handoff rules.
The exported type retains the provider's physical identity and destructor;
source bodies can transform values and return ordinary typed result errors.
Resource-bearing records use the declared schemas across these member calls.
This route retains the imported provider's backing state. Local definitions use
explicit source state and destructors as described below. Async resource members
are diagnosed before source macros.

Run the executing independent Rust-host member fixture with:

```sh
cargo +stable test --locked -p suss-compile --test aot_wit -- portable_aot_wit_resource_exports:: --test-threads=2
```

An imported interface may declare only resource types, with no mapped host
functions. The host still supplies each declared type and its destructor.
Suss installs the lifetime operations and canonical drops without adding
component imports beyond the selected world.

A later imported interface may use a resource declared by the selected owning
provider, including a renamed `use` alias. Its types refer to the actual imported
resource identity; the consumer does not install a second destructor. The owner
must precede its consumer. Repeated named imports of a resource-owning interface
have distinct resource types and destructors. Map each selected path, such as
`left#[constructor]counter` and `right#[constructor]counter`, to its own source
var. A handle created by one provider cannot be borrowed or moved to another,
even when both instances use the same WIT schema and carry equal values.

WIT `use counters.{counter}` dependencies refer to the canonical `import counters`,
including when named imports of that interface also exist. Those named instances
do not replace the canonical provider. Exported members and owning values retain
that selected canonical identity. If an exported resource could refer to multiple
named providers without a canonical owner, compilation diagnoses the ambiguity
before source macros. Interfaces declaring only resources also support repeated
imports without function mappings.

Run the independent Rust provider-context fixture with:

```sh
cargo +stable test --locked -p suss-compile --test aot_wit -- portable_aot_wit_resource_contexts:: --test-threads=2
```

The pinned WIT resolver rejects borrowed results. Generalized async/cancellation
lifetimes remain unsupported; local synchronous definitions use the adapter below.
Unsupported selected paths are diagnosed before source macro effects. Full WIT
lifetime interoperability requires those remaining paths.

Canonical WIT map values cannot contain own/borrow handles, including nested
handles. The pinned validator forbids them because duplicate-key conversion
can discard a value. Suss diagnoses this selected schema before source macros.
Resource-bearing records, tuples and lists use their declared supported schemas.


## Source-defined resource state

A resource declared by a selected exported interface can own Suss state directly.
These definitions use a separate local-resource adapter.
Map its constructors/methods/statics with ordinary `--export` mappings, using the
unoptimized synchronous AOT route. The factory
`suss.resource/create` takes the exact selected resource path, arbitrary backing
state and a destructor function; it returns an opaque owner. For example, for an
export alias `api` declaring `counter`:

```clojure
(defn destroy [state] (probe/dropped (:value state)))
(defn make [value]
  (suss.resource/create "api#counter" {:value value} destroy))
(defn read [self] (:value (suss.resource/state self)))
```

Repeated exported instances of a defining interface have distinct resource
identities. For `export left: counters; export right: counters;`, construct them
with `"left#counter"` and `"right#counter"` respectively. Map each instance's
constructor/method/static paths with ordinary `--export` mappings. A handle
created for one cannot be passed to the other's members, even with equal state.
Interfaces declaring only resource types need no member mappings.

Exported consumer interfaces can use the same local resource through multiple
aliases without defining another backing identity or destructor. WIT `use`
dependencies refer to the canonical defining export when named defining aliases
also exist. For `export counters`, its path is the full package/interface name,
such as `"example:api/counters#counter"`. Named aliases do not replace it.
Imported-provider reexports keep their existing nominal identities and provider
destructors when local defining aliases are present.

The implicit method receiver remains an opaque borrowed handle. `state` validates
the handle's ownership/lifetime before reading local backing state. A selected
imported resource cannot be created through this factory or inspected with
`state`; its provider retains that authority. Numbers and collections cannot
stand in for handles. The destructor argument must be a function accepting one argument: the backing
state. Its return value is ignored.

Backing state stays rooted while an external caller owns the resource, including
across GC and owning round trips. Explicit source close, lexical scope cleanup
and actual host resource drop invoke its source destructor once. State can hold
an imported resource owner: the source destructor must explicitly close it.
Dropping a GC reference does not release it. The factory and state accessor are
Runtime capabilities; a Macro may emit their calls without receiving authority
to execute them during expansion.

The adapters distinguish local borrowed representations from imported borrowed
table entries. Local method borrows still expire at call end; retaining one does
not extend its lifetime. Source language exceptions inside lexical scopes run
cleanup. This synchronous API does not suspend a scope or provide cancellation
cleanup. Async resource members diagnose before source macro effects.

Retire the Store when an error escapes a component call or resource drop. At the
pinned Wasmtime version, even a Rust `ResourceAny` type mismatch during lowering
can leave the instance unenterable. The fixture uses a separate Store for that
negative control and reads only an independent effect probe after retirement.
Caught source errors and WIT `result::err` values remain normal returns.

Run the independent Rust-host controls with:

```sh
cargo +stable test --locked -p suss-compile --test aot_wit -- portable_aot_wit_local_resources:: --test-threads=2
```

The test-only backing-pool and canonical-memory observers preserve the original
component as an exact prefix and add read-only functions. These functions are
not part of the selected production WIT world. Commands, failures, source
qualifications and actual artifact identities are retained under
`results/m5-wit-adapters/local-resources-*/`.

Run the independent local export-context controls with:

```sh
cargo +stable test --locked -p suss-compile --test aot_wit -- portable_aot_wit_local_resource_contexts:: --test-threads=2
```

The fixture checks distinct exported types/state, canonical dependencies,
imported reexports, resource-only interfaces, actual host drop and source close.
Original and observed components each execute 10,000 mixed success/error scopes,
checking reverse destructor order, bounded backing slots and zero live backing
roots/canonical allocations. A separately retired wrong-instance Store verifies
rejection before source effects. Source-qualified commands and seven actual
artifacts are retained in `results/m5-wit-adapters/local-export-contexts-expanded/`;
canonical-dependency and mixed-import originals are explicitly validated-only.


Asynchronous freestanding owned-handle transport has an experimental adapter in
worlds with selected pending imports. It uses the same imported-resource carrier:
old aliases become moved before the host call can remain pending, returned owners
require explicit source close, and an owner returned through an async export
belongs to its caller. A private task lease retires an imported owned result if
its source task is cancelled before claiming the Ready payload. It does not
change ordinary future settlement or make resource carriers source-constructible.

`async-owned-validated-bridge/` and `async-owned-result-leases-null-type/` retain
executing direct import/export and Ready/unclaimed source-child controls. These
small original/observed runs are not complete owned-async conformance evidence:
nested/authority/atomicity coverage, canonical caller and cleanup races, private
lease capacity,10000scope stress, generated Rust/fault and complete affected/
workspace verification remain required. Borrowed asynchronous handles, async
resource members/local definitions and task-spanning lexical scopes still require
their separate adapters.

Public file AOT accepts imported owned handles on asynchronous freestanding
exports with no selected asynchronous imports. These worlds use the continuation
driver and shared carrier; source async functions return task futures. Type-only
providers and synchronous constructor/method mappings are supported. No dummy
host call or hidden import is introduced. Results belong to the caller; returning
an owner invalidates old source aliases. Source `close!` rejects moved/closed
aliases and retires a live owner through its declared canonical destructor.

Run `cargo test --locked -p suss-compile --test async_runtime -- compiled_wit_async_owned_standalone:: --test-threads=2`.
`SUSS_STANDALONE_OWNED_SCOPES=16` selects a small relay control; its default is
10,000 per original/observed variant. The independent Rust fixture uses
`SUSS_STANDALONE_OWNED_RUST_SCOPES` with the same bounds/default. Its caller
checks physical guest state, exact nested values, explicit destructor counts,
typed-error disposal and observable caught-source-error effects. Rebuild commands
and upstream license provenance are in
[the fixture README](../../tests/fixtures/wit-standalone-owned-rust/README.md).
The canonical cancellation control suspends on pure source futures, cancels a
Pending invocation through event6, awaits its source `finally` and closes its
owner before acknowledgment while a sibling remains Pending. The sibling then
returns its original physical owner for explicit caller disposal. Its default
matrix uses body depth 32/cleanup depth 4 and 100 million fuel per call.
`SUSS_STANDALONE_CANCEL_HIGH_WORK=1` selects a separate original/same-export,
one-call depth 128/16 diagnostic with 1 billion fuel. Earlier failures at larger
work depths retain their recorded fuel limits. Native read/destructor errors and
real VM traps at export allocation/write/commit boundaries retire the complete
failed Store before Rust-only trace inspection, including a pending sibling.
Source catch handlers do not recover native/VM failures or replay ownership.
Observed counters measure Suss canonical/task roots and resource backing, not
whole Rust guest heaps.

Named exported interfaces preserve their own type scope: declaring a record
inside an interface does not add that record to the world root exports.
Canonical provider versions and resource aliases retain nominal identity across
source futures. Complete argument validation precedes ownership moves, including
duplicate owners, wrong provider/type, malformed nested data and invalid later
arguments. Rejected calls leave earlier owners usable; successful transfers
invalidate all old aliases. Argument expressions retain source evaluation order.
Malformed export results are rejected before a typed caller receives owners.
Discard the failed Store before inspecting native traces; do not reenter it for
recovery or diagnostics. Declared typed `result::err` values remain normal results.

Lifetime operations remain unavailable to Macro execution. An inline Macro can
quote a synchronous Runtime scope call; the fixture uses explicit qualified AOT
mappings for provider vars, rather than requiring Runtime-only providers as Macro
source namespaces. Such a quoted synchronous scope does not establish a scope
whose lifetime spans suspension.
Borrowed async handles, async resource members/local definitions and typed
endpoints retain their explicit unsupported diagnostics.

Imports with a declared owned result protect their Pending completion from source
`resolve!`/`reject!`. Once Ready, later resolve/reject/cancel attempts return false
without replacing or claiming the result. Task cancellation still retires an
unclaimed owner; an already claimed carrier follows its explicit close lifetime.

`async-owned-full-key-controls/` executes16normal and16Ready/unclaimed cancellation
scopes per original/observed variant. The observed variant reads actual private
lease rows and retained capacity: two before cancellation, one for the pending
sibling, zero after cleanup, at no more than two reusable slots. Export round-trip
retirement is also observed. A separate core Runtime test preserves every bit of
invocation keys, including negative/high-bit values, without aliasing scope0/1.
Its core artifact and all actual component/prefix identities are retained. This
is not a WIT high-key caller or10000scope stress claim; the broader ownership and
canonical-cancellation corpus remains required.


The default `async-owned-leases-stress/` run executes10000normal pair scopes and
10000Ready/unclaimed source-child cancellation scopes per original/observed
variant, with independently varied exact wide values and normal outcomes. Actual
physical identities, moved aliases, drops, GC and healthy observed retirement
pass, including two reusable private lease slots after every scope. All six actual
components, three exact observer prefixes and the clean-head input receipt are
retained. This does not establish cleanup-created owned-future or canonical
caller/returned-unlifted races, generated Rust/fault or full profile acceptance.

Owned completions started inside cancellation `finally` keep their source task
and canonical invocation identity. A consumed cancellation request lets that
cleanup run and await its own I/O. If its task then fails or becomes cancelled,
unclaimed completions are retired; a result explicitly awaited and closed by
cleanup is retired by that source cleanup exactly once.

The actual compiled-source regression in
[`async-owned-finally-pending-before-runtime`](../../results/m5-wit-adapters/async-owned-finally-pending-before-runtime/README.md)
first reproduces an orphaned pending completion after its task becomes cancelled.
The core factory here represents no WIT provider or physical resource. Its fix
is separately exercised by the actual public-AOT native provider in
[`async-owned-finally-consolidated-restored`](../../results/m5-wit-adapters/async-owned-finally-consolidated-restored/README.md):
16 scopes per original/observed artifact for each unclaimed and awaited cleanup
variant, exact wide values, exact destructor ordering and six backing and
operation drops per cleanup scope, a still-pending unrelated sibling, and observed zero
canonical allocations, operation/driver roots and live leases after each scope.
Lease capacity stays at two and native table capacity at four. Raw failed test
setup experiments and the source-qualified before/fix artifacts are retained.
The earlier 10,000-scope stress uses its recorded pre-fix implementation and does
not certify this subsequent runtime change or canonical event6, nested ownership,
provider contexts, generated Rust async-owned adapters or fault acceptance.


The actual Returned-before-copy cancellation experiment in
[`async-owned-returned-receipt-driver-control`](../../results/m5-wit-adapters/async-owned-returned-receipt-driver-control/README.md)
passes 16 scopes each in four native-provider variants: ordinary versus forced
source-completion cancellation, each original/observed. The test wrapper runs
actual source cancellation before forwarding a canonical Returned callback,
retaining every production core module unchanged; its observed extension alone
is append-only. Both owners return the same physical backing, the cancelled
unlifted result drops once, the unrelated sibling stays pending, and all observed
canonical allocations, journal/driver roots and leases retire to baseline.
This is not an actual canonical event6 caller cancellation test. Five executed
artifacts, two exact observer prefixes and the earlier setup failure are retained.


Canonical cancellation retires unclaimed owned import results associated with the
cancelled invocation after its source cleanup is terminal and before ACK, even
when those results were created outside a source task. Deferred cancellation of
an already-running `finally` preserves its awaited owned completion, using the
actual continuation cleanup state. A sibling invocation retains its owners.

The actual [canonical event6 matrix and affected suites](../../results/m5-wit-adapters/async-owned-event6-affected/README.md)
execute twelve same/different-export, original/observed body/cleanup cases and
all 73 tests across eight whole targets at compiler `27840529`. A pure guest
status probe proves Ready; a native observation follows actual subtask.cancel.
Both cancellation-created and already-awaited cleanup read and close the exact
native resource before ACK. The matrix checks 56 backing/I/O drops, 32 canonical
destructor attempts, pending sibling isolation and zero final allocation,
journal, driver and live-lease counts, with three reusable lease slots and at
most four native resource table slots. The source observer is append-only;
the composed observed caller is not. Exact nested source bytes and the checked
WAT/binary correspondence are verified. Failed before/fix captures remain
separate, and failed Stores are consumed before Rust-only trace inspection.

The [standalone diagnostic guard control](../../results/m5-wit-adapters/async-owned-standalone-legacy-ci-guard/README.md)
passes both resource-export tests, retaining pre-Macro rejection and the positive
resource-member execution. The [older complete CI](../../results/m5-wit-adapters/async-owned-source-ci-2735/README.md)
genuinely fails its obsolete expected diagnostic; its successful companion and
other partitions do not turn that run into a passing workspace claim.


Cancelling an owned export after its source future becomes Ready but before
canonical result handoff preserves an owner that source has already claimed and
retained. The source future keeps its Ready outcome; canonical cancellation
intent still produces cancellation ACK. Source can read and explicitly close
that retained owner after ACK. A sibling's own result can then transfer through
actual canonical task.return into a typed host resource for caller disposal.
The [Ready-root and paired export controls](../../results/m5-wit-adapters/async-owned-export-whole-control/README.md)
execute64 same/different-export, original/observed cancellation scopes with
independently varied wide values, real constructor inputs, exact physical Box
identity and healthy final adapter roots. Neither source nor caller resource
ownership is represented by a made-up numeric handle.

The normal own-export control now executes overlapping typed caller round-trips
with independent payload cycles, opposite completion orders, old-alias rejection
before and after await, and caller-owned disposal without Source destructors.
`SUSS_ASYNC_OWNED_EXPORT_SCOPES` defaults to10,000 and accepts at least16 scopes;
the initial control explicitly runs16 per variant. The separate
[default stress](../../results/m5-wit-adapters/async-owned-bidirectional-default-stress/README.md)
executes10,000 normal import pairs,10,000 concurrent own-export pairs and10,000
source-child cancellation scopes EACH original/observed variant. All seven tests
pass at frozen b2e5a91b/compiler27840529 with4,442 unchanged inputs/HEAD/tools.
The three large corpora check160,000 physical backing and native-operation drops;
Ready/event6/finally/receipt controls add824 each. All23 executing artifacts/nine
Source observer prefixes and exact nested caller checks are retained. Composed
observed callers are not prefixes. Nested/context/authority/fault/generated-Rust
interoperability acceptance remains separate.


Owned async inputs and results also execute inside records and tuples nested in
lists, options and typed results, using the ordinary [WIT value mappings](wit-values.md).
The [native nested control](../../results/m5-wit-adapters/async-owned-nested-joint-controls/README.md)
uses `option<list<parcel>>`, where each parcel contains an owned counter and a
`tuple<u64,string>`, in both async directions. Some-full, Some-empty and None stay
distinct. Old aliases remain moved after typed errors and after the original
physical owner returns. A caught source exception can retain the owned reply
without changing its identity or explicit caller-disposal lifetime.

Malformed later fields/arguments, duplicate owners, closed aliases and numeric
stand-ins reject without moving earlier owners or entering the provider. Source
argument effects retain their normal order. The
[precisely counted control](../../results/m5-wit-adapters/async-owned-nested-arguments-positive/README.md)
observes the actual canonical allocator: the valid pending nested sibling
establishes a positive24-call baseline. All14 invalid calls and their async
no-op controls each add2 ordinary boundary allocations; rejection adds0 extra
allocations. Original and append-only observed components execute
independently; the counted core-module patch is not an append-only prefix.
Healthy allocation/journal/two-driver/lease state and bounded native slots are
asserted. These are16-scope/14-case controls, not the10,000 default nested stress
or complete async-owned conformance. Execute the focused controls with:

```sh
SUSS_ASYNC_OWNED_NESTED_SCOPES=16 cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_owned_nested:: -- --test-threads=2 --nocapture
```


The independent [generated Rust ownership control](../../results/m5-wit-adapters/async-owned-generated-root-type-control/README.md)
executes a pinned wit-bindgen0.61.1 caller and resource provider around the exact
Suss component. The provider checks actual state address, identity and value
before/after genuine pending native I/O; its caller disposes the first returned
owner before acknowledging release of its pending sibling. Exact nested values,
Some-full/Some-empty/None, typed errors, physical backing counts and healthy
Suss allocation/journal/driver/lease retirement are asserted. Sixteen scopes per
original/observed variant pass. The source/component manifest and fresh locked
build/componentization receipts qualify the actual generated glue. The caller's
root named `parcel` import is bound to the exact provider type, retaining the WIT
`use` dependency. All three nested component bytes are preserved unchanged.
This is a focused control; default10,000 stress and remaining context/authority/
fault/full-workspace acceptance stay separate. Use
`SUSS_ASYNC_OWNED_RUST_SCOPES=16` with the focused generated fixture test for the
small control; omit that override for its10,000 default. The independent fixture
README documents fresh build overrides and `scripts/test-wit-interop.sh`.


The [full native and Rust nested stress](../../results/m5-wit-adapters/async-owned-nested-native-rust-default-stress/README.md)
executes the unmodified10,000 native nested and10,000 generated-Rust scopes EACH
original/observed variant, plus the complete argument control. All three tests
pass in840.697s with4,598 unchanged inputs/HEAD/tools at frozen fadcc12f. Across
the two large corpora53,344 physical backing drops and80,000 native-operation
drops are checked, with actual observed healthy roots/bounded slots. All11
executed artifacts, three exact Source prefixes and six exact nested component
relationships are retained. This does not supply the remaining context/type/
authority/fault/workspace acceptance.

Owned asynchronous transport also executes with a canonical type-only resource
provider and a named async factory, with no synchronous callable mappings.
The [explicit/implicit dependency control](../../results/m5-wit-adapters/async-owned-type-only-dependency-controls/README.md)
checks both an explicit provider import and the resolver's automatic canonical
dependency. Public surfaces retain only the selected types/maker imports and run
export. Physical identity and exact wide values survive make/relay, followed by
explicit Source close or native consume; moved/closed aliases reject before
provider effects. Initializer async authority and mapped-root seals remain
active, with healthy adapter retirement and one reused native slot. Four
explicit/implicit x original/observed variants each execute16 scopes. These are
positive dependency controls; wrong-provider/type rejection and remaining
pre-Macro/fault/full-workspace checks stay separate.


The [named ownership context control](../../results/m5-wit-adapters/async-owned-named-contexts-journal-controls/README.md)
uses distinct native Rust types for each resource from two instances of one WIT
interface. Wrong-provider/type inputs reject before provider entry, preserving
the rejected owners for later valid moves/close. Returned owners retain their
nominal context and exact physical identity; moved aliases stay unusable. Both
original/observed variants execute16scopes with healthy roots, three native slots
and two leases. The aggregate journal has512 fixed slots for eight imported
callables, each with64 slots. No synchronous callable is required.

The [owned pre-Macro guard](../../results/m5-wit-adapters/async-owned-authority-qualified-borrow/README.md)
retains a positive effectful-Macro witness for the supported complete profile,
then rejects17invalid mapping/namespace/function-kind/borrow/map/typed-endpoint/
local-resource cases before that witness. Borrowed results remain a specific
pinned WIT resolver error. These guards preserve the current bounded profile;
they do not supply the separate async borrowed/member/local/endpoint adapters.


A [nested Returned-callback race](../../results/m5-wit-adapters/async-owned-nested-receipt-initial/README.md)
executes source cancellation before the production callback reads/lifts a result
containing two owned counters inside a list of records. Both canonical owners
drop exactly once before storage retirement, while an unrelated two-owner
sibling remains pending and later returns its same physical owners. Four
control/race x original/observed variants execute16scopes each with exact
retirement and bounded slots. The ordering wrapper retains every original
compiler core module unchanged; it is not a production prefix and is separate
from the real canonical event6 corpus.

The [native/VM fault matrix](../../results/m5-wit-adapters/async-owned-nested-faults-initial/README.md)
executes operation, completed serialization/before-commit, lifted/before-receipt,
returned-data FREE and destructor failures in original/observed variants.
All ten failed Stores are consumed before Rust-only trace inspection, including
pending sibling backing. No recovery constructor, replay or diagnostic guest
reentry occurs. Canonical destructor attempts and physical backing teardown are
separate: destructor failures attempt once, and whole-Store retirement releases
remaining backing. VM cases insert one actual unreachable instruction in one
codec function; all other sections/functions/original instructions stay
byte-identical. Healthy guest counters are not queried after failure.

The [complete14-test control](../../results/m5-wit-adapters/async-owned-complete-controls/README.md)
passes with explicit16scope overrides at unchanged compiler27840529. It precedes
the separate nested two-owner callback test and does not replace the genuine
10,000default stress receipts or complete workspace verification.

Standalone execution qualifications and actual artifacts are retained separately:
[small observed/legacy resource controls](../../results/m5-wit-adapters/async-owned-standalone-guards-byte-offset-control/README.md),
[default relay stress](../../results/m5-wit-adapters/async-owned-standalone-default-stress/README.md),
[synchronous-provider lifetime control](../../results/m5-wit-adapters/async-owned-standalone-sync-provider-control/README.md),
[independent Rust/caught-error control](../../results/m5-wit-adapters/async-owned-standalone-rust-catch-witness-control/README.md),
and [existing async regressions](../../results/m5-wit-adapters/async-owned-standalone-current-affected/README.md).
The original unsupported baseline and earlier fixture experiments preserve their
own sources and unreached-step qualifications in the adjacent per-run records.

Standalone owned exports can await a source-created completion and resume when a
selected synchronous export settles it. This also applies when an export returns
the completion directly. Settlement queues work without evaluating its waiting
continuation inline. The shared driver arms a private canonical `future<void>`
signal before pumping/polling; it consumes read events and retires both signal
ends before dropping the invocation's waitable set. The private signal introduces
no WIT imports and does not implement public typed future transport.

The [owned passive-completion control](../../results/m5-wit-adapters/owned-passive-completion-repeated-wake-counts/README.md)
executes 64 scopes EACH original/observed and task/direct-root variant. It checks
GC while a gate is Pending and after return, exact native backing address/value,
one reused native slot, and zero observed wake/driver/canonical/journal/lease
state after every return. The original four-case failure on compiler `efa101b1`
and the first helper's unchecked GC Result remain explicitly qualified. Existing
cancellation, default stress and whole-workspace receipts retain their own exact
source qualifications.


A synchronous export calling public `suss.async/cancel!` on a Source task also
publishes a private canonical wake after accepting cancellation. The cooperative
scheduler then runs its finally block, including awaited cleanup, without inline
continuation evaluation. Protected cleanup requeue publication signals as well;
false/repeated cancellation remains a no-op. The
[parked Source-cancellation regression](../../results/m5-wit-adapters/owned-passive-source-cancel-publication-notify/README.md)
checks exact owner disposal before the target result while an unrelated sibling
stays Pending, both same/different exports, checked Pending/return GC, two reused
native slots and zero healthy Source/driver/wake/canonical/journal state. Its
internally instrumented variant retains all original production instructions but
is explicitly not an original component prefix. Startup wake events can mask this
path, so the control drains quiet guest-fuel turns and additionally observes zero
written wake flags/Source dispatch work before cancelling.

The [complete native imported-borrow corpus](../../results/m5-wit-adapters/async-borrowed-native-default-corpus/README.md)
executes all 12 selected native borrowed tests at b85066e0/compiler d3750145, with
35 unrelated/already separately checked Rust tests filtered. Twenty-two stress
configurations each use the genuine 10,000-scope default: 220,000 scopes, 580,000
physical backing disposals and 320,000 I/O disposals. Fixed malformed/canonical
cancellation/fault matrices retain separate actual counts. All 55 artifacts,
22 observer prefixes, twelve allocator core patches, three VM instruction patches
and two exact Source/caller compositions verify independently. This ancestor
capture supports imported loans; it does not certify incoming async exports,
a descendant compiler, complete workspace CI or independent review.

The [current combined incoming-borrow control](../../results/m5-wit-adapters/async-borrowed-export-current-seven-controls/README.md)
rechecks all seven incoming tests at compiler379cf2c after the member-publication
repair. All selected16-scope lifetime profiles pass alongside eight AOT probes and
the phase authority controls:288overlapping pairs,576caller disposals,512native I/O
and64Source completions. Thirty actual components, nine exact Source prefixes,
nine pinned Rust source hashes and two exact Rust compositions verify. This is
selected focused coverage;47other tests are filtered. It is not complete workspace,
genuine default stress, cancellation/ACK, invalid-input allocation or fault acceptance.

Outgoing async arguments are fully projected and checked before canonical
handoff or transfer allocation. Closed/moved/forged/wrong-provider/expired values,
illegal ownership transfers of incoming views, malformed nested fields and later
argument failures preserve earlier owners and Source evaluation order. The
[incoming argument matrix](../../results/m5-wit-adapters/async-borrowed-export-argument-allocation-split-source/README.md)
and [affected mixed/nominal controls](../../results/m5-wit-adapters/async-borrowed-export-argument-affected-controls/README.md)
retain exact real canonical/import-frame allocator-entry comparisons.

Incoming asynchronous views remain live while a canceled Source child executes
its finally block, including awaited borrowed cleanup. The enclosing export drains
nested target loans before its scope expires. Saved expired views reject before
native access, and an unrelated Pending sibling retains its independent scope.
The caller keeps ownership and explicitly disposes its own resources. The
[Source cancellation fixture](../../results/m5-wit-adapters/async-borrowed-export-source-cancel-independent-shapes/README.md)
executes both orders, cleanup modes and same/different exports independently.

Canonical cancellation uses the same scope retirement boundary. The
[canonical caller fixture](../../results/m5-wit-adapters/async-borrowed-export-canonical-ready-source-completion/README.md)
owns two native resources and borrows them into Suss subtasks. After the canceled
status (4), a native witness requires both backings still alive and target/cleanup
I/O drained; only then does the caller drop its target and observe ACK. Its
sibling remains Pending and readable. A nested import becoming Ready does not
expire the parent incoming view: the fixture measures actual Source Ready status
while the parent awaits an independent Source completion, then cancels it and
awaits cleanup. Both private drivers and canonical/journal/result state retire.
The new caller deliberately adds ownership parameters and explicit drops; each
composition preserves its new caller cores and embeds generated Source exactly.

Run the focused native cancellation controls with:

```sh
SUSS_ASYNC_BORROWED_EXPORT_CANCEL_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources async_borrowed_exports::lifetimes::source_cancel:: \
  -- --test-threads=2 --nocapture
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_exports::lifetimes::event6:: -- --test-threads=2 --nocapture
```

The Source cancellation test defaults to 10,000 scopes per variant; the explicit
16-scope evidence does not establish that default. The canonical test has a fixed
four-mode matrix and is not a stress counter. Per-run sources retain exact native/
GC/artifact qualifications. Native/VM fault handling, wider independent Rust
cancellation/input profiles, genuine defaults and complete acceptance retain
separate evidence requirements. Boundary/driver counters do not measure whole
heaps or RSS.


Unexpected native or VM failures during incoming borrowed calls bypass Source
`catch`. Consume the entire failed Store before inspecting native traces; guest
recovery, guest diagnostics, GC and replay do not apply after that failure.
Physical Store teardown is distinct from a canonical owner destructor. The
[incoming-scope failure fixture](../../results/m5-wit-adapters/async-borrowed-export-native-vm-faults-entry-counts/README.md)
separates catchable Source errors from native operation/destructor errors and
actual result WRITE/READ/FREE traps. Its caller-owned backings have no callee
canonical destructor; a separate Source-owned cleanup resource supplies the
native destructor fault. Fixed cases and default stress retain separate evidence.


An independent generated Rust consumer can own resources through a Suss-exported
interface and call its constructor/getters, implicit async receivers and static
members with recursive borrowed packets. The [recursive/member fixture](../../results/m5-wit-adapters/async-borrowed-export-nested-rust-active-leaves/README.md)
routes the complete service API through Suss, independently checks actual guest
addresses and validates every saved borrowed leaf active before release and expired
after return. Typed/caught Source errors and ordinary projected assoc/conj reports
preserve exact Rust data. Caller disposal keeps a Pending sibling independent.
The focused command uses SUSS_ASYNC_BORROWED_EXPORT_NESTED_RUST_SCOPES=16; its
default is 10,000 per method/static variant. Build/componentization and actual
runtime captures remain separate. Zero async imports and genuine default stress
require their own evidence.


Recursive incoming scopes can also suspend entirely on Source completions with
zero selected WIT async imports. The [independent Rust zero-import fixture](../../results/m5-wit-adapters/async-borrowed-export-zero-rust-prepared/README.md)
verifies actual Pending status, no-inline/first/duplicate completion outcomes,
every live/expired leaf, caller-only disposal and a Pending sibling through
same/different exports. Native async wait is forbidden; GC gates run only after
the caller sees both real completions queued, and later after target disposal.
Use SUSS_ASYNC_BORROWED_EXPORT_ZERO_RUST_SCOPES=16 for focused evidence; its
10,000-scope default and complete acceptance retain separate gates.


An incoming asynchronous borrowed view cannot be returned as an owning WIT
result, directly or inside result<own<resource>,string>. A newly created owner
can be returned. The [owning-result control](../../results/m5-wit-adapters/async-borrowed-export-owning-result-resource-guard/README.md)
executes both cases and identifies the actual ownership guard. An uncaught
component exception consumes the failed Store before native-only diagnostics;
caller backing teardown does not imply a callee owner destructor. Run the
async_borrowed_exports::lifetimes::own_result:: filter in the
compiled_wit_async_owned_resources integration target for these fixed controls.


Run the native incoming-borrow corpus at its 10,000-scope defaults with:

```sh
cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources \
  async_borrowed_exports:: -- --skip async_borrowed_exports::generated_rust:: \
  --test-threads=2 --nocapture
```

The [native default capture](../../results/m5-wit-adapters/async-borrowed-export-native-default-corpus/README.md)
executes all 18 stress variants and the fixed input/cancellation/ownership/fault
matrices. It retains exact sources, outcomes, component bytes and standalone
proofs. Generated Rust variants use the separate async_borrowed_exports::generated_rust::
filter; they are excluded from this native command. At the parent compiler379cf2c, supported incoming borrowed
root exports reach ordinary user Macro expansion, while local async members still
reject before Source effects; that earlier capture does not certify the later
local adapter. The [complete resource-export guard
control](../../results/m5-wit-adapters/async-borrowed-export-resource-guard-current/README.md)
retains both that phase distinction and the existing synchronous runtime behavior.


The [incoming-scope/Ready-owning-result control](../../results/m5-wit-adapters/async-borrowed-export-ready-owned-focused/README.md)
executes 32 focused pairs at unchanged compiler 379cf2c. An incoming borrowed
receiver remains valid while its nested owning import is Ready but unclaimed.
Claim or Source child cancellation retires the donor and target scope before the
caller disposes its own backing; a sibling remains Pending and its view stays
live. Native id/value/address checks, 128 physical destructors, 64 callee canonical
donor drops, invalid late claims and expired-view rejection before Native access
pass. Two artifacts and one exact prefix verify. The explicit 16-scope override
is separate from genuine defaults and canonical ACK/SDK/full-workspace acceptance.

```sh
SUSS_ASYNC_INCOMING_READY_OWN_SCOPES=16 cargo test -p suss-compile --locked \
  --test compiled_wit_async_owned_resources \
  async_borrowed_exports::lifetimes::ready_owned:: -- --test-threads=2 --nocapture
```

Omit this override to select 10,000 pairs per original/observed variant.


The [genuine incoming-scope/Ready-owning defaults](../../results/m5-wit-adapters/async-borrowed-export-ready-owned-default/README.md)
execute 20,000 pairs at unchanged compiler 379cf2c: 40,000 Native owning operations,
80,000 physical backing destructors, 40,000 callee canonical donor drops and 40,000
explicit caller disposals. Claim/cancel cases alternate and every observed
Ready/unclaimed lease transition is checked. The live process has no scope
override; two artifacts, one exact prefix and the complete Source/WIT profile
verify. This supplements the earlier native and SDK captures with the additional
incoming-view/Ready-owned-result combination, without reclassifying their scopes
or claiming complete workspace/review acceptance.

Asynchronous methods over Source-defined resources can retain their Source state
and incoming borrowed views across native suspension and GC. The caller keeps
ownership and uses canonical destruction; the callee's saved views expire at
return. A borrowed view cannot acquire close or owned-waiter authority. The
[executed local method control](../../results/m5-wit-adapters/async-local-resource-runtime-method-yield/README.md)
checks real guest destruction while another call is Pending, Source state identity,
independent expiry and reuse of two backing slots. Its focused command is:

```sh
SUSS_ASYNC_LOCAL_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources \
  lifetimes::caller_owns_local_state_while_borrowed_methods_suspend_and_expire \
  -- --test-threads=2 --nocapture
```

The method control uses one named local defining interface and native I/O.
Its default is 10,000 scopes per original/observed variant, separate from its
explicit focused evidence. The [recursive local control](../../results/m5-wit-adapters/async-local-resource-recursive-cooperative-controls/README.md)
also executes static and freestanding borrowed calls through named/canonical
interfaces, with native I/O or Source completions and zero selected async imports.
Records containing repeated borrowed leaves in options, lists, results and tuples
retain their state and nominal identity. Independently decoded wide/Unicode/NUL
fields, normal/typed/caught Source outcomes, both completion orders, all saved
leaf expirations and real caller destruction with a Pending sibling execute.
Its focused command selects 16 pairs for each of 16 original/observed variants:

```sh
SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::recursive:: \
  -- --test-threads=2 --nocapture
```

Omitting this override selects 10,000 pairs per variant; the linked command
executes 16. The native Rust embedding yields Pending between scheduling probes,
so canonical callbacks for Source loop backedges can run. Repeated Ready-only
synchronous probes can starve that driver; the [minimal ordinary-loop control](../../results/m5-wit-adapters/async-local-resource-minimal-future-doseq-host-yield-actual/README.md)
executes the same Source/WIT inputs at unchanged compiler after a test-only host
yield. The original inline Source loops remain in the resource regression.

The complete-mapping local method/static selections reach positive Macro
witnesses; incomplete mappings still reject before Macro effects. The current
resource-export guard and synchronous implementation both pass in the linked
recursive/phase command. Earlier failures retain their own heads and unreached
cases. The [sixteen-profile AOT matrix](../../results/m5-wit-adapters/async-local-resource-first-backing-adapter/README.md)
validates additional owning/method signatures, but encoding/validation does not
establish their runtime lifetime behavior. Other local owning/data profiles,cancellation/ACK,invalid inputs and native/VM
failures require their own executing controls; the first owning and independent
Rust profiles are described below. The synchronous lexical scope API does not provide a general
asynchronous cleanup scope.

The [local owning-transfer control](../../results/m5-wit-adapters/async-local-resource-owning-state-first-control/README.md)
executes a named local `own<counter>` parameter and result across Pending native
I/O. Source retains its actual map while it owns the transferred resource, then
moves that alias into the returned caller owner. The caller reads and canonically
drops the returned owner while its sibling remains Pending; saved Source aliases
stay moved. This focused command selects16pairs per original/observed variant:

```sh
SUSS_ASYNC_LOCAL_OWN_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::owned:: \
  -- --test-threads=2 --nocapture
```

The [independent Rust caller](../../results/m5-wit-adapters/async-local-resource-independent-rust-first-runtime/README.md)
uses pinned generated bindings to call the real Source service's constructors,
getters,async borrowed receiver methods and statics. Recursive data,normal/typed/
caught Source results,exact wide/Unicode/NUL data,active/expired saved leaves and
real caller Drop with a Pending sibling execute both with Native I/O and with
zero selected async imports. Its actual Source maps are not imported Rust Boxes.
The locked build and the four exact Source/consumer compositions retain separate
proofs. Select its16-pair override with:

```sh
SUSS_ASYNC_LOCAL_RUST_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::generated_rust:: \
  -- --test-threads=2 --nocapture
```

Both controls default to10,000pairs per variant when their overrides are omitted;
the linked focused captures execute16. They do not establish Source/canonical
cancellation,invalid-input/native-VM matrices,other owning/data/SDK profiles or a
general task-spanning lexical scope API.


The [complete local native default corpus](../../results/m5-wit-adapters/async-local-resource-native-default-corpus/README.md)
executes all four selected native tests at compiler a46ca886, with two other tests
filtered. Twenty variants each run 10,000 overlapping pairs: 200,000 pairs,
400,000 caller canonical Source destructors, 240,000 Native I/O operations and
160,000 Source completions. Recursive variants check 864,000 borrowed leaves
active and expired. Twenty-one artifacts, ten exact prefixes and eight
independently reconstructed Source/WIT profiles verify. The recorded live process
has no scope override. Pool/journal/result/driver bounds are checked per pair;
these observations do not measure whole heaps/RSS. The SDK default corpus,
cancellation/ACK, invalid-input/native-VM matrices and complete workspace checks
retain separate qualifications.

Run the native corpus at its genuine defaults with:

```sh
cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes:: \
  -- --skip lifetimes::generated_rust:: --test-threads=2 --nocapture
```

Unset `SUSS_ASYNC_LOCAL_SCOPES`, `SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES` and
`SUSS_ASYNC_LOCAL_OWN_SCOPES` to select those defaults. The generated Rust corpus
uses the separate `lifetimes::generated_rust::` filter and
`SUSS_ASYNC_LOCAL_RUST_SCOPES`; its linked 16-pair capture remains distinct.


[Local Source cancellation](../../results/m5-wit-adapters/async-local-resource-source-cancel-focused/README.md)
executes96focused pairs at unchanged compiler a46ca886: body-only, newly awaited
cleanup and already-entered cleanup, both target orders, original/observed. Views
retain actual Source state identity through cleanup and expire before Native
access; real target destruction leaves a Pending sibling. All192Source destructors,
256Native I/O operations and64awaited cleanups retire to the asserted bounds.

[Real local canonical cancellation/ACK](../../results/m5-wit-adapters/async-local-resource-canonical-event6-range-fixed/README.md)
executes16fixed cases with32Source destructors and44I/O operations. Saved target
views expire before the caller reads and destroys its own target handle; the
sibling stays Pending through ACK. Body/new/entered cleanup and ordinary
Ready/unclaimed results execute through the actual canonical protocol. Five
artifacts, an exact Source prefix and two exact Source/caller compositions verify.
The initial test-composer Rust range error remains a separate pre-AOT failure.

These commands preserve Source map identity, caller ownership and bounded private
observations; they do not establish owning-Ready cancellation, SDK/genuine stress,
invalid-input/Native-VM matrices or full workspace/review acceptance.

```sh
SUSS_ASYNC_LOCAL_CANCEL_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::source_cancel:: \
  -- --test-threads=2 --nocapture
cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  lifetimes::event6:: -- --test-threads=2 --nocapture
```

Source cancellation defaults to10,000pairs per variant when its override is
omitted; the linked command executes16. The canonical matrix has16fixed cases.


[Repeated local async aliases with imported backing](../../results/m5-wit-adapters/async-local-resource-mixed-alias-two-drivers/README.md)
execute32focused pairs at unchanged compiler a46ca886. Two aliases of one WIT
schema become distinct runtime local types, each backed by actual imported
Box owners. Sixty-four caller Source destructors and64physical backing destructors
execute; exact id/value/address, Source map identity, nominal guards, independent
expiry and real destruction with a Pending sibling pass. Two artifacts, one
prefix and both private-driver bounds verify. The initial inherited one-driver
observer assertion remains a failed command; the fixture now requires exactly
two. These focused results do not establish the separate genuine-default, SDK,
cancellation/input/Native-VM or full-workspace/review gates.

```sh
SUSS_ASYNC_LOCAL_MIXED_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::mixed:: \
  -- --test-threads=2 --nocapture
```

Omit the mixed-scope override to select10,000pairs per original/observed variant.


[Local Native/VM failure controls](../../results/m5-wit-adapters/async-local-resource-native-vm-two-drivers/README.md)
execute four healthy controls and ten failed Stores at unchanged compiler a46ca886.
Native-operation/cleanup errors and actual WRITE/READ/FREE VM traps consume the
whole Store before Native-only traces; no guest recovery, diagnostics, GC or replay
follows failure. Both calls enter once, the sibling is never released and20Native
I/O guards drop. The two explicit cleanup-destructor attempts remain distinct from
caller Source destruction and physical Store teardown. Thirteen artifacts,six
exact prefixes and three one-byte VM patches with matching first trap frames
verify. The initial observer-discovery failure is separately retained. SDK/default,
input/owning-Ready and complete workspace/review gates are separate.

```sh
cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  lifetimes::faults:: -- --test-threads=2 --nocapture
```


[Explicit Source close after local suspension](../../results/m5-wit-adapters/async-local-resource-explicit-close-focused/README.md)
executes32focused normal/typed/caught pairs at unchanged compiler a46ca886.
Source finally explicitly closes transferred owners:64real Source destructors and
64Native I/O operations,with a Pending sibling at first destruction. Source map
identity survives suspension/GC; closed aliases reject before Native probe.
The Rust caller never disposes its handed-off handles. Two artifacts,one exact
prefix and pool/journal/result/driver bounds verify. The explicit16scope override
is separate from genuine-default and other lifetime/input/SDK/full-workspace gates.

```sh
SUSS_ASYNC_LOCAL_DISPOSE_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::dispose:: \
  -- --test-threads=2 --nocapture
```

Omit the dispose-scope override to select10,000pairs per variant.


Source-local async receivers can coexist with nested imported owning results that
are Ready but unclaimed. Source state and imported backing identity remain valid
through claim/cancellation cleanup; the incoming view expires before later Native
access. The caller's real local-resource drop then invokes its Source destructor,
which can canonically close an imported backing owner. The [focused claim/child-cancel
capture](../../results/m5-wit-adapters/async-local-resource-ready-owned-focused/README.md)
checks 32 overlapping pairs and distinguishes 64 Source destructors from 128 physical
imported Box drops. The [canonical owning-result capture](../../results/m5-wit-adapters/async-local-resource-canonical-owned-ready-witness/README.md)
checks 16 fixed real subtask.cancel/status 4/ACK cases, including 4 owning-Ready cases.
An explicit Source-Ready/pre-cancel witness proves the unclaimed state before
cancellation can dispose the payload. Nested loans/payloads and awaited cleanup
retire before local scope expiration, caller destruction and ACK; a sibling stays
Pending. These are separate from physical failed-Store teardown.

Owning local handles also round-trip inside record/option fields alongside wide
integers, strings and list/tuple data. The [nested owning capture](../../results/m5-wit-adapters/async-local-resource-nested-owned-focused/README.md)
executes 32 focused pairs with independent Rust decoding, Source map identity,
move-alias expiration, both completion orders and real destruction with a Pending
sibling. The [declaration/authority capture](../../results/m5-wit-adapters/async-local-resource-authority-route-diagnostics/README.md)
checks 16 positive Macro witnesses and 64 invalid selected mapping/creation-authority
cases before user Macro effects; it executes no program runtime cases.

```sh
SUSS_ASYNC_LOCAL_READY_OWN_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::ready_owned:: \
  -- --test-threads=2 --nocapture
cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  lifetimes::canonical_owned:: -- --test-threads=2 --nocapture
SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::nested_owned:: \
  -- --test-threads=2 --nocapture
cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  authority:: -- --test-threads=2 --nocapture
```

Omit each owning scope override to select 10,000 pairs per original/observed variant;
the focused receipts above do not certify those defaults. The canonical and Macro
matrices have fixed case counts. The separate [independent Rust default corpus](../../results/m5-wit-adapters/async-local-resource-independent-rust-default-corpus/README.md)
executes 8 variants of 10,000 pairs: 80,000 pairs,160,000 real caller canonical Source
destructors,80,000 Native I/O operations,80,000 Source completions and 512,000 active/
expired borrowed leaves. Four exact Source/Rust-consumer compositions preserve
actual Source-defined resources; a Rust resource provider does not substitute for
them. These borrowed SDK profiles do not establish SDK owning transfer or the
invalid-input/allocation and other separately qualified matrices. Private bounded
counters do not measure whole heaps/RSS.


The [two-Source invalid-argument matrix](../../results/m5-wit-adapters/async-local-resource-arguments-two-Source-balanced-witness/README.md)
uses a real Suss local-resource provider and a Suss consumer across the canonical
boundary. Closed/moved/expired/context-mismatched values, invalid handle shapes,
illegal owning transfers and malformed later arguments reject before provider
entry or transfer allocation. Scalar Native witnesses check actual rejection and
Source argument evaluation order; both invalid and valid controls include identical
observation overhead. The eighteen-case fixed matrix executes 72 overlapping pair
runs and 432 actual Source destructors. Invalid calls add zero canonical allocations
or async frames relative to their controls. Both Source runtimes preserve map
identity and separate call scopes, and target caller destruction leaves a sibling
Pending. Native hooks supply observations/I/O; a Rust resource implementation does
not stand in for Source state. Four independent byte-level counter proofs and both
exact Source compositions are retained.

```sh
cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  lifetimes::arguments:: -- --test-threads=2 --nocapture
```

This command has fixed case counts. Genuine stress defaults, independent owning
Rust consumers and complete final-head workspace/review acceptance retain their
separate evidence requirements.


An [independent pinned Rust owning caller](../../results/m5-wit-adapters/async-local-resource-owning-rust-first-runtime/README.md)
moves Source-defined resources inside record/option packets through freestanding
and static async exports. Rust consumes each input wrapper and independently checks
returned identity, wide integers, Unicode/NUL strings and list/tuple fields. Source
preserves actual map identity across suspension; its old owning aliases expire
after the canonical return. Dropping the first returned Rust owner invokes the real
Source destructor while the sibling is Pending. Both Native-I/O and zero-selected-
async-import Source-completion signatures execute. This uses a separate consumer-
only SDK fixture; the borrowed fixture and its default evidence stay unchanged.

```sh
SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_async_local_resources lifetimes::generated_owned_rust:: \
  -- --test-threads=2 --nocapture
```

Omit the scope override for 10,000 pairs per variant. The retained focused capture
uses sixteen pairs in each of eight variants: 128 pairs, 256 real Source destructors,
128 Native I/O and 128 Source completions. Its nine artifacts, two exact prefixes, four
exact compositions and SDK provenance do not certify those larger defaults or
complete workspace/review acceptance. Fixture rebuild instructions retain their
own build-only scope under `tests/fixtures/wit-async-local-owned-rust/`.


The separate [later default corpus](../../results/m5-wit-adapters/async-local-resource-later-default-corpus/README.md)
executes all six tests for Source cancellation, mixed local/imported backing,
explicit Source disposal, Ready/unclaimed owning results, nested owning records
and the independent owning Rust caller. Each of 22 original/observed variants
runs 10,000 overlapping pairs: 220,000 pairs, 400,000 caller canonical Source
destructors, 40,000 explicit Source destructors, 120,000 physical imported Box
destructors, 400,000 Native I/O operations and 80,000 Source completions. The
six tests pass with eleven other tests filtered. Nineteen actual artifacts,
seven exact Source prefixes, four exact Source/Rust-consumer compositions,
seven Source/WIT profiles and eight SDK source hashes verify. The earlier focused
captures retain their smaller counts; fixed cancellation, fault and argument
matrices and complete workspace/review acceptance retain their separate scope.

Clear all six overrides to run those actual defaults together:

```sh
env -u SUSS_ASYNC_LOCAL_CANCEL_SCOPES -u SUSS_ASYNC_LOCAL_MIXED_SCOPES \
  -u SUSS_ASYNC_LOCAL_DISPOSE_SCOPES -u SUSS_ASYNC_LOCAL_READY_OWN_SCOPES \
  -u SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES -u SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES \
  cargo test -p suss-compile --locked --test portable_aot_wit_async_local_resources \
  -- lifetimes::source_cancel:: lifetimes::mixed:: lifetimes::dispose:: \
  lifetimes::ready_owned:: lifetimes::nested_owned:: lifetimes::generated_owned_rust:: \
  --test-threads=2 --nocapture
```
