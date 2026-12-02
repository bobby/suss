# Source-local invalid arguments and actual transfer allocation

The actual command passes one test (fifteen filtered) in 116.879 seconds at
`2d956c1b` plus captured test edits, compiler `a46ca886`. All 8,501 initial inputs
and HEAD remain unchanged. Eighteen invalid cases each pair with an equivalent
valid control in original/observed variants: 72 overlapping pair runs, 144 export
calls, 432 actual Source destructors (144 caller, 288 callee), 216 Native I/O
operations, 144 actual post-Pending GC checks and 72 return GC checks.

A real Suss provider implements both storage and foreign resource contexts with
Source maps. Another Suss component imports that provider; Native hooks observe
Source constructor/destructor identities, context and independently decoded values,
record effects and provide I/O. There is no Rust resource provider or ResourceTable
substituting for actual Source backing. Provider Source checks exact map identity
for incoming owned and borrowed values across suspension/GC.

The cases cover closed/moved/actually expired/context-mismatched handles, invalid
opaque representations and owning transfers, malformed early/late/nested arguments,
and Source argument exceptions/evaluation order. A Native scalar witness independently
checks every rejected case and the actual evaluated-argument sequence (36 rejection
and 36 matched-control witnesses). Both paths execute the same observation call:
every canonical allocator delta is 36 and each target allocates exactly two valid
async frames. Invalid attempts add no transfer allocations or ownership changes.
The initial unwitnessed run retains its separate canonical delta 34; observation
overhead is included equally in both paths of this command.

Consumer and provider call scopes independently expire before Native read probes.
Both retain the unrelated sibling through target return and real caller destruction;
only its Source backing stays live. Canonical memory returns to the measured
Pending-sibling baseline and then zero; all operation/result/driver/backing bounds
retire. Native Source destruction stays distinct from physical Store teardown.

Eight artifacts, two exact Source prefixes, two exact two-component compositions,
two reconstructed public-AOT Source/WIT/kind/mapping profiles and four independently
verified allocator patches are retained. Each patch adds four counter instructions
and one getter while preserving original instructions/functions/other sections.
Run `python3 verify-local-arguments.py` to verify the raw evidence.

The initial Rust counter-closure failure, unmatched observation-overhead failure
and interrupted duplicate are separately qualified and are not passing semantic
results. This is a fixed matrix, not 10,000-scope stress defaults, generated Rust
owning interoperability, complete final-head workspace verification, issue completion
or independent promotion review. No production compiler repair was needed.
