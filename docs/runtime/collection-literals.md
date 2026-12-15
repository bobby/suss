# Collection literal lowering

The portable HIR now lowers vector, map and set expression entries through
existing array storage, descriptor construction and captured member invocation.
This is bounded compiler evidence for [M2-02 / #9](https://github.com/bobby/suss/issues/9).
It does not implement PersistentVector, PersistentArrayMap, PersistentHashMap or
PersistentHashSet and does not complete M2 or M4.

The user accepted textual evaluation order on 2026-10-01. Every set entry runs in
textual order. Every map key runs before its paired value, then the next pair,
including maps larger than eight pairs. Vector entries also run in textual order.
Large maps bind each entry to a temporary before assembling separate key/value
arrays. Factory owner and method are captured before entry effects. A thrown
entry prevents subsequent entries and factory invocation. This preserves the
[design decision](../design/suss-0.3.1.md#12-session-protocol-and-decisions).
It does not guarantee map/set iteration order.

## Reference and provenance

Constructor interfaces and thresholds were checked against pinned
`clojurescript/src/main/clojure/cljs/compiler.cljc` emit-map, emit-vector and
emit-set, lines552–630, revision `c4295f303100bbf5afac449242d30bca1126f1a1`
(1.12.134, EPL-1.0). The Rust HIR code and development fixtures are original;
no upstream collection implementation is copied or imported by this change.
The pinned source and its license remain in the upstream submodule.

Empty literals read canonical class EMPTY properties. Vectors below32 use the
constructor/EMPTY_NODE interface; larger vectors use fromArray with no-clone true.
Small maps with distinct scalar constant keys use the array-map constructor;
dynamic small maps use createAsIfByAssoc. Large maps use fromArrays after ordered
entry evaluation. Sets use constructor or createAsIfByAssoc paths. Canonical
suss.core classes must be declared; absent classes produce located diagnostics
before fragment initialization, preserving existing bindings and effects.

## Executed evidence

`tests/oracle/collection-literal-cases.json` has 24 cases. Since #597, five
public cases are checked against JVM Clojure: vector and small-map entry order,
literal values (including a 33-entry vector and a 9-entry map), the array-map
class of an 8-entry map literal and the hash-map class of a 9-entry one, and
each key of a large map literal evaluating just before its value. The other 19
are Suss-only: they lower literals onto the development-only stand-in classes in
`tests/oracle/preludes/collection-literal.cljc` through `with-redefs` of the
core classes, and JVM Clojure's reader builds literal collections itself. Their
expected values are Suss's own, as the old corpus pinned them. Four of them
differed from the old ClojureScript reference and record the accepted variance
in their `why`: Suss evaluates set entries, and large-map entries, in textual
order, where ClojureScript and JVM Clojure evaluate them in the order of the
collection the reader built. The stand-in types are not shipped persistent
collections or protocol/equality acceptance.

```sh
cargo test --locked -p suss-cli --test cli_portable_data -- portable_collection_literals:: --test-threads=2
python3 scripts/oracle.py --check
```

Native guards also exercise owner/method capture before entry mutation, direct
vector constructor and EMPTY_NODE capture before entry redefinition, thrown
map/set entries stopping later effects and construction, retained objects after
GC, source-located missing-class errors and compile-atomic binding preservation.

The pre-change vector literal regression failed at HIR lowering. After the order
decision, the large-map regression failed with true where the textual-order
contract requires false, before ordered temporaries were added. Initial probe
setup errors (unmunged EMPTY-NODE property, missing core import and duplicate
syntactic map keys) were corrected in fixtures; these failures are not counted
as compiler passes. The initial17-case exact comparison reported the set-order
mismatch; it was kept visible until the explicit contract decision.

## Remaining boundaries

Complete persistent collection definitions, keyword/symbol expression literals,
quoted collections, runtime literal metadata, reader duplicate-form diagnostics
and the production CLI/AOT pipeline migration remain separate work. Reader
metadata is retained in HIR; this does not establish runtime metadata behavior.
Distinct scalar constants here are nil, booleans, binary64 numbers and UTF-16
strings; this is not a full upstream analyzer constant classification. No new
core inventory declarations are implemented or excluded by these fixtures.
Full workspace, independent PR review and final-head CI gate readiness. Issue#9
stays open pending its complete criterion audit.
