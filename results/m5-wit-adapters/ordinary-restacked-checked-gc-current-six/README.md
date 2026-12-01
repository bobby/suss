# Restacked ordinary exports with checked GC Results

All six current tests pass in346.071s with4,203 unchanged inputs/HEAD at published
12bc6e77/compilerbcc0979d, restacked on parentf812f276. No failures, ignores or
filters. The compiler source is unchanged from the pre-rebase child; the ordinary
helpers now propagate GC errors rather than discarding Result. Every recorded
native/schema collection operation completes successfully under that checked path.
Earlier captures remain explicitly qualified as GC invocation-only.

Canonical guest signaling returns77; directly returned completion returns4;
plain/nested bodies return73. Native callers execute64 scopes EACH original/
observed with exact wide values, double-settlement/no-inline assertions, checked
return-GC and zero observed wake/driver roots per success. All288 independently
decoded schema calls execute across root, two named aliases and a versioned
canonical interface: ordinary scalar/composite extremes, Unicode, maps/fixed
lists, Source assoc/str/conj, zero/void/indirect/distinct signatures, initialization
and exact public type/callable bags. Schema compositions are unobserved.

Fourteen actual artifacts match their raw log size/SHA-256 identities. The exact
native observer prefix, two exact embedded Source occurrences, unchanged original
caller core modules, full executed implementation/test/helper/WAT snapshots and
raw command/receipt/log remain retained. Completed caller compositions validate
and execute; the empty-callee template alone is encoding-only. No failed Store is
reentered after unexpected errors; error paths consume it before Rust-only trace.
This whole target does not certify ordinary concurrent/manual-cancellation,
independent Rust/10,000-scope, full workspace or independent promotion review.
