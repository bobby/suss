# Scalar source AST facts in compiled macro environments

Metadata-free scalar initializer records in `&env` now expose `:op :const` and a
present `:val`, including nil and false. The value comes from the retained
analyzed source form through the rooted data bridge. Neither source execution
nor a physical HIR/runtime value determines this fact. Existing `:form`, `:env`,
inferred tags and `:suss/lowering` remain available. Scalar nodes have no
`:children` field, matching the pinned analyzer's observed field presence.

The field contract follows pinned ClojureScript
`c4295f303100bbf5afac449242d30bca1126f1a1`, `analyzer.cljc`'s
`analyze-keyword` and `analyze-form` (lines1527 and4560–4600).
The source SHA-256 is
`297802c627474434f1ef868e31f5f9913c290a4e80c509a40c704dced95bbf47`.
The upstream copyright/EPL notice and [distributed license](../../runtime/core-import/epl-v10.html)
remain recorded. Native graph transport and fixture helpers are original code;

The subsequent [local reference increment](compiled-macro-local-reference-asts.md)
adds genuine `:local` operation/declaration fields for resolved lexical symbols.
The earlier local-read test now checks that operation while retaining absent
constant-value and separate native-lowering assertions; arithmetic remains
unclassified. This supersedes only the earlier partial absence-of-operation
expectation for lexical reads.
