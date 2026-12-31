# Moving portable Clojure and ClojureScript code to Suss

Run the examples in `suss repl`. The [expression corpus](../../tests/oracle/expression-core-cases.json)
executes them in Runtime and Macro. Expected values come from Clojure 1.12.6
except for the character example, which checks the Suss string model.

## Load libraries

The [standard library guide](standard-libraries.md)
covers `clojure.walk`, `clojure.zip`, `clojure.data/diff`, the
`clojure.math` namespace, [application testing](https://github.com/bobby/suss/blob/main/docs/runtime/testing.md),
[text readers and writers](https://github.com/bobby/suss/blob/main/docs/runtime/text-io.md)
and [pretty printing](https://github.com/bobby/suss/blob/main/docs/runtime/pprint.md).

For a file, put `(:require [clojure.string :as string] [clojure.set :as sets])`
inside the leading `ns` declaration. In the REPL or at the top of `suss -e`,
evaluate `(require '[clojure.string :as string] '[clojure.set :as sets])`
before the next example. Keep library names literal. A dependency computed
from user input cannot be loaded this way. Refer to the
[namespace guide](runtime-namespaces.md) for phase-specific imports.

```clojure
(string/join ", " (sort (sets/union #{"tea" "coffee"} #{"tea" "water"})))
;; => "coffee, tea, water"
```

## Port character operations

A Suss character literal reads as a one-unit UTF-16 string. It passes
`string?`, and a one-unit string passes `char?`. The printer quotes the
string. JVM Clojure would print the character as `\a`. A supplementary
character such as 😀 spans two indices. Avoid splitting its surrogate pair
when slicing strings.

```clojure
[(char? "a") (string? \a) (= \a "a") (pr-str \a) (count "😀")]
;; => [true true true "\"a\"" 2]
```

## Replace JVM interop

Use `parse-long` for decimal strings in place of `Long/parseLong`. Check
for nil on invalid input and overflow.

```clojure
[(parse-long "42") (parse-long "4x") (parse-long "9223372036854775808")]
;; => [42 nil nil]
```

For code that uses `Math/sqrt` only to test distance against a nonnegative
radius, compare squared values. Keep inputs within the numeric range of the
chosen operations. Use `clojure.math/sqrt` for square roots and
`clojure.math/hypot` for distance when squaring may overflow.

```clojure
(let [within? (fn [x y radius] (<= (+ (* x x) (* y y)) (* radius radius)))] [(within? 3 4 5) (within? 3 4 4)])
;; => [true false]
```

Static calls such as `Math/sqrt` and string methods such as `.indexOf` are
errors that name the function to use. Of a string's methods, only `.length`,
`.charAt` and `.toUpperCase` work.

Replace `System/currentTimeMillis` with an injected clock returning Unix
milliseconds. The example fixes the reading so it runs deterministically.
Use a monotonic clock for elapsed durations.

```clojure
(let [age-ms (fn [now created] (- (now) created))] (age-ms (constantly 1500) 1200))
;; => 300
```

Suss has no JVM class names such as `clojure.lang.Keyword`. Test values with
predicates such as `keyword?`. Extend protocols to Suss's own types, with
`default` in place of `Object`. Unlike `Object`, `default` applies to nil too,
unless the protocol is extended to `nil`. A library that also runs on the JVM can put
each in its own reader branch:

```cljc
(defprotocol Label (label [x]))
(extend-protocol Label
  #?(:suss Keyword :clj clojure.lang.Keyword) (label [x] (name x))
  #?(:suss string :clj String) (label [x] x)
  #?(:suss default :clj Object) (label [x] (str x)))
```

Catch `Exception`, `Throwable` or `ExceptionInfo` as in Clojure. More specific JVM
classes such as `ArithmeticException` do not exist, and naming one is a compile
error. Signal expected domain failures with `ex-info`. Catch `:default` to also
catch thrown values that are not exceptions, inspect `ex-data` and rethrow
unrelated failures.

```clojure
(try (throw (ex-info "Zero divisor" {:kind :zero-divisor})) (catch :default e (if (= :zero-divisor (:kind (ex-data e))) :undefined (throw e))))
;; => :undefined
```

## Check core idioms

Comprehensions, side effects, conditional dispatch and threading preserve
source order. Use `some->` when nil should stop the chain.

```clojure
[(vec (for [x [1 2]] (inc x))) (let [a (atom 0)] (dotimes [_ 3] (swap! a inc)) @a) (condp = 3 3 :yes :no) (some-> "abcd" (subs 1 3))]
;; => [[2 3] 3 :yes "bc"]
```

Realize lazy results at the boundary. Convert a transient back to a
persistent collection before sharing its result.

```clojure
[(vec (sort-by count ["aa" "b"])) (vec (keep identity [nil 1])) (vec (distinct [1 1 2])) (frequencies [:a :a]) (nthnext [1 2] 1) (persistent! (pop! (transient [1 2])))]
;; => [["b" "aa"] [1] [1 2] {:a 2} (2) [1]]
```

Use `with-out-str` to capture printed output. Regular expressions use the
portable pattern engine. See the formatting limits below.

```clojure
[(with-out-str (print "ok")) ((memoize inc) 1) (re-find #"b+" "abbc") (re-matches #"b+" "bb") (format "%05.2f" 3.14159)]
;; => ["ok" 2 "bb" "bb" "03.14"]
```

## Preserve false and missing values

A JavaScript truthiness check can discard a stored false. The third argument
to `get` applies only when the key is absent. Use `contains?` if nil is also
a meaningful value.

```clojure
(let [settings {:debug false}] [(get settings :debug true) (get settings :verbose true)])
;; => [false true]
```

## Keep updates explicit

Use a persistent map for an open set of properties. Keep the value returned
by an update. The original map remains available.

```clojure
(let [m {:a 1 :b 2}] [m (update-vals m inc)])
;; => [{:a 1, :b 2} {:a 2, :b 3}]
```

Use `into` to realize the results of a lazy pipeline when the caller needs a
vector. For typed host boundaries see [WIT values](wit-values.md).

```clojure
(->> [1 2 3 4] (filter odd?) (map inc) (into []))
;; => [2 4]
```

Computed keys in a [literal](collection-literals.md) are checked for
duplicates after evaluating the entries.

```clojure
(let [k :tag] (try {k 1 :tag 2} (catch :default e (ex-message e))))
;; => "Duplicate key: :tag"
```

When a later value should replace an earlier one, use `assoc`.

```clojure
(let [k :tag] (assoc {k 1} :tag 2))
;; => {:tag 2}
```

## Check numeric boundaries

Integer literals can retain precision beyond the binary64 safe integer
range. Division can produce a ratio. Use `==` for numeric comparison across
categories. The equality predicate `=` distinguishes integer and floating
point values. See [ADR-0003](../adr/0003-clojure-numeric-tower.md).

```clojure
[(+ 9007199254740992 1) (/ 3 2) (= 2 2.0) (== 2 2.0)]
;; => [9007199254740993 3/2 false true]
```

## Scope changes to dynamic Vars

Use `binding` to change a dynamic setting for one computation. Exiting the
body restores the previous setting, including on an exception.

```clojure
(binding [*print-length* 2] (pr-str [1 2 3]))
;; => "[1 2 ...]"
```

Use `with-bindings` for a map of dynamic Vars to values, or
`(with-bindings* bindings f & args)` for an existing function. Frame
values are visible through `(get-thread-bindings)`. Use
`(thread-bound? & vars)` to ask whether all of them are bound, including
bindings to nil. Frames are local to a cooperative execution context.
`bound-fn` carries a snapshot of active overrides into a later invocation.

```clojure
(with-bindings {#'*print-length* 2}
  [(thread-bound? #'*print-length*) (get (get-thread-bindings) #'*print-length*)])
;; => [true 2]
```

`(with-redefs-fn bindings f)` replaces the corresponding **roots** while
calling the zero-argument function. An existing dynamic binding still takes
precedence. Other tasks sharing a store can see temporary roots. Use
`var-get` or an indirect call when testing replacements. Compiled direct
calls and inlined operations can bypass Var lookup. Both scopes restore
previous values on ordinary return or a thrown exception.

## Look up keywords and walk parsed elements

`find-keyword` accepts a keyword, symbol, string or separate namespace
and name strings. A miss returns nil without adding an intern entry.
The intern table belongs to the current store. A keyword literal in the
same compiled unit may already be interned. Use a computed string when
testing for an absent entry. `(find-keyword nil "a/b")` probes the name
containing a slash, distinct from `(find-keyword "a" "b")`.

`(xml-seq root)` walks parsed `:tag` and `:content` maps in depth-first
order, preserving text children. Provide the parsed tree yourself.
Traversal is lazy, with the same sequence lookahead as `tree-seq`.

## Check dependencies and assumptions

* Choose explicit imports in the leading [namespace declaration](runtime-namespaces.md).
  The compiler resolves dependencies in their declared phase.
* Suss characters are one-unit UTF-16 strings. A parser that expects a
  string can therefore accept a character literal as input. See
  [indexed strings](indexed-strings.md).
* Check the [public inventory](../compatibility/README.md#review-overlay-schema)
  before porting JavaScript interop or assuming an arity. The `alternative`
  field gives the replacement for each host-specific exclusion.
  Use the `arities` field for Suss callers and `upstream` for the pinned
  source signature. A nil signature is possible for a value or a callable
  defined without a parameter vector in the declaration.

## Measure time and protect shared state

Suss excludes `time`. Clojure evaluates the expression once, prints elapsed
milliseconds to `*out*` and returns the value. A component may lack both a
monotonic clock and an output stream. Measure the call in the native benchmark
harness, or grant the component a clock import and send the elapsed duration
to an explicit output function. Use the same clock for both readings.

Suss excludes `locking`. Clojure acquires a reentrant monitor on the given
object and releases it even when the body throws. Another owner must wait.
A single thread can still reenter a component, and evaluating a body alone
provides no exclusion. Keep a single state transition in `swap!` with a pure
update function. For a sequence of effects, give one task ownership and
serialize requests to it.

## Choose how work makes progress

Core `future` and `future-call` queue synchronous work in the current store.
Dereferencing a pending future or promise and calling `await` on an agent
drive runnable work in submission order. Keep these operations short. Work
does not advance in the background. A cancelled queued future releases its
body. Running work cannot be preempted. Dynamic bindings travel with the
submitted work. Delivering a promise again leaves its first value intact.

A zero timeout polls immediately. With no clock or blocking threads, a
positive timeout allows cooperative progress and returns the fallback if
the queue empties. It cannot enforce a wall-clock deadline. A wait without
a fallback throws when nothing can complete it. For suspension, external
I/O and cancellation across a WIT boundary, use `suss.async/future` and
`suss.async/await`.

A ref transaction stages writes until the outer `dosync` returns. All
validators run before publication. A thrown body or invalid value discards
the writes and queued agent sends. Watches see committed state. Keep
side effects outside a transaction. A bound function uses the transaction
active at invocation. Dereferencing a pending future or promise inside
`dosync` cannot drive another task, since that could interleave commits.
Complete that work before entering the transaction. Agents process one action at a time.
Both `send` and `send-off` use the same queue. An agent in `:fail` mode
retains its error and pending actions until `restart-agent`.

## Formatting and matching

`format` and `printf` support `%s`, `%b`, `%c`, `%d`, `%o`, `%x`, `%f`,
`%%` and `%n`, including argument indices, widths, padding and decimal
precision. Use fixed decimal punctuation. Locale, date and scientific
directives are unavailable. A `re-matcher` retains a position for successive
one-argument `re-find` calls. Use `re-groups` after a successful match.
