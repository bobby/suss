# WIT error-context boundaries

When the selected WIT graph contains builtin `error-context`, public file AOT
provides an opaque `suss.error-context.Context` and these Source operations:

- `(suss.error-context/new text)` creates a context from a Unicode string.
- `(suss.error-context/debug-message context)` copies its current message to a
  Source string, preserving empty text, Unicode and NUL.
- `(suss.error-context/close! context)` drops the wrapper's local canonical
  reference once. Repeated close is a no-op; debug and forwarding through a
  closed Source alias reject. Forwarding a live wrapper does not move it.

Require `[suss.error-context]` in the Source namespace. The carrier has a private
per-component descriptor and canonical handle storage; an ordinary map, vector or
string is not a context. Strings, ordinary language exceptions and WIT result
errors retain their existing meanings. Explicit close manages the local reference;
GC of Source objects is not evidence of canonical reference disposal. A Source
alias shares that wrapper's liveness.

The [Source runtime control](../../results/m5-wit-adapters/error-context-source-first-native-runtime/README.md)
executes zero-host-import construction/debug/forward/close through original and
observed root-export components, sixteen scopes each. Equal messages produce
distinct Native context identity while actual Source references remain live.
The observed local-reference/canonical-drop counters and temporary buffers return
to zero. These counters are not global refcounts or physical destructor counts;
Native observations are discarded before closing the Source reference.

The [convenience compiler regression](../../results/m5-wit-adapters/error-context-convenience-api-bindings/README.md)
also executes new/debug/close through `Compiler::compile`; an otherwise unused
selected `error-context` alias enables the same reserved API bindings. Empty and
Unicode/NUL messages pass alongside all ten toolchain profile tests. Source
modules and explicit WIT mappings cannot replace the selected lifetime API.

The [public AOT matrix](../../results/m5-wit-adapters/error-context-runtime-invoke-adapter/README.md)
validates all 42 direct/alias/record/tuple/list/option/result profiles through root,
named and canonical versioned interfaces, sync and async. This matrix does not
execute their programs. The root runtime control does not establish nested runtime transport, genuine
pending calls/cancellation or varied stress. Typed future/stream endpoints remain
unsupported. The [preimplementation refusal baseline](../../results/m5-wit-adapters/typed-error-context-leaf-diagnostics-baseline/README.md)
retains the earlier exact 42 refusals and inputs.

```sh
SUSS_TYPED_VALUE_ARTIFACT_DIR=/tmp/suss-error-context-source-artifacts \
  cargo test -p suss-compile --locked --test portable_aot_wit_error_context \
  source_runtime:: -- --test-threads=2 --nocapture
```

The [Source/SDK retention control](../../results/m5-wit-adapters/error-context-source-sdk-independent-retention/README.md)
executes original/observed Source components, sixteen scopes each for Source
construction and incoming SDK asynchronous construction. Independent Rust copies
remain readable after the Source wrapper closes; explicit Rust forget retires
those copies. Native decodes both exact messages and scope results. The actual
provider table, observed local live handles and temporary buffers return to zero.
Both compositions contain the exact pinned provider and their own exact Source
component. These checks do not measure global refcounts or physical destruction,
and do not establish genuine externally pending calls, cancellation or stress.

The [selected-authority and affected-target capture](../../results/m5-wit-adapters/error-context-current-three-targets/README.md)
passes all 25 tests across the error-context, interface-import and toolchain-profile
targets. Four supported named/canonical sync/async profiles reach a throwing
Macro witness; 44 invalid declarations/mappings/API-namespace profiles reject before
user Macro effects. Explicit synchronous export paths are checked before Source
preparation, while root export shorthand still uses ordinary Source inference.
The separate [standard-environment runtime capture](../../results/m5-wit-adapters/error-context-standard-environment-runtime-modules/README.md)
runs all three runtime modules with neither custom artifact environment variable;
default outputs use temporary directories.

The independent pinned wit-bindgen 0.61.1 controls isolate SDK behavior before
using it as a reference for the adapter. The [locked build](../../results/m5-wit-adapters/error-context-pinned-sdk-owned-string-build/README.md)
produces and validates an actual provider and consumer. Their structured return
contains a u32 tag and an error-context field. The [original runtime outcome](../../results/m5-wit-adapters/error-context-sdk-implements-enabled-runtime/README.md)
passes sixteen scopes each for retained incoming copies and asynchronous
construction, with independently decoded empty/Unicode/NUL messages. Synchronous
construction, synchronous relay and asynchronous relay trap at their first scope
with `unknown handle index 1`. The separate [single scalar export](../../results/m5-wit-adapters/error-context-sdk-scalar-export-isolation/README.md)
reproduces a generator assertion for `make: func() -> error-context` before any
component or runtime exists.

