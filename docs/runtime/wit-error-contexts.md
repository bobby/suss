# WIT error contexts

A WIT `error-context` is an opaque reference. Two contexts with the same debug
message can be different objects. A WIT `result::err` is an ordinary typed value,
and a Suss exception follows the usual language exception rules.

When the selected WIT graph declares `error-context`, require
`[suss.error-context]` in the runtime namespace. The binding is available even
if the selected declaration is unused. Source modules and explicit mappings
cannot replace these lifetime operations.

```clojure
(ns app (:require [suss.error-context]))

(defn describe [message]
  (let [context (suss.error-context/new message)]
    (try
      (suss.error-context/debug-message context)
      (finally (suss.error-context/close! context)))))
```

* `new` accepts a Unicode string, including an empty string or embedded NUL.
* `debug-message` copies the message from a live context.
* `close!` releases this wrapper's reference and is idempotent. All aliases of
  the same wrapper see it close. Reading or forwarding it after close fails.

Forwarding through a canonical call copies a reference. The receiving side can
retain its copy after the sender closes its own. Close references you own when
finished. Collecting a Suss wrapper gives no guarantee about the lifetime of a
canonical handle.

## Transfer and cancellation

The adapter validates the complete input before transferring handles. It checks
the private descriptor and owning instance. An ordinary collection cannot stand
in for a context. Records, tuples, lists, options and results use the same
recursive adapter as direct values.

When cancellation wins after a return but before the result is lifted, the
adapter releases unclaimed canonical references before it frees their buffers.
A completed task containing only copyable contexts keeps the usual shared
result. If a result also contains an owned resource, the resource's single
claim rule applies. After an unexpected native or VM failure, retire the
entire Store without reentering the guest for inspection or cleanup.

## Interoperability limits

The pinned Rust generator (`wit-bindgen` 0.61.1) has a separate
[scalar return limitation](../../tests/fixtures/wit-error-context-scalar-probe/README.md).
The [stock composite caller](../../tests/fixtures/wit-error-context-composites/README.md)
reaches the provider for synchronous direct, alias, record, tuple and list
inputs. Synchronous option and result inputs and all seven asynchronous
input shapes fail before provider entry in this fixture. The
[patched generator control](../../tests/fixtures/wit-error-context-retained-inputs/README.md)
tests argument retention separately. Its results do not establish support in
the stock SDK. Neither local reference counts nor Store teardown measure
global reference counts or physical context destruction.

## Run the existing AOT suite

```sh
cargo test --locked -p suss-compile --test aot_wit -- portable_aot_wit_error_context:: --test-threads=2
```

The lifetime fixtures default to 10,000 scopes per variant. For a focused
development run, prefix the command with `SUSS_ERROR_CONTEXT_SCOPES=16`.
Remove the override for acceptance. Set `SUSS_TYPED_VALUE_ARTIFACT_DIR` to
an ignored local directory to retain the generated inputs and components.
