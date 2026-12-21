# CSP Concurrency (`suss.core.async`)

Suss ships a `core.async`-compatible CSP extension in `suss.core.async`, built
directly on top of Suss's native cooperative async runtime (`suss.async/future*`
and `suss.async/await*`) rather than a JVM thread pool or macro-level state
machine rewrite.

## Architecture

- **Channels & Buffers** (`suss.core.async.impl.protocols`,
  `suss.core.async.impl.buffers`, `suss.core.async.impl.channels`):
  Lock-free cooperative `ManyToManyChannel` with `FixedBuffer`,
  `DroppingBuffer`, `SlidingBuffer`, and `PromiseBuffer`. Pending taker/putter
  queues are bounded (`MAX-QUEUE-SIZE = 1024`) with amortized O(1) cleanup of
  cancelled/inactive handlers (`MAX-DIRTY = 64`). Callbacks are dispatched on
  the cooperative scheduler via `suss.async/future*` so puts/takes never
  re-enter callers inline.
- **`go` Blocks** (`suss.core.async` macro phase):
  `go`, `go-loop`, `<!`, `>!`, `alts!`, and `alt!` expand directly into
  `suss.async/future*` and `suss.async/await*`. Because Suss lowers `future*`
  and `await*` natively in the compiler, `go` blocks preserve lexical locals,
  dynamic `binding`, and `try`/`catch`/`finally` across parking operations.
  Parking forms (`<!`, `>!`, `alts!`, `alt!`) are diagnosed at compile time if
  used outside a `go` block or inside a nested `fn` inside `go`.
- **Adapters & Deterministic Timeouts** (`suss.core.async`):
  Explicit, backpressured adapters bridge CSP channels with `suss.async`
  futures, streams, and WASI monotonic clocks without unbounded internal queues.

## Published API Subset

### Channels, Buffers, and Selection
- Buffers: `buffer`, `dropping-buffer`, `sliding-buffer`, `promise-buffer`,
  `unblocking-buffer?`
- Channels: `chan` (with optional buffer, transducer, and `ex-handler`),
  `promise-chan`, `close!`, `closed?`
- Non-blocking & callback operations: `take!`, `put!`, `poll!`, `offer!`,
  `do-alts`
- Completion-returning primitives: `take-completion!`, `put-completion!`,
  `alts-completion!`

### `go` State Machine Macros
- `go`, `go-loop`
- `<!`, `>!`, `alts!`, `alt!`

### Future, Stream, and Clock Adapters
- `future->chan` (`[fut]`, `[fut {:raw true}]`): wraps a `suss.async` future
  into a `promise-chan`-backed channel. By default publishes `[:ok v]`
  (preserving `nil` values) or `[:err ex]`, and closes without a value on
  upstream cancellation. Closing the returned channel cancels the underlying
  future.
- `chan->future` (`[ch]`, `[ch {:unwrap-result true}]`): returns a cancellable
  future for a single take from `ch`. Cancelling the future cancels the pending
  take without swallowing subsequent values.
- `stream-reader->chan` (`[reader ch]`, `[reader ch chunk-size]`,
  `[reader ch chunk-size ex-handler]`): pumps chunks from a `suss.async` stream
  reader into `ch` with strict backpressure, propagating EOF and closing the
  upstream reader on downstream close.
- `chan->stream-writer` (`[ch writer]`, `[ch writer chunk-size]`): drains `ch`
  into a `suss.async` stream writer with strict backpressure, closing `writer`
  when `ch` closes.
- `timeout` (`[ms]`, `[ms wait-for-fn]`) and `^:dynamic *clock-wait-for*`:
  Deterministic timeout channel backed by an explicit WASI
  `wasi:clocks/monotonic-clock#wait-for` capability (taking nanoseconds and
  returning a future). In pure worlds without a clock capability, 1-arity
  `(timeout ms)` throws a clear diagnostic rather than fabricating ambient
  wall-clock time. Closing a timeout channel early cancels the underlying clock
  wait future.

### Combinators
- `onto-chan!`, `to-chan!`, `pipe`, `reduce`, `into`, `merge`, `split`, `map`
- `Mult` / `mult`, `tap`, `untap`, `untap-all`
- `Pub` / `pub`, `sub`, `unsub`, `unsub-all`
- `Mix` / `mix`, `admix`, `unmix`, `unmix-all`, `toggle`, `solo-mode`

## Explicit Exclusions

Because WebAssembly/WASI components are single-threaded and cooperatively
scheduled (and pure worlds have no ambient clock or OS threads), the following
JVM `clojure.core.async` APIs are intentionally excluded:

- Blocking OS-thread operations: `<!!`, `>!!`, `alts!!`, `alt!!`, `thread`,
  `thread-call`, `pipeline-blocking`.
- Ambient wall-clock `timeout` without an explicit WASI clock capability.
- JVM/ClojureScript internal namespaces (`clojure.core.async.impl.ioc-macros`,
  `clojure.core.async.impl.exec.*`).

## Verification

Run the full CSP acceptance suite with:

```bash
./scripts/test-core-async.sh
```
