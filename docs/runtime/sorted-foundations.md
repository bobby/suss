# Retained sorted protocols

Suss core imports ClojureScript's `ISorted` and `IComparable` declarations
unchanged; Suss's sorted map and set implement them.

The upstream checkout is ClojureScript 1.12.134 at
`c4295f303100bbf5afac449242d30bca1126f1a1`. The source is
`clojurescript/src/main/cljs/cljs/core.cljs`:

| Declaration ID | Source range | SHA-256 |
| --- | --- | --- |
| `runtime:ISorted:782` | 782–797 | `b1e207d553f428b54033a078b2093aa2b18babcd27020f13607938b070b0c7d1` |
| `runtime:IComparable:865` | 865–869 | `88f0015b03c6b1abe54df3846a812e146076e59cb95105c6fe39bd1d2678ed6f` |

Both recipe entries use `patch: null`, classification `:portable`, public
visibility and nil declaration arities. Protocol methods have these public fixed
arities, including their receiver:

| Protocol | Method | Arity |
| --- | --- | --- |
| ISorted | `-sorted-seq` | 2 |
| ISorted | `-sorted-seq-from` | 3 |
| ISorted | `-entry-key` | 2 |
| ISorted | `-comparator` | 1 |
| IComparable | `-compare` | 2 |

The importer retains every docstring, `^clj`/`^number` annotation and signature.
Selections append to the existing recipe so existing extracted paths remain
stable. New originals are `runtime/core-import/extracted/0319.cljs` and
`0320.cljs`; the manifest records exact byte ranges, pin, source/extracted/adapted
hashes, review dependencies and test references. Existing EPL-1.0 notices,
upstream LICENSE and epl-v10.html remain in the shipped artifact directory.
There is no source patch, omitted branch or replacement host implementation.

## Probe and corpus

`tests/oracle/preludes/sorted-interface.cljc` defines a probe type. Its scalar
method results expose receiver values, key arguments, direction and comparator
calls, and append a digit to a trace for each operand. It is not a sorted
collection: the scalar `-sorted-seq` results test dispatch only. An unrelated
type with identical fields supplies negative nominal checks.

`tests/oracle/sorted-interface-cases.json` holds 27 cases, which
`core_sorted_interfaces` checks in both phases (#597). They cover all five
signatures, both directions, all comparison signs, returned comparator identity
and invocation, captured functions, nominal markers and callee, operand and
method effect order. All are Suss-only, because ISorted and IComparable are
ClojureScript protocols; JVM Clojure's are `clojure.lang.Sorted` and
`java.lang.Comparable`. A second test covers complete-source reload, protocol
bindings, the `cljs.core`/`suss.core` aliases, arity and nonimplementor errors,
recovery and public redefinition.
