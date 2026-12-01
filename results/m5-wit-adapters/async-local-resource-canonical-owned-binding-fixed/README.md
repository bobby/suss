# Canonical owning-result fixture: post-cancel observation failure

The actual command exits 101 in 48.890 seconds with 6,675 unchanged initial inputs/HEAD
at 0b19140c plus captured test edits, compiler a46ca886. Rust compiles; public AOT and
one exact Source/caller composition validate. Three original/same-export runtime
cases complete (body/new/entered cleanup); the fourth Ready/unclaimed-owning case
fails in the post-cancel Native witness, before recording the request/ACK.
The entire failed Store is consumed before Native-only trace/error formatting.

The fixture incorrectly requires the owning result still to be unclaimed after
canonical cancellation has already delivered event6. The actual trace shows the
canonical donor destructor has already run. Source state/caller resources are not
counted as canonically destroyed by physical Store teardown. No complete matrix
or observed-variant success is inferred. Three actual artifacts, exact sources,
raw failed command/log and the initial assumption are retained. A separate repair
adds a dedicated Source-Ready/pre-cancel Native witness and permits the payload to
retire during cancellation; production code is unchanged.
