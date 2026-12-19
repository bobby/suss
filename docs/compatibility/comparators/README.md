# Comparing and sorting values

Suss imports `compare`, `compare-indexed`, `fn->comparator`, `sort`, `sort-by`
and `comparator` from the pinned ClojureScript core. The
[import recipe](../CORE-IMPORT.md) links the adapted forms and the generated
package retains the upstream declarations, notices and EPL license.

## Ordering

`compare` handles identity and nil before numeric and protocol dispatch.
For two strings it returns the difference between the first unequal UTF-16
code units, or the length difference when one is a prefix. Symbols and
keywords use the same comparison for namespaces and names. For example,
`(compare "a" "z")` returns `-25`. Indexed comparisons check length first.

A user implementation of `IComparable` supplies its own result. The default
rejection path and the built-in protocol implementations raise a
catchable error without converting either operand to text. This avoids
running arbitrary user code inside the diagnostic.

## Sorting

`sort-by` applies the key function to the left and right operands of each
comparison. It uses the stable sort implementation, including its handling
of boolean and numeric comparators. Equal keys keep their original order.

```clojure
(sort-by first [[1 :a] [0 :b] [1 :c]])  ; => ([0 :b] [1 :a] [1 :c])
(sort-by first > [[1 :a] [2 :b]])      ; => ([2 :b] [1 :a])
((comparator <) 3 1)                   ; => 1
```

`comparator` converts a strict ordering predicate to a three-way comparator.
It calls the reversed predicate only if the first call returns a falsey value.

## Verification

The [JVM cases](../../../tests/oracle/comparator-cases.json) use the
[Comparable probes](../../../tests/oracle/preludes/comparator.cljc).
`portable_comparators` runs them in both compiled phases and checks the
Suss adapter's numeric results, error representation and retained captures
across GC. The [identifier cases](../sorted-comparator-prerequisites/)
exercise the namespace and name branches. Historical ClojureScript
observations under `evidence/historical-64/` document the implementation
reference before the move to JVM Clojure.
