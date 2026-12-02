# WIT future readable values

Selected public `future<T>` values use opaque owning readable handles. Forwarding
a reader transfers it once; saved Source aliases cannot be forwarded or closed
after that move. The existing generic `(suss.resource/close! reader)` operation
retires an owned readable end using its canonical future drop operation. A closed
or moved alias rejects repeated use with a Source exception. Schema tags preserve
structural aliases and nominal resource identities; an ordinary Source task future
is not this handle.

For example, a Source export mapped to `echo: func(value: future<u64>) -> future<u64>`
can forward the incoming reader without waiting for its payload:

```clojure
(ns app (:require [suss.resource]))
(defn echo [reader] reader)
(defn abandon [reader] (suss.resource/close! reader) 0)
```

Map the definitions explicitly to the selected WIT callable paths. Do not pass an
ordinary `suss.async/future` as a readable value or implicitly flatten a returned
readable endpoint. Source endpoint construction, reading/writing payloads and the
mandatory writable-end completion policy are not implemented yet. Streams and
asynchronous lexical resource scopes retain their separate adapters.

The [independent Rust execution control](../../results/m5-wit-adapters/typed-future-reader-first-runtime/README.md)
executes a zero-host-import synchronous Source provider with original/observed
variants, sixteen varied scopes per mode. Its unmodified pinned SDK caller tests
compatible declared aliases, exact u64 values through the original writer pair,
explicit readable closure, stale aliases and zero observed Source transfer buffers.
This control observes Pending writes in the SDK; it does not establish externally
Pending Source read/write operations, Source cancellation/ACK, all nested/owning
runtime payloads, global endpoint counts or physical destruction.

```sh
SUSS_TYPED_FUTURE_SCOPES=16 cargo test -p suss-compile --locked \
  --test portable_aot_wit_future_readers -- --test-threads=2 --nocapture
```

Omit the explicit scope override for the 10,000-scope default. The separate
[default reader control](../../results/m5-wit-adapters/typed-future-reader-default-10000/README.md)
executes both modes and variants:40,000 reader transports,80,000 stale-alias
rejections and220,000 Source API calls, with independently decoded varied wide
values and zero observed Source transfer buffers after each scope/mode. This is
reader forwarding/close stress; the unsupported payload operations listed above
retain their own acceptance criteria.

The [216-profile AOT matrix](../../results/m5-wit-adapters/typed-future-readable-late-types-aot/README.md)
compiles and validates actual artifacts for unit/scalar/wide/string, recursive
ordinary data, nested future, context and owning-resource payloads. It covers
root/named/canonical imports/exports and sync/async signatures, with zero program
runtime cases. Its [original refusal baseline](../../results/m5-wit-adapters/typed-future-public-aot-before-support/README.md)
and first type-publication failure retain their exact sources and outcomes.
The [borrow authority regression](../../results/m5-wit-adapters/typed-future-borrow-authority-explicit-guard/README.md)
retains ordinary call-scoped borrows while rejecting borrowed views retained in
future payloads before Macro execution, including unused declarations.
