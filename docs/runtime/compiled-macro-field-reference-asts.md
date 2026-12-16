# Source field reference ASTs

A source symbol resolving to a type field now supplies a portable local AST:
`:op :local`, `:local :field`, its original declaration name and the actual
lexical field record as `:info`. It does not classify a computed invocation or
read the current runtime field value to invent source information.

Field records retain raw `:mutable`, `:unsynchronized-mutable`,
`:volatile-mutable` and `:tag` metadata, including present nil and false. These
are separate from the compiler's combined physical mutability boolean. Unique
field declarations retain present nil `:shadow`; duplicate declarations remain
explicitly rejected. Source line/column come from the original symbol position.
Top AST tag inference keeps nil hints absent and false hints present. Within one
source environment graph, initializer `:info` shares identity with the lexical
field declaration, including fields shadowed by local bindings.

The unchanged parent failed the first plain field assertion: source AST local
classification and `:info` were absent. The repaired focused regression passes.
Complete source AST schemas, identity across separate macro invocations and the
remaining macro bootstrap/cache/evaluator/lifecycle requirements are not certified
by this bounded evidence.
