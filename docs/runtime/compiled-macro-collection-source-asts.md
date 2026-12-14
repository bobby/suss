# Collection source AST evidence

Issue #14 requires genuine portable source analysis for compiled macros. The
analyzer now retains original analyzed collection children before constructor
and factory lowering. Native compiled macro projections match all fourteen
selected reference cases in both caller phases after GC, with the two explicit
correspondences below. Metadata expressions, `do`, global `set!` and source calls
retain their analyzed child records. Full issue and milestone acceptance remain
open; this evidence does not establish complete AST schemas or inference.

## Reference observations

The checker tests pass all nine checks. They reject replayed/missing effects,
Boolean masquerading as the effect count, missing edges, wrong cardinality, lost
cases, inconsistent absent fields, altered constant data, reordered unordered
children and malformed schemas.
The checked corpus remains raw reference evidence, including its edge ordering.

| Source node | Observed operation | Declared children | Observed tag |
| --- | --- | --- | --- |
| Vector, including empty and 33 items | `:vector` | `[:items]` | `cljs.core/IVector` |
| Map, including empty and nine pairs | `:map` | `[:keys :vals]` | `cljs.core/IMap` |
| Set, including empty and nine entries | `:set` | `[:items]` | `cljs.core/ISet` |
| Vector with meaningful metadata | `:with-meta` | `[:meta :expr]` | Absent on the wrapper |

Empty collections retain present empty child vectors. Constructor and factory
thresholds do not change the source operations. Nested, local-reference and quoted
children retain their own analyzed nodes. Metadata wraps a separate metadata map
and original collection node; a lowered `with-meta` call alone is insufficient to
prove this source structure. Quoted collections remain literal data under the
separate quote/const contract.

## Explicit portability boundaries

The pinned reader/analyzer enumerates unordered literals through hash iteration.
For the three-entry set the reference child order is `1, :key, false`; for the
nine-entry set it is `0, 7, 1, 4, 6, 3, 2, 5, 8`. Suss's approved contract preserves
textual evaluation order. Native comparison must document that correspondence
and test actual once-only effects; sorting effectful edges to hide a difference
would not establish conformance.

The effectful vector includes a `do`/`set!` initializer whose pinned arithmetic
expansion contains a JavaScript-specific `:js` node. The raw corpus keeps that
node, its expanded form and both argument records. Suss instead exposes the
genuine analyzed `(+ effects 1)` source invocation as `:invoke`, with `[:fn :args]`
children and a numeric result tag. The native test makes this one bounded
replacement in a copy of the expected projection, retaining both complete
argument records. Its callee is the resolved `+` var; the intrinsic has no source
declaration tag, so the selected callee tag is absent. This is an explicit
portable adaptation, not an exact JS AST compatibility claim. No JS syntax is
fabricated, no case is omitted, and the executed effect count remains exactly one.
Complete intrinsic declaration metadata remains part of the broader schema work.

## Implementation and verification

`SourceNode` retains analyzed vector/map/set entries, explicit `do` statements
and return value, global assignment target/value, and invocation callee/arguments.
Those records are captured at analysis boundaries, before storage and dispatch
lowering; graph construction never reanalyzes entries. Ordinary and arithmetic
calls retain source callees even when physical lowering uses an intrinsic or
specialized dispatch. Only explicit source `do` forms create `do` source records;
compiler-only bodies do not become source evidence.

Metadata has separate analyzed `:meta` and `:expr` children. The expression retains
the original form, lexical entry snapshot and expression context; the wrapper
has no raw collection/function tag. Metadata maps use a separate fact frame.
The same helper handles functions without requiring a collection record. Quoted
constants continue through their separate data/quote contract. Every new graph
recipe uses the existing charged, bounded graph builder.

The pinned assignment AST has no raw tag and no inferred tag unless the original
form has a hint; its value child remains independently analyzed and tagged. This
repair prevents a lowered assignment result type from becoming source evidence.

## Bounded projection and ordering evidence

The initial native recursive projection exhausted default fuel on33 children,
then on construction of all quoted results. A diagnostic probe confirmed
`OutOfFuel`; temporary logging was removed. The test uses an explicit finite
40-million fuel allowance for both operations. Shipped defaults, depth bounds,
frozen observations and semantic assertions remain unchanged.
