# Metadata on compiled macro forms

This M3-03 prerequisite retains reader metadata as actual compiled persistent-map
data across the native form bridge. Quoted symbols, lists, vectors and maps use
retained `with-meta` and `-assoc` source/protocol bindings. Prefix metadata is
normalized before constructing values: keywords mean `{key true}`, symbols/strings
mean `{:tag value}`, and inner prefixes merge before outer prefixes. Reader-key
comparison ignores spans/metadata, shares list/vector sequential data equality,
and compares map/set data without relying on iteration order. Duplicate map entries compare by their last value, and set members compare
by unique data, including native Forms with repeated entries. An existing inner
key object remains while the outer value wins. Metered traversal/comparison work
bounds syntax normalization through the compilation allowance, without a fixed
depth64 cap. Actual compiled association supplies
equality of evaluated runtime keys; the reader-data comparison does not replace
that runtime operation. Ordered HIR temporaries avoid deep association chains.

Ordinary vector/map/set and empty-list metadata evaluates expressions in the surrounding lexical
environment after collection entries. The `with-meta` callee is captured first.
Reader merging removes overridden expressions before analysis or evaluation.
Quoted literals and native form transport retain metadata
as data. Discarded data values are not constructed, so redefining a public vector
factory cannot expose discarded metadata. Surviving metadata entries use textual
order, following the accepted source-order decision instead of the pinned reader's
incidental hash iteration or prefix insertion order.

Ordinary runtime constants and collection literals elide generated reader
positions and `cljs.analyzer/analyzed`. Explicit annotations survive, including
position keys written by users or returned in a fresh macro metadata map. The
internal `suss.bootstrap/quote-form` compiler form shares quoted-data lowering but
preserves explicit reader metadata for native form transport and `&form`. This
purpose is explicit; Runtime and Macro phases have the same literal semantics.
The form bridge calls it directly on reader forms, without printing or rereading.

The decoder accepts canonical metadata maps, preserves them as one reader metadata
form at the macro call span, and traverses them under the existing depth/node/UTF16
bounds. Nil differs from an explicitly empty metadata map in native form transport.
Non-map or foreign metadata and cycles remain errors. Metadata of each syntax node
is distinct from metadata on the backing objects of its sequence representation.

Seven complete pinned chunk declarations (`IChunk`, `IChunkedSeq`, `IChunkedNext`,
`ArrayChunk`, `array-chunk`, `ChunkedSeq`, `chunked-seq`) are retained for actual vector chunk sequences. Defn bootstrap and typed Error adaptations keep all signatures,
methods and branches, with source hashes and EPL notices. Canonical chunk sequences
are decoded from actual vector/node/trie storage, not an eager fake collection.

Vector offsets use the runtime remainder operation. The public `rem`
function is checked against JVM Clojure in the Runtime and Macro phases.
The corpus in `tests/oracle/macro-remainder-cases.json` includes signed zero,
large doubles, subnormal values and invalid operands.

`tests/oracle/macro-metadata-cases.json` is recorded on JVM Clojure 1.12.6 by
`scripts/oracle.py` (#597), and `compiled_macro_metadata` checks it in both
phases. Its prelude, `tests/oracle/preludes/macro-metadata.cljc`, defines the
`form-tag` and `form-line` macros, which read their call form's metadata.

Metadata keys written in the source, including `:line`, `:column` and
`:file`, survive quotation and ordinary literal evaluation. The reader's
own indexing annotations remain available to macros. As in Clojure, the
`:file` of a namespace found on the source path is relative to its root,
such as `app/core.cljc`, and a script's is the path it was run with (#915).
Error reports give the full path. Metadata expressions
on an empty list literal are evaluated like those on a vector. Quoted
metadata remains data.

The call-order cases check that the callee is evaluated once. A failed
cast to IFn occurs before argument evaluation. Nil passes the cast, as on
the JVM, and fails at invocation after the arguments run. Arity errors
also occur at invocation. Four Suss cases cover IFn and the chunked
sequence protocol.
