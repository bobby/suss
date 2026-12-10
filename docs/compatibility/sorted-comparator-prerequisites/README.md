# Whole sorted comparator prerequisites — Refs #18 and #19

This authoring checkpoint retains complete pinned `ci-reduce:1545–1567`,
`compare-symbols:1115–1125` and `compare-keywords:3462–3472` from ClojureScript
`c4295f303100bbf5afac449242d30bca1126f1a1`. Whole declaration/file/adaptation
hashes, original source ranges, the upstream notice are
packaged here with the shared [upstream license](../../../runtime/core-import/epl-v10.html). All 337 existing recipe selections remain unchanged and ordered;
three complete forms are appended. Reviews remain `:in-progress`.

`ci-reduce` retains its exact documentation, private metadata, not-native
argument metadata, both arities, empty/no-init callback, initial element seed,
explicit initial value, count-before-element order, reducer calls, early reduced
dereference and recurrence. Qualified zero?/</inc preserve immutable macro
lowering. Upstream not-native lowering invokes owner protocol methods directly,
so this adaptation retains canonical -count/-nth dispatchers at definition time
rather than adding mutable public dispatcher dependencies. Those dispatchers
still resolve protocol methods dynamically. Public reduced?/deref calls remain
live. Full malformed/native-owner boundary equivalence is not established by
this source checkpoint and needs executing validation.

Both identifier comparators retain every original stored identity, namespace
presence/absence, namespace ordering/tie and name branch and their field-read
order. Each has an original private lexical defaultCompare equivalent: qualified
binary > first, then <, with repeated left/right conversion. No public compare
recursion or mutable >/< capture is used. The Closure algorithm is re-expressed;
no Closure code was copied or relabeled as EPL source.

## Oracle

`tests/oracle/sorted-prerequisite-cases.json` holds 35 cases (#597), which
`portable_sorted_comparator_prerequisites` checks in both phases. Its 18
identifier cases compare symbols and keywords with public `compare`, recorded
on JVM Clojure 1.12.6. Six are known failures (#625): JVM Clojure returns the
`String.compareTo` difference of namespaces or names, while Suss returns -1 or 1.
The 15 `ci-reduce` cases are Suss-only. They run on probe types in
`tests/oracle/preludes/sorted-prerequisite.cljc`. Two more Suss-only cases check
that `compare-symbols` and `compare-keywords` don't call a rebound public
`compare`, `<` or `>`, which direct linking guarantees. The other cases that
rebound a core var and expected core to see it are gone (#278).
