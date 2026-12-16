# Compiled transient hash-map lookup

Both retained `TransientHashMap` lookup arities now check the edit token before
traversing nodes or returning the nil-key slot. This enforces design section 4:
transients error after persistence. The pin at
`c4295f303100bbf5afac449242d30bca1126f1a1`, `cljs/core.cljs:8202`, does not guard
these lookup methods. This is an explicit design variance. All existing active
branches and other methods remain in the source adaptation, with EPL provenance
and refreshed manifest hashes.

A missing key returns nil when the caller omits the default, including
a miss in a populated transient map. An explicit default is returned unchanged.
Both phase stores exercise these cases and invocation through IFn.

The native regressions inspect the nil result directly, retain a lookup closure
across GC, check ordered argument effects before rejection and verify recovery
by reading the persisted map. Run `python3 scripts/oracle.py record hamt-lookup`
to refresh the observations on JVM Clojure.
