# Constructor source AST transport

Compiled macro environments retain the analyzed class and ordered argument
operands of `new` before native nominal construction. The source record exposes
`:op :new`, `:class`, `:args` and `:children [:class :args]`. Trailing-dot syntax
is rewritten to actual `(new Constructor ...)` syntax before source facts are
captured, in the existing analysis frame. Callee and arguments are analyzed once;
the physical construction path is unchanged.

Source type declarations record their field count before method analysis. These
genuine declaration facts supply the default `function` tag, `:type true`,
`:num-fields` and `:record false`, with source metadata retaining precedence.
Constructor result tags use the resolved global/local/field name, not runtime
descriptor inspection. A computed class has a present nil source tag; that is
not an inferred usable type.

The original implementation follows pinned `cljs/analyzer.cljc` at
`c4295f303100bbf5afac449242d30bca1126f1a1`: `parse-new`2670–2696,
`parse-type`3614–3649 and the trailing-dot rewrite4321. No core forms are copied.
The source inference adaptation retains its upstream copyright and EPL-1.0
notice and references the unchanged source hash; the distributed
[EPL license](../../runtime/core-import/epl-v10.html) is retained. Java and Node
are development-only oracles.
