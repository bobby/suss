# Typed WIT futures

Payloads follow the [component's source contract](wit-values.md#choosing-a-source-contract).
The endpoint operations themselves keep their existing vectors and status tags.

A WIT `future<T>` value carries a **readable endpoint**. You can forward it,
read it once, or close it. A Suss task future represents a computation. The
private unit future used by the async driver wakes that driver. Only the first
of these three values can cross a WIT `future<T>` boundary.

The unoptimized file AOT route resolves the selected world's future payloads
and supplies the bindings below to async exports. A synchronous function can
transfer or close a reader. Starting a read or write takes an active async
invocation. No host function mapping is needed to create a pair or read it.

Only the canonical transfer can resolve or reject a pending typed read or
writer completion. A Source caller can cancel it, but cannot report a delivery
with `suss.async/resolve!` or `suss.async/reject!`. After settlement these
operations return false and preserve the first outcome.

## Reading and forwarding

Given `export read: async func(reader: future<u64>) -> u64;`, use the compiled
`future` and `await` forms.

```clojure
(ns app
  (:require [suss.async])
  (:require-macros [suss.async :refer [future await]]))

(defn read [reader]
  (future (await (suss.wit.future/read reader))))
```

* `(suss.wit.future/read reader)` consumes the reader and returns a Suss
  completion. Awaiting the completion yields the exact payload. A unit payload
  yields `nil`. A nested `future<string>` yields another reader. Reading that
  endpoint takes another explicit operation.
* To forward a reader, pass it as an argument or return it in the declared WIT
  position. Only the outer task is awaited for an async export. A synchronous
  identity export can return its reader argument directly.
* `(suss.resource/close! reader)` abandons an unused reader. All aliases become
  stale after a move, read or close. An endpoint with the wrong payload schema,
  a forged value or a stale alias fails the boundary check.
* `(suss.async/cancel! completion)` requests cancellation of a pending read.
  Cancellation consumes the endpoint. The transfer retains the handle and
  buffers until acknowledgment, even if a sibling has already resumed. If a
  result crosses the cancellation request, the adapter retires the unclaimed
  result. Owning results follow the [single-claim rules](wit-resources.md).
  Await the read in the task that starts it to claim an owning payload.
  On task exit, even after a successful return, cleanup releases any
  unclaimed owners. A late await cannot restore their ownership.
  A read started before the export creates a task belongs to that invocation.
  When an export returns the read directly, its result stays live while
  unfinished child tasks unwind. A successful return claims that result
  before releasing other unclaimed reads. External cancellation releases
  all unclaimed results, including an owner delivered while a directly
  returned read is being cancelled. The driver waits for cleanup before
  acknowledging cancellation. An ordinary retained import can outlive a successful
  invocation.

## Creating and writing

`(suss.wit.future/write schema value fallback)` creates a pair and starts
the write together. It returns `[reader writer]`. The reader can cross WIT.
The writer is a Suss completion for this one write. There is no interval
where user code holds a writable handle with an unspecified terminal value.

For example, `export send: async func(value: u64, fallback: u64) -> future<u64>;`
can return the reader directly from the task body.

```clojure
(defn send [value fallback]
  (future
    (let [pair (suss.wit.future/write "u64" value fallback)]
      (nth pair 0))))
```

Give the reader to its consumer before awaiting the writer. Waiting for
delivery while holding the only reader prevents a rendezvous. After returning
a reader, the driver keeps the pending transfer alive until the peer consumes
or drops it. The receiver must do one of those things. A newly created reader
still local at invocation exit is closed.

* Awaiting the writer yields `true` for delivery and `false` for reader closure.
  Closing the reader releases both unused payloads if delivery never began.
* Cancelling the pending writer cancels its Suss notification. If canonical
  cancellation returns the writable endpoint, the adapter writes the explicit
  fallback once. If the original transfer already completed, its value stands.
  A dropped peer receives no fallback. A repeated cancellation is a no-op.
  Cancellation cannot retract data the peer already consumed.
* The fallback is mandatory and evaluated in source order. Both payloads are
  projected and checked together before transfer allocation, endpoint creation
  or ownership changes. Invalid input raises a boundary error. It never selects
  the fallback. For `"void"`, supply `nil` twice.
* Both payloads transfer their owners to the operation. Each owner must be
  distinct, including across the two alternatives. The adapter drops any
  unconsumed owners. [Error contexts](wit-error-contexts.md) are copyable.
  Closing a sender's wrapper invalidates it immediately. Pending copies retain
  its underlying reference until the last transfer releases it.

## Choosing a peer

The pinned Component Model allows a reader and writer in the same component
instance only for unit and numeric payloads. For strings, records, owning
handles, other endpoints and other nonnumeric payloads, pass the reader to
a different component instance or the host. A nonnumeric transfer within
one instance traps. For local Suss computation use a task future.

### Error-context limitation in Wasmtime 51.0.0-rc.1

A native consumer can lift an error context from a future and compare its
identity. Avoid forwarding that value into another guest. In particular,
**guest-to-guest transfer of an error context in a future is unsupported**
even between different instances. This includes contexts nested in a payload.
Wasmtime copies a future payload through dynamic lift and lower. That path
adds a local handle without accounting for the second reference in the
global count. Releasing both references can fail inside the engine. Retire
the entire Store on failure. Use a [canonical call](wit-error-contexts.md)
to pass a context between guests.

## Selecting the payload

The selector names the **payload**, without the enclosing `future<...>`.
Examples include `"u64"`, `"string"`, `"error-context"`, `"future<string>"`
and `"tuple<u64,string>"`. Use WIT spelling without spaces. A missing result
arm or unit payload uses `void`. Type aliases expand to their target. A named
interface type uses its resolved interface ID and member name, such as
`"own<test:future-owner/handles@1.0.0#item>"`. Structurally equivalent schemas
share an operation. Resources preserve nominal identity. Only selected
schemas are available. A future cannot extend the lifetime of a borrowed view.

## Operation lifetime and checks

The [compiled scheduler](../../crates/suss-compile/src/portable/stdlib/scheduler.sus)
owns task settlement and resumption. The [private Suss schema](../../crates/suss-compile/src/portable/aot/async_data/future_writer.sus)
defines the pair and writer outcome. The compiler resolves the schema and
generates the canonical copy, waitable and cleanup operations. Each direction
has 64 operation slots per distinct payload schema. The waitable handle
identifies the pending operation within its invocation. Ordinary WIT calls
and the private wake signal remain separate.

An unexpected native or VM failure retires the entire Store. Do not retry
the transfer, call guest diagnostics, collect guest garbage or run cleanup
in that Store. A WIT result error is an ordinary value.

Run the public file AOT cases from the repository root.

```sh
cargo test --locked -p suss-compile --test aot_wit -- --test-threads=2 --nocapture portable_aot_wit_future_
```

The fixture sources and rebuild instructions are in
[the generated Rust caller](../../tests/fixtures/wit-future-reader-rust/README.md)
and [the lifecycle control](../../tests/fixtures/wit-future-controls/README.md).
The SDK's own fallback control qualifies only that SDK. The Suss writer uses
the caller's explicit fallback. Observations cover local driver roots,
journals, leases, destructor calls and canonical buffers. They cannot measure
global engine endpoint counts. The public AOT matrix checks declaration and
component validation separately from the executable interoperability tests.
