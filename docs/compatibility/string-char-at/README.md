# String indexing

Suss strings use UTF-16. A character is a one-unit string, including when
the unit is half of a surrogate pair. The JVM oracle prelude converts a
Java character to a string for comparison.

* `.charAt` takes one index. The runtime uses the checked integer cast,
  then throws on a negative or out-of-bounds index. Fractions truncate
  toward zero and NaN selects index zero.
* Both arities of `get` on strings use JVM Clojure's `Number.intValue`
  conversion before checking bounds. For example, the long 4294967297
  narrows to 1. A non-number or out-of-bounds index yields the default
  value, which is nil for the two-argument form.

`scripts/oracle.py record string-get` records the corpus on JVM Clojure.
`portable_string_get.rs` checks it in REPL and Macro sessions and separately
checks the shared method's identity after GC. The original ClojureScript
captures in this directory document the earlier behavior.
