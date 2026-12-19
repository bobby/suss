# Whole record runtime graph dependencies

Ten complete pinned forms are authored: comp, partial, juxt, merge, merge-with,
update, select-keys, zipmap, gensym_counter and gensym. All declaration docs,
outer and returned arities and callback order are retained. Patches expand
defn and reader shorthands. Gensym uses the immutable nil? guard.
`select-keys` uses `find` to keep the stored key and value, including
nil, false and the keyword `:cljs.core/not-found`. It preserves the input
metadata and only requires associative input when a key is requested.
The counter is an ordinary upstream def, not defonce; no per-expansion reset is
introduced. Public calls remain live. Upstream EPL notices/licenses are retained
by the importer.

The [JVM cases](../../../tests/oracle/record-graph-runtime-cases.json)
exercise map presence, callback order, captures and counter reuse in both
compiled phases.

`python3 -B scripts/provenance.py` checks the complete
ordered ten-form group and exact reconstruction from the pin.
