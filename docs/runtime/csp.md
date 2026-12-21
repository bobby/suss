# Channels and go blocks

`suss.core.async` implements a subset of Clojure core.async on the
[cooperative scheduler](../design/suss-0.3.1.md#9-asynchronous-execution).
Require both the runtime and macro phases when using parking forms.

```clojure
(ns example
  (:require [suss.async] [suss.core.async :as a])
  (:require-macros [suss.async :refer [future await]]
                   [suss.core.async :refer [go go-loop <! >! alts! alt!]]))

(defn add-one [n]
  (future
    (let [c (a/chan)
          result (go (inc (<! c)))]
      (await (a/put-completion! c n))
      (await (a/chan->future result)))))
```

## Channel operations

- `chan` makes an unbuffered channel by default. Supply a positive size or
  a `buffer`, `dropping-buffer`, `sliding-buffer` or `promise-buffer`.
  `unblocking-buffer?` identifies buffers that always accept a put.
  A transducer requires a buffer. An optional exception handler can
  return a replacement item. An expanding transducer may output more
  items than the buffer size in one step.
- `close!` rejects new puts. Buffered values and previously parked puts
  drain before takes return nil. Use `closed?` to check for closure.
  Nil is reserved for end of input. A `promise-chan` repeats its first value.
- `put!` returns true for an accepted or queued value and false on a closed
  port. `take!` and `put!` run immediate callbacks inline by default. Supply
  false as the final `on-caller?` argument to defer them. Callbacks for
  queued operations always run on the scheduler. `poll!` and `offer!`
  never enqueue. Each channel permits 1,024 pending puts and 1,024
  pending takes. Inactive handlers are removed during traversal, after
  64 queue insertions or on reaching capacity.
- `take-completion!`, `put-completion!` and `alts-completion!` return
  cancellable completions. Once committed, the result is available
  before another task runs. Cancellation before commitment disarms the
  handler. Cancelling a completed transfer returns false.
- `do-alts` returns a dereferenceable `[value port]` for an immediate
  selection, including `:default`. Otherwise it returns nil and schedules
  the callback once a port wins. Use a nonempty collection of ports or
  `[port value]` puts. Suss rejects taking and putting on the same channel
  in one selection. It uses a reproducible shuffle unless `:priority true`
  requests left-to-right selection.

## Parking and combinators

`go` and `go-loop` use the same compiled continuations as `future`.
The compiler checks that `<!`, `>!`, `alts!` and `alt!` occur in a go body.
A nested function or ordinary future starts a new context. Lexical locals,
dynamic bindings and exception handlers survive a park. The result channel
delivers a non-nil result once and then closes. It also closes on nil or
an uncaught exception. When the scheduler cancels a parked go block or
channel combinator, it withdraws pending takes, puts and selections.
Already committed transfers stand.

- `onto-chan!`, `to-chan!`, `pipe`, `reduce`, `into`, `merge`, `split`
  and `map` compose channels. `map` starts all takes in a row together.
  `to-chan!` uses at most 100 buffer slots and bounded lookahead on lazy
  inputs. Realizing a chunked sequence can evaluate a whole chunk.
- `mult`, `tap`, `untap` and `untap-all` broadcast a value to all taps
  before advancing the source. `pub`, `sub`, `unsub` and `unsub-all`
  route messages by topic.
- `mix`, `admix`, `unmix`, `unmix-all`, `toggle` and `solo-mode` select
  inputs. A soloed channel takes precedence over mute and pause. Other
  channels can be muted (consume silently) or paused (stop taking).

## Futures, streams and clocks

`future->chan` accepts a scheduler future or a typed WIT future reader.
It publishes `[:ok value]` (including nil) or `[:err reason]` on a promise
channel. These are adapter messages, independent of the
[WIT Result types](wit-values.md). Cancellation closes without a value.
Use `{:raw true}` to publish only non-nil successes. Early close cancels
the pending operation. `chan->future` takes one item. With
`{:unwrap-result true}` it unwraps the two message forms and rejects
an empty closed channel.

`(stream-reader->chan reader destination chunk-size ex-handler)` transfers
items in order and returns a task. The last two arguments default to 1
and nil. Supply a [typed WIT reader](wit-streams.md) in a component
world with a matching stream, or an in-process `suss.async` reader.
For a WIT stream without a payload, each event becomes one
`:suss.core.async/unit` on the channel.

The pump owns the reader and each continuation, keeps one operation in
flight and closes the destination at EOF. Closing the destination stops
even an idle reader. WIT reads accept 1–16 items. In-process chunks are
limited to 1–256 items and the endpoint capacity.

Await the pump to distinguish failure from EOF. A nil item cannot be
put on a channel and fails the pump. Encode nullable items before sending
them if nil is meaningful. An optional exception handler can supply one
final non-nil replacement item. Closing the channel stops delivery.

`(chan->stream-writer source writer chunk-size)` pumps into an in-process
writer and closes it when the channel drains. The size defaults to 1.
The adapter validates the batch limit before taking any items. Await
the returned task to observe write errors. A canonical WIT stream
exposes a transferable reader. Use [the finite WIT producer](wit-streams.md#writing)
to send a collection across the component boundary.

Both stream pumps take ownership on their first scheduler turn. Cancelling
before that turn leaves the channels and endpoints untouched. The caller
must then reuse or close the endpoints. After startup the pump releases
its pending operation and closes its endpoint on exit.

`(timeout ms wait-for-fn)` closes a channel after the supplied monotonic
clock operation completes. The function takes nanoseconds and returns a
future. Bind `*clock-wait-for*` to use `(timeout ms)`. Closing early cancels
the wait. A pure component has no ambient clock.

## Scope and verification

The supported API excludes blocking operations such as `<!!`, `>!!`,
`alts!!`, `alt!!`, `thread`, `thread-call` and `pipeline-blocking`, along with
JVM and ClojureScript scheduler internals.

The compatibility reference is Clojure 1.12.6 with
[core.async 1.9.865](https://github.com/clojure/core.async/tree/f281893a53a4f25cad07dd6a09af4ae9c9233a89),
copyright Rich Hickey and contributors, [EPL-1.0](../../runtime/core-import/epl-v10.html).
The tests adapt behavioral cases to the Suss scheduler. Blocking reads
become deterministic scheduler drains and polls. The JVM is only a
development reference.

| Upstream cases | Local coverage |
| --- | --- |
| `async_test.clj` — `offer-poll`, `test-alts-put-nil-invalid`, `test-promise-chan`, expanding transducers and callbacks | [Channels and selection](../../crates/suss-compile/tests/csp_channels.rs) |
| `async/buffers_test.clj` — fixed, dropping, sliding and promise buffers | [Buffer behavior](../../crates/suss-compile/tests/csp_channels.rs) |
| `async/ioc_macros_test.clj` — `test-try-catch-finally`, `test-binding` | [Parking and lexical scope](../../crates/suss-compile/tests/csp_go.rs) |
| `async_test.clj` — selected `ops-tests` behaviors | [Combinators and stress](../../crates/suss-compile/tests/csp_corpus.rs) |

[Adapter tests](../../crates/suss-compile/tests/csp_adapters.rs) and
[component tests](../../crates/suss-compile/tests/portable_aot_wit_streams.rs)
also cover Suss-specific ownership, cancellation and transfer cleanup.

```sh
./scripts/test-core-async.sh
```