The maintained SDK characterization checks these exact supported and unsupported
routes, rejecting unknown failures and unexpected passes. A passing
characterization test does not count the failed routes as successful
interoperability. It has zero Suss runtime cases and does not establish global
context identity/refcounts, physical destructor counts or stress acceptance.
Each runtime mode uses a fresh Store; an unexpected native/VM failure consumes
that entire Store before Native-only traces. Guest diagnostics, cleanup, GC,
recovery and replay do not run after the failed operation.

```sh
SUSS_ERROR_CONTEXT_SDK_CONTROL_ARTIFACT_DIR=/tmp/suss-error-context-artifacts \
  cargo test -p suss-compile --locked --test portable_aot_wit_error_context \
  sdk_control:: -- --test-threads=2 --nocapture
```

The test verifies checked-in SDK source/component identities before composing
both exact components. Build-only reproduction and pinned licenses/provenance
live in `tests/fixtures/wit-error-context-controls/`. The first generator failure,
owned-string fixture error and test-engine feature error remain separately
qualified in their original raw captures. No failed profile is silently skipped.

The [complete Source composite control](../../results/m5-wit-adapters/error-context-Source-composite-helper-futures-runtime/README.md)
executes direct/alias/record/tuple/list/option/result payloads through both sync
and async calls between two Source components. Each original/observed composition
executes 16 scopes per mode (224 payload transports), with separate caller/provider
references and explicit closes. Returned copies survive closing both other owners;
Native independently decodes wide signed/unsigned and Unicode/NUL/empty values.
Both observed local-live and canonical-buffer counts return to zero. Option
values use `[:none]`/`[:some value]`; result cases retain their tagged form.
The Source helper futures use the ordinary compilation budget. This control does
not establish externally Pending/cancellation or genuine stress behavior.

The [pinned SDK supported-input controls](../../results/m5-wit-adapters/error-context-sdk-supported-routes-current/README.md)
execute sixteen scopes each for five synchronous direct/alias/record/tuple/list
input profiles through original/observed Source providers. Independent Rust
copies remain valid after Source close. A Source-free fourteen-route Native-entry
probe records nine other SDK/engine input routes failing before any callee entry;
a minimal Source-free probe confirms Some/Ok context inputs fail while direct,
none and string-error inputs enter successfully. These actual unsupported paths
are checked explicitly and do not count as passing interoperability. They remain
separate from Source-to-Source functional support for every shape and call mode.

```sh
SUSS_TYPED_VALUE_ARTIFACT_DIR=/tmp/suss-error-context-composite-artifacts \
  cargo test -p suss-compile --locked --test portable_aot_wit_error_context \
  source_composites:: -- --test-threads=2 --nocapture
```

The [ordinary type regression](../../results/m5-wit-adapters/error-context-type-value-valid-private-descriptor/README.md)
executes `type` and `identical?` on distinct contexts and after explicit close.
The same per-component nominal class value survives disposal. Its descriptor uses
the existing Runtime class cache and field grammar; the earlier invalid nominal
operation and temporary diagnostic attempts remain separately retained.

The [Pending lifetime control](../../results/m5-wit-adapters/error-context-pending-two-drivers/README.md)
executes sixteen overlapping pairs per original/observed variant. Body I/O and
awaited Source cleanup each become externally Pending, with GC and independent
siblings. Normal, typed-error, caught ordinary Source-error and Source child
cancellation outcomes preserve exact messages and wide signed/unsigned values.
Contexts remain usable throughout awaited cleanup and close once before terminal
return; closed aliases reject. The observed local-reference/drop counters and
canonical buffers return to zero. This focused control does not establish
canonical event6/ACK, unclaimed-result disposal, global refcounts or stress.

```sh
cargo test -p suss-compile --locked --test portable_aot_wit_error_context \
  pending:: -- --test-threads=2 --nocapture
```

The [canonical cancellation control](../../results/m5-wit-adapters/error-context-canonical-cancel-binary-caller/README.md)
executes 64 overlapping pairs across original/observed components and same/different
export drivers. The exact existing canonical caller cancels a target subtask,
awaits Source cleanup and verifies target closure before ACK while its sibling
remains Pending. Source components have zero imports; the outer GC observer runs
192 successful callbacks. Native independently decodes wide signed/unsigned values
and Unicode/NUL messages. Observed local references and buffers return to zero.
This control covers actual canonical cancellation/ACK with Source-owned contexts;
it does not cover unclaimed context results or stress.

The [affected-target capture](../../results/m5-wit-adapters/error-context-class-pending-affected-targets/README.md)
passes all 31 tests in the context, interface-import and toolchain-profile targets
at the class-repair head. The added canonical control executes separately after
that run. Neither command is complete workspace verification.

