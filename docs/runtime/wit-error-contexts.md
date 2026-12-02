# WIT error-context boundaries

Public Suss file AOT currently refuses builtin `error-context` values, including
aliases and nested records/tuples/lists/options/results in synchronous and
asynchronous signatures. The [42-profile refusal baseline](../../results/m5-wit-adapters/typed-error-context-leaf-diagnostics-baseline/README.md)
retains the executing Source/WIT inputs and exact diagnostics. There is no shipped
Source construction/debug/forward/disposal API for this builtin yet. Strings,
ordinary language exceptions and WIT result errors retain their existing meanings.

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
