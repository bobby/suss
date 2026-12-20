# Typed WIT streams

Payloads follow the [WIT source bindings](wit-values.md#source-bindings).
The endpoint operations themselves keep their existing vectors and status tags.

A WIT `stream<T>` carries a transferable readable endpoint. The unoptimized
file AOT compiler derives its item schema from the selected WIT world.
Synchronous exports can forward or close readers. An async invocation can
also start a read or create a producer, even with no async imports.

Use the existing portable Suss stream API for in-process communication.
It has its own buffering and failure protocol. Passing one of those values
where a WIT reader is expected fails validation.

## Reading

Given `export collect: async func(input: stream<u64>) -> list<u64>;`, a
consumer can request up to three items at a time.

```clojure
(ns app
  (:require [suss.async])
  (:require-macros [suss.async :refer [future await]]))

(defn collect [input]
  (future
    (loop [reader input seen []]
      (let [chunk (await (suss.wit.stream/read reader 3))
            items (nth chunk 0)
            more (nth chunk 1)
            result (into seen items)]
        (if (= more [:none])
          result
          (recur (nth more 1) result))))))
```

* `(suss.wit.stream/read reader limit)` consumes a reader and returns a
  Suss completion. The limit must be an integer from 1 through 16. A read
  can return fewer items than requested. The example accumulates all items
  in memory. Process each chunk as it arrives for unbounded input.
* Awaiting a read yields `[items [:some next-reader]]` or `[items [:none]]`.
  Process the items in either case. Only `[:none]` in the second position
  signals EOF. Empty strings, optional values and empty lists can be items.
  For a unit stream, the first position holds the exact count.
* Claim a read in the task that started it. Its result can own both items
  and a continuation. The task releases unclaimed results on exit.
  To stop early, call `(suss.resource/close! next-reader)`. Readers move
  when passed across WIT or into a read. Closing or moving invalidates
  all aliases. Borrowed resource views cannot be stream items.

## Writing

For `export send: async func(n: u64) -> stream<u64>;`, return the reader
directly from the task.

```clojure
(defn send [n]
  (future
    (let [pair (suss.wit.stream/write "u64" [n 0 n])]
      (nth pair 0))))
```

`(suss.wit.stream/write schema items)` creates a finite producer for up to
`268,435,455` (`2^28 - 1`) items, automatically streaming them across as many
canonical backpressure chunks as the consumer accepts. It returns
`[reader completion]`. Exceeding the limit raises a catchable error naming the
limit. Use the [payload selector](wit-futures.md#selecting-the-payload) for
the item type. For `"void"` pass a count. An empty write immediately closes
the write end. Incoming readers can supply arbitrarily many chunks.

The entire payload is checked before the pair is created or any owner moves.
The producer waits for a consumer, retrying only the unacknowledged suffix
after a short write. It closes the write end after delivery. Give the reader
to its peer before awaiting the completion. Holding the only reader while
waiting for delivery prevents progress. When a task returns the reader, the
driver stays active until the peer consumes or closes it.

The completion yields `[:sent count]` on delivery or `[:closed count]` if
the peer closes. The count records how many items the peer accepted.
Unaccepted owners are released exactly once. Only numeric and unit payloads
can rendezvous inside one component instance. Use separate instances or a
host peer for other items. Avoid guest-to-guest transfers of error contexts
on the [pinned engine](wit-futures.md#error-context-limitation-in-wasmtime-5100-rc1).

## Cancellation and failure

Only the transfer can settle a pending chunk read or writer completion.
Manual `suss.async/resolve!` and `suss.async/reject!` calls on those pending
operations fail before changing the outcome. Cancellation remains available.

Call `(suss.async/cancel! completion)` to request cancellation of an active
read or write. Cancellation cannot retract items already transferred. The
driver retains buffers and ownership records until acknowledgment. Repeated
cancellation cannot replace the first terminal outcome.

The canonical stream protocol has no separate failure payload. To communicate
a domain error, declare a stream of WIT results and write an error item,
using `(suss.wit.stream/write "result<u64,string>" [(result/err "bad input")])`
with `suss.result` aliased to `result`.
The peer reads the error as data and checks EOF independently. An opaque
error context is a separate value. A caught Suss exception does not
send an item. A native or VM fault requires retiring the entire failed Store.

## Checks

```sh
cargo test --locked -p suss-compile --test aot_wit -- --test-threads=2 public_typed_streams_resolve public_wit_stream_
```

The [public AOT matrix](../../crates/suss-compile/tests/portable_aot_wit_future_values.rs)
checks schema resolution. The [execution tests](../../crates/suss-compile/tests/portable_aot_wit_streams.rs)
include a [generated Rust peer](../../tests/fixtures/wit-stream-exchange/README.md)
and [gated native producers](../../crates/suss-compile/tests/support/typed_stream_pending.rs).
Use `SUSS_TYPED_STREAM_SCOPES=16` for a short smoke run. The default is
10,000 scopes per original and observed variant.
