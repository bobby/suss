# Declaration environments

The compiler keeps a namespace snapshot separate from the live catalog.

* Before definition, both collections lack the selected new names.
* During the scalar initializer and function bodies, the namespace snapshot
  lacks the new declaration. The live catalog already has its provisional name,
  source positions and symbol metadata.
* After initializer analysis, both collections have final declaration metadata.
  Explicit definition documentation replaces the symbol documentation in the
  declaration's `:doc`, while `:meta` retains the original symbol documentation.
* Direct fixed and multi-arity functions acquire `:fn-var`, `:variadic?`,
  `:max-fixed-arity`, `:method-params`, `:arglists` and `:arglists-meta` afterward.
  Direct `fn` definitions in this fixture have present nil `:arglists` and a
  present empty sequence for `:arglists-meta`. Rest parameter vectors omit `&`
  and retain the rest parameter symbol.
* Assigning an existing function to a new variable does not give that declaration
  `:fn-var`. Physical callable storage is insufficient evidence for this field.
* The dynamic numeric declaration has portable tag `any`. An explicitly hinted
  string declaration has tag `string`, even though the macro initializer returns
  the number 42. Portable analysis tags cannot be inferred from backend storage
  types or used as unchecked runtime casts.
* During scalar redefinition, the snapshot retains the old declaration, including
  its documentation and private flag. The provisional catalog entry is already
  replaced. Both have the new declaration after analysis completes.
* Selected declaration records do not have a `:ns` field. Resolution information
  may have a namespace; that is a different schema.
* Nested definitions update the live catalog while the enclosing top-level
  definition keeps its original namespace snapshot. The next top-level form sees
  the completed nested declarations.
* `declare` publishes `:declared true`; replacing that declaration with a direct
  function publishes its analyzed function facts afterward.
* In the pinned ClojureScript observations, duplicate fixed arities emit a primary warning and execute the last body, but
  declaration `:method-params` retains both source parameter lists. Deduplicated
  emitted methods are insufficient evidence for declaration method metadata.
  Suss follows JVM Clojure and rejects duplicate fixed arities during analysis.
* Named self locals have `:fn-var`, `:variadic?`, `:max-fixed-arity` and
  `:method-params` within their bodies. These method parameters are analyzed
  binding records, rather than the symbol vectors in global declarations. The
  fixture preserves exact binding data, positions and present nil parameter tags.

`native_analysis_graph_separates_top_level_namespace_snapshot_from_live_catalog`
executes initial definition, redefinition and nested definition queries in both
Stores after GC, then executes the resulting runtime values. It failed against
the old transport and passed after the repair. Existing staged syntax queries now
read `:suss/catalog`. Additional executing queries check shared snapshot identity
through initializer AST and function declaration environments.

Still unobserved here: complete return/union inference, namespace reload policy
and analyzer options. Observe those boundaries
before extending portable behavior. Next preserve staged source function facts
before compiler wrappers and build portable declaration metadata/inference with
native executing comparisons using the reviewed corpus. Actual source implicit
`&env` invocation remains unfinished.
