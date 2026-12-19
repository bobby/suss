# Collection literals

Suss evaluates entries from left to right, including set elements and maps
larger than eight pairs. Each key runs immediately before its value. The
compiler captures the constructor or factory before evaluating entries.
A thrown entry prevents later effects and construction. Iteration order
is independent of [evaluation order](../design/suss-0.3.1.md#12-session-protocol-and-decisions).

Map and set literals check for duplicate values, including keys computed at
run time. All entry expressions finish before the constructor checks for
duplicates. A duplicate raises a catchable error.

```clojure
(let [k :a]
  (try {k 1 :a 9}
       (catch :default e (ex-message e))))  ; => "Duplicate key: :a"

(let [k :a] (assoc {k 1} :a 9))            ; => {:a 9}
```

The compiler passes an interleaved array of keys and values to the Suss
`createWithCheck` factory for dynamic maps. Small maps use
`PersistentArrayMap`, and larger maps use `PersistentHashMap`. The hash
map and set factories detect repeated keys by checking the size as they
build the transient collection. The small map factory uses the same key
equality as lookup. Ordinary updates and constructors retain their own
duplicate policies.

## References

The constructor interfaces derive from the pinned ClojureScript compiler
[`emit-map`, `emit-vector` and `emit-set`](../../clojurescript/src/main/clojure/cljs/compiler.cljc)
under EPL 1.0. [Factory adaptations](../compatibility/sequence-loader-provenance.json)
retain their source hashes. The [literal corpus](../../tests/oracle/collection-literal-cases.json)
checks constructor capture and evaluation order. The [macro map corpus](../../tests/oracle/macro-map-cases.json)
compares actual map and set behavior with Clojure.
