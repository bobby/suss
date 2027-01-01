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
  the visitation order. A direct call such as
  `(walk/macroexpand-all '(when a (when b x)))` expands the outer form
  and then recursively visits its expansion, even inside nested quotes.
  It uses the same caller environment, expansion limits and generated
  forms as [macroexpand](compiled-repl-macros.md#inspecting-quoted-forms).
  Keys that become equal during expansion collapse as in `into`. The
  last value wins. The walk resolves quoted macro names independently
  of surrounding local bindings. Pass a quoted form. Indirect invocation throws because runtime values
  have no compiler environment.
  Suss considers `(cons 1 [2 3])` a list, so `walk` rebuilds it with `list`.
  JVM Clojure treats it as a sequence. Compare the elements when writing
  portable code that walks a `cons`.
* `clojure.zip` includes all 28 zipper operations. Use `vector-zip` for a
  vector tree, `seq-zip` for nested sequences, or `zipper` with your own
  branch, children and reconstruction functions. `xml-zip` operates on
  element maps with `:content` and string leaves. Supply parsed elements.
  After editing a location, call `root` to rebuild the tree.
* `clojure.repl` has `doc`, `source`, `dir`, `apropos`, `find-doc`, `pst` and
  `root-cause`. See [the REPL](compiled-repl.md#unix-project-sessions) for how
  the prompt answers them.
* `clojure.data/diff` returns the parts unique to the left input, unique
  to the right input and common to both. Maps compare by key, sets compare
  by membership and sequential values compare by index. A custom type can
  implement `EqualityPartition` with `(equality-partition [x] :my-type)`
  and `Diff` with `(diff-similar [a b] ...)`. Equal inputs short-circuit.
  Unequal inputs in the same partition dispatch on the left value.
  Inputs in different partitions yield `[a b nil]`.

## Templates and reducers

```clojure
(ns pipelines
  (:require [clojure.template :as tmpl]
            [clojure.core.reducers :as r]))

(tmpl/apply-template '[x] '(+ x x) '[21])     ;; => (+ 21 21)
(tmpl/do-template [x y] (println x y) 1 2 3 4)
(r/fold 2 + + (r/map inc (r/filter odd? [1 2 3 4]))) ;; => 6
```

`apply-template` requires a vector of symbols. It performs structural
substitution, including in quoted data. A short values collection leaves
unmatched symbols intact. The `do-template` macro expands complete groups
in order. Each occurrence evaluates its substituted expression. An incomplete
final group is ignored. A zero-width group with values is rejected.

`r/reduce` supplies `(f)` as the default initial value and reduces maps by
key and value. A `reducer` transforms the reducing function once per
reduction. A `folder` also implements `CollFold`. When mapping over a map,
ordinary reduction feeds entries to the mapper and folding feeds key and
value separately. Stateful `take`, `take-while` and `drop` use one serial
reduction. `map`, `mapcat`, `filter`, `remove` and `flatten` preserve folding.
`take` can inspect one extra value before returning a reduced result.

`fold` calls `(coll-fold coll n combinef reducef)` with a default threshold
of 512. Vectors split in half until each leaf has at most n values.
Use a threshold of at least one. The leaves start with `(combinef)` and combine
left to right in tree order. Supply an associative combiner with an identity,
for example `(r/monoid into vector)`. Other collections use one serial
reduction unless they implement `CollFold`. A reduced result stops its
current leaf. No threads are spawned. The two JVM-only names, `pool`
and `fjtask`, require Java fork/join. Use `fold` for pure computations
or explicit Suss tasks for cooperative work.

`(r/cat)` creates a mutable leaf. `(r/append! leaf item)` mutates and returns
it. Use `foldcat` to build a collection, `(r/cat ctor)` for another identity
constructor, or `(r/cat left right)` to concatenate counted, reducible,
seqable pieces. Prefer `cat` over the raw `->Cat` constructor, which trusts
the supplied count. Consume the result with `seq`, `count` or `r/reduce`.
For indexing, sequential equality or printed vector syntax use `(vec (seq result))`.
A reduced value stops the current child in `cat` or `flatten`. Each child
unwraps its own result. `mapcat` also stops the enclosing
reduction.

## Math

Use `math/sqrt` in place of Java interop such as `Math/sqrt`. Constants
`PI` and `E`, `sqrt`, `floor`, `ceil`, `rint`, `round`, `signum`, `copy-sign`,
`to-degrees` and `to-radians` use double precision. `rint` rounds ties to
even and returns a double. `round` rounds ties toward positive infinity
and returns a long. `add-exact`, `subtract-exact`, `multiply-exact`,
`increment-exact`, `decrement-exact` and `negate-exact` check long overflow.
`floor-div` and `floor-mod` round the quotient toward negative infinity.

The [call shape inventory](../compatibility/library-publics.edn) covers
all 45 public names. Angles use radians. `atan2` takes y before x.
`scalb` takes a double and an integer scale factor. `get-exponent`
returns an integer. `random` takes no arguments and uses the same
non-cryptographic source as `rand`. It returns a double in [0, 1).
Native sessions supply randomness. A synchronous component can select
`wasi:random/random` in its world for automatic randomness. This provider
cannot be combined with explicit host mappings. The direct browser loader
has no ambient randomness. All other functions work without a host import.

### Numerical behavior

The Suss implementations use binary64 arithmetic, the existing square-root,
sign and rounding primitives, and two exact bit reinterpretations. Their
source is [clojure-math.sus](../../crates/suss-compile/src/portable/stdlib/clojure-math.sus).
The public API follows Clojure 1.12.6 under EPL-1.0. The numerical kernels
are original Suss code using the mathematical identities below.

The JVM corpus checks the exact representation operations and special cases,
including signed zero, domain errors, infinities, subnormals and ties.
For finite approximations the [expression cases](../../tests/oracle/expression-core-cases.json)
measure absolute error in units of the JVM result's last place (ULP).
The bounds below are regression thresholds on those inputs. They allow
for both binary64 evaluation and JVM rounding. They are not proofs of
correct rounding over all doubles.

| Functions | Bound | Method and rationale |
| --- | --- | --- |
| `get-exponent`, `ulp`, `next-after`, `next-up`, `next-down`, `scalb`, `IEEE-remainder` | Exact | Bit steps, exact power-of-two scaling with one possible subnormal rounding, or binary subtraction with quotient parity for ties. |
| `sin`, `cos` | 2 ULP | Reduce with a 1280-bit fixed-point π/2 computed by Machin’s formula. The first omitted Taylor term on the reduced interval is below 1e-19. The remainder and polynomial are rounded separately. |
| `tan` | 4 ULP | Divide two rounded trigonometric results. |
| `atan` | 2 ULP | Reduce by reciprocal and angle addition before evaluating an alternating series on a domain bounded by √2 − 1. |
| `atan2`, `asin`, `acos` | 4 ULP | Ratio and quadrant correction, with a factored square root for the inverse functions near ±1. |
| `exp`, `expm1`, `log`, `log1p`, `log10` | 2 ULP | Split log(2), series near zero, compensated division and addition. Keep small increments separate to avoid cancellation. |
| `pow` | 4 ULP | Carry the low logarithm and the product residual into the exponential. Extra rounding comes from composing both approximations. |
| `cosh` | 2 ULP | Combine the exponential and its reciprocal, scaling first near overflow. |
| `sinh`, `tanh` | 4 ULP | Combine `expm1` with a quotient to preserve small inputs. Both steps round. |
| `hypot`, `cbrt` | 2 ULP | Scale by powers of two before squaring or applying Newton iteration. Allow for rounding in products and root evaluation. |

## Application tests

Use [clojure.test](testing.md) in a native Suss script or the REPL. Load
test namespaces with an ordinary require and use `run-tests` for a summary.

## Specs

`clojure.spec.alpha` and `clojure.core.specs.alpha` describe and check data.
Suss has no generators and can't instrument functions. See
[clojure.spec](spec.md).

## Text and data output

See [text I/O](text-io.md) for successive reads, scoped resource management
and granted file access. [Pretty printing](pprint.md) covers the data and
table APIs of `clojure.pprint`, supported writer options and alternatives
for the Common Lisp formatter and code layout.
