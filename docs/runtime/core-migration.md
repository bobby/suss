# Moving portable Clojure and ClojureScript code to Suss

Start the compiled prompt with `suss repl`. Each example below is a complete
form. The result after `;; =>` is recorded by the pinned JVM Clojure oracle.
The [expression corpus](../../tests/oracle/expression-core-cases.json) runs
these same examples in the Runtime and Macro stores.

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