The [Native fault control](../../results/m5-wit-adapters/error-context-native-fault-first-runtime/README.md)
executes four healthy normal/Source-caught Stores and two Native operation failures.
The [VM matrix](../../results/m5-wit-adapters/error-context-vm-codec-first-runtime/README.md)
executes six actual WRITE/READ/FREE traps with independently verified one-byte
patches and matching first trap frames. Entire failed Stores are consumed before
Native-only traces. Source catch and cleanup do not follow failure; healthy cleanup
can precede a later WRITE/FREE trap. Native I/O disposal is distinct from canonical
context destruction, which is unmeasured after Store failure.

The [argument guard control](../../results/m5-wit-adapters/error-context-arguments-first-runtime/README.md)
executes seventeen invalid kinds through sync and async calls between two Source
components, paired with matching valid controls. Source evaluation order and the
valid prefix remain intact. Forged/closed contexts, invalid later leaves, malformed
containers, range errors and extra/missing fields reject before provider effects.
Observed invalid commands add no canonical allocation attempts relative to their
controls; GC allocation is unmeasured. Three repeated references survive closing
both other owners, and observed local references/buffers return to zero.

The [Returned-before-COPY regression](../../results/m5-wit-adapters/error-context-returned-raw-retirement-first-repair/README.md)
uses two Source components and an externally released Pending provider. If Source
cancellation wins before the result is copied into a wrapper, the raw returned
canonical reference is dropped. Recursive result retirement includes context
leaves; freeing transfer buffers alone does not close a forwarded context. Plain
context results keep ordinary shared Ready-future semantics. Owning-resource
results retain their separate single-claim lease contract.

The focused repaired race makes two caller canonical drop calls while creating
only one caller wrapper: one call closes the original Source reference and one
retires the unlifted return. Drop-call counts therefore need not equal wrapper
creation counts. These are local counters, not global refcounts or physical
destructor counts. Nested/mixed result retirement, shared Ready/multi-await,
stress and complete workspace verification retain separate executed controls.

The separate [shared Ready context regression](../../results/m5-wit-adapters/error-context-shared-ready-driver-yield/README.md)
proves Ready before cancellation of a waiting child. Cancelling the completed
context future leaves its value available; two late awaiters receive the identical
wrapper after both original owners have closed. Native decodes the exact Unicode/NUL
message. Closing that shared wrapper is idempotent and invalidates both aliases;
local references and buffers end at zero. This is one focused two-Source control,
not mixed owning-resource/context retirement, stress or complete workspace coverage.
The earlier polling failure and interrupted duplicate retain their actual outcomes.

The [recursive result matrix](../../results/m5-wit-adapters/error-context-result-graph-resource-close-contract/README.md)
executes sixteen fixed original/observed cases through two Source components.
Nested aliases, records, tuples, lists, options and results retain repeated context
references, optionally with an actual Source-owned resource. Raw cancellation
retires unlifted references. Cancelling the creating task discards its unclaimed
owning payload, including context leaves; normal creator completion retains that
Ready result for a valid late claim. Cancelling a waiting child alone does not
change that retention contract. Plain context results retain shared multiple-await
behavior. Context close is idempotent; explicit resource reuse after close rejects.
Native exact values, Source backing identity/destructors, independent Pending
sibling lifetime, and zero final local references/buffers pass. Ready controls
explicitly drive both provider and consumer. These fixed cases do not establish
default stress, global context refcounts or complete workspace verification.


The separate [development-patched SDK control](../../results/m5-wit-adapters/error-context-retained-SDK-focused16/README.md)
retains input context owners through the actual canonical call. Synchronous import
lowering uses lexical guards; asynchronous import lowering keeps owners in the
Subtask until retirement. This repairs premature Rust drops during nested
option/result lowering and between asynchronous parameter lowering and entry.
The fixture changes two wit-bindgen-rust 0.61.1 generator files, retains the exact
patch, registry source hashes and upstream licenses, and leaves stock fixtures
unchanged. It is a patched reference, separately qualified from upstream support.
All fourteen shape/mode combinations reach Native entry and round-trip through
Source with independent Rust decoding after Source close; both option/result
branches execute. The focused command uses sixteen scopes per profile. Its local
Source reference/buffer observations do not measure global reference counts or
physical context destruction.

```sh
SUSS_ERROR_CONTEXT_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_error_context retained_ -- --test-threads=2 --nocapture
```


Omit `SUSS_ERROR_CONTEXT_SCOPES=16` to use the 10,000-scope default. The
[default patched SDK control](../../results/m5-wit-adapters/error-context-retained-SDK-default-10000/README.md)
executes 280,000 original/observed round trips across all fourteen profiles.
Independent Rust values remain readable after Source close; observed final local
references and transfer buffers return to zero. The [Native/Source/stock SDK
default control](../../results/m5-wit-adapters/error-context-genuine-default-10000/README.md)
also executes the default Native identity, Source/SDK retention, all Source
composite shapes, supported stock SDK inputs and externally Pending lifetimes.
These are separate commands with their own retained source/compiler qualifications.
