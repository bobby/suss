# Portable standard libraries

Use a literal require in the leading namespace form. These libraries run in
both Runtime and Macro. Each phase has its own bindings.

```clojure
(ns example
  (:require [clojure.walk :as walk]
            [clojure.zip :as zip]
            [clojure.data :as data]
            [clojure.math :as math]))

(walk/keywordize-keys {"a" [{"b" 1}]})        ;; => {:a [{:b 1}]}
(-> (zip/vector-zip [[1 2] 3])
    zip/down zip/down (zip/edit + 4 5) zip/root) ;; => [[10 2] 3]
(data/diff [1 2 3] '(1 4))                  ;; => [[nil 2 3] [nil 4] [1]]
(math/sqrt 2.25)                             ;; => 1.5
```

The [public inventory](../compatibility/library-publics.edn) gives each
supported call shape. The [expression corpus](../../tests/oracle/expression-core-cases.json)
exercises each one against Clojure 1.12.6. Require `clojure.string` and
`clojure.set` for [string and relational operations](core-migration.md).
Use [clojure.edn](read-string.md) for data-only parsing.

## Tree traversal and comparison

* `clojure.walk` traverses finite data in pre-order or post-order, including
  map entries and record values. Walking a sequence consumes it. Replacing
  a node in pre-order also walks the replacement. Both demo functions print
  the visitation order. `macroexpand-all` is excluded because Suss expands
  macros at compile time. Use [macroexpand](compiled-repl-macros.md#inspecting-quoted-forms)
  on a quoted form to inspect its outer expansion.
  Suss considers `(cons 1 [2 3])` a list, so `walk` rebuilds it with `list`.
  JVM Clojure treats it as a sequence. Compare the elements when writing
  portable code that walks a `cons`.
* `clojure.zip` includes all 28 zipper operations. Use `vector-zip` for a
  vector tree, `seq-zip` for nested sequences, or `zipper` with your own
  branch, children and reconstruction functions. `xml-zip` operates on
  element maps with `:content` and string leaves. Supply parsed elements.
  After editing a location, call `root` to rebuild the tree.
* `clojure.data/diff` returns the parts unique to the left input, unique
  to the right input and common to both. Maps compare by key, sets compare
  by membership and sequential values compare by index. The JVM library's
  implementation protocols `Diff` and `EqualityPartition` and their methods
  `diff-similar` and `equality-partition` are excluded. Convert custom values
  to maps, sets or vectors before calling `diff`. Use `vec` for array inputs.

## Math

Use `math/sqrt` in place of Java interop such as `Math/sqrt`. Constants
`PI` and `E`, `sqrt`, `floor`, `ceil`, `rint`, `round`, `signum`, `copy-sign`,
`to-degrees` and `to-radians` use double precision. `rint` rounds ties to
even and returns a double. `round` rounds ties toward positive infinity
and returns a long. `add-exact`, `subtract-exact`, `multiply-exact`,
`increment-exact`, `decrement-exact` and `negate-exact` check long overflow.
`floor-div` and `floor-mod` round the quotient toward negative infinity.

The following JVM math functions are excluded. Use `rand` for `random`.
For a fixed small integer power, use multiplication. For general powers,
transcendentals and precision-sensitive functions, pass precomputed inputs
or declare an explicit host function through [WIT imports](wit-imports.md).

| Group | Excluded names |
| --- | --- |
| Trigonometry | `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh` |
| Powers and logarithms | `pow`, `exp`, `expm1`, `log`, `log10`, `log1p`, `cbrt`, `hypot` |
| Floating-point operations | `IEEE-remainder`, `get-exponent`, `next-after`, `next-down`, `next-up`, `scalb`, `ulp` |

## Excluded namespaces

| Namespace | Why | Portable alternative |
| --- | --- | --- |
| `clojure.pprint` | The Common Lisp formatter and column-sensitive writer dispatch are unavailable. | Use `pr-str` for strings, `prn` to print data and `format` for fixed layouts. In Rust tooling use `suss_reader::edn::print_pretty` for EDN. |
| `clojure.test` | Suss has no public test discovery, fixture registry or reporting framework. The vendored suite's harness is private to the compiler tests. | Put checks in ordinary functions that throw `ex-info` on failure. Call them from a Suss script. For shared code, run `clojure.test` on the JVM and check the same data in Suss. |
