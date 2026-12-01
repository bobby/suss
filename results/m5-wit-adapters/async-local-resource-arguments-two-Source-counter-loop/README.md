# Two-Source local argument matrix: first executing control

The actual command passes one test (fifteen filtered) in 136.367 seconds at
`2d956c1b` plus recorded test edits, compiler `a46ca886`, with 7,945 unchanged initial
inputs/HEAD. Real Suss provider and consumer components execute eighteen invalid
cases, each paired with a matching valid control, in original/observed variants:
72 overlapping pair runs, 144 export calls, 432 real Source destructors (144 caller,
288 callee), 216 Native I/O operations, 144 Pending-GC and 72 return-GC checks.

Both actual Source components are present in each exact composition. Native hooks
observe Source constructor/destructor identities, context and values; there is no
Rust resource provider. Source asserts each rejection and argument order. Every
paired invalid/control command has equal actual canonical allocator deltas and
exactly two target async frame allocations. Closed/moved/expired/context/shape/own
failures leave Source ownership intact, views expire independently before Native
access, and actual target destruction preserves its unrelated Pending sibling.
The initial Rust setup failure remains separately retained.

Eight artifacts, two exact Source observer prefixes, both public AOT Source/WIT/
kind/mapping profiles and raw snapshots are retained. This first command has no
independent per-rejection/order Native scalar trace; that stronger witness is
added in a separately captured follow-up. No complete workspace, stress-default,
issue-completion or independent promotion-review acceptance is inferred.
