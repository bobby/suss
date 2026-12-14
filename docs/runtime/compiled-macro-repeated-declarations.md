# Repeated declarations in compiled macro environments

A repeated `declare` previously replaced existing source declaration facts even
when the runtime cell already held a value. Source macros then observed changed
privacy, docs, inferred tags, callable method facts and source positions.

The common definition analyzer now preserves the existing immutable declaration
revision when there is no initializer and merged reader metadata contains a
truthy `:declared`. It validates symbols, namespaces and binding ownership first.
Fresh declarations still create records. Ordinary defs and false/nil `:declared`
replace records; initializer-bearing defs still stage a new provisional record
and execute their initializer. Generated `:declared true` overrides user false/nil metadata, matching the pinned
`vary-meta`/`assoc` expansion. The runtime definition path remains unchanged.

## Source reference

Policy comes from pinned ClojureScript
`c4295f303100bbf5afac449242d30bca1126f1a1`, `core.cljc`175–176 and
`analyzer.cljc`2092–2172 (SHA-256 `297802c627474434f1ef868e31f5f9913c290a4e80c509a40c704dced95bbf47`). The implementation
is original Rust; the upstream source retains its EPL-1.0 license and notices in
the pinned development submodule. No upstream source is shipped by this change.

`compiled_macro_repeated_declarations.rs` executes actual `declare` forms and
inspects both namespace snapshots and the live catalog. All 18 fields retain
presence, value and data shape; reader spans are normalized separately from
selected source-position values. Both caller phases collect GC before decoding.
Existing function values, scalar values and once-only initializer effects are
also asserted. Finite helper/caller fuel is 100 million; defaults are unchanged.
