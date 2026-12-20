# Lazy sequences and realization

A lazy sequence runs its thunk on demand and retains a successful result.
Repeated access after garbage collection reuses that result. A failed thunk
can be retried. Use `realized?` to inspect a pending value without demanding
it. The Runtime and Macro phases exercise these behaviors separately.

## Metadata

Installing different metadata with `with-meta` realizes a lazy sequence
once. The original and the new wrapper share that result. An exception
during realization propagates to the caller of `with-meta`. Querying
`realized?` alone leaves the thunk pending. The [lazy sequence](../../tests/oracle/lazy-execution-cases.json)
and [realization](../../tests/oracle/realization-cases.json) cases compare
the ordered effects against JVM Clojure.

## Testing

Run `python3 scripts/oracle.py record lazy-execution realization syntax-quote`
to refresh the JVM fixtures. Run `python3 scripts/oracle.py --check` to
verify them without a JVM. The shipped compiler uses no Java dependency.

The [syntax quote cases](../../tests/oracle/syntax-quote-cases.json) exercise
unquote, splicing and evaluation order. Native tests check reader positions,
generated symbol identity, retained roots and handling of malformed macro
data. Direct construction of a Suss LazySeq in a native test exercises the
Suss representation.

The imported IPending and LazySeq definitions originate in ClojureScript
`c4295f303100bbf5afac449242d30bca1126f1a1`, core.cljs lines 814–819 and
3584–3667. The [recipe](../compatibility/core-import.json) records source
hashes and patches. The adaptation uses `fn*` for anonymous functions to
avoid shadowing by the field named `fn`. The pinned default for `LITE_MODE`
is false. [Upstream licensing](../../runtime/core-import/epl-v10.html) applies.
