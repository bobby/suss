Mapped import initialization now checks public `alter-var-root` as well as
direct/helper assignment. All three focused controls pass at `00a5b849` in
225.178s including rebuild, with all15,694inputs/HEAD/prerequisites unchanged
(13other tests filtered). Direct/helper/public-root writes report the exact
initialization error and preserve native result7/provider1. Original/observed
invocation controls preserve scoped rebinding, persistent assignment, public
root replacement and native restoration after initialization, including GC and
zero retired counters. Five actual blobs/one prefix proof are retained in
`async-interface-public-alter-root-fixed/`. The real public-root regression at
`d0502cce` returned1041/native0 after ordinary host namespace publication; its
failed capture is retained separately. Earlier getter probes stopped at missing
namespace or built-in-field privacy and are explicitly not replacement evidence.
The existing guard is shared by both root-writing paths; normal Var behavior
continues after initialization. Complete-workspace verification is separate from
this focused receipt.

All ordinary mixed-boundary shapes pass at `7dbf4ae5` in59.776s, with all
3,632sparse-checkout inputs/HEAD/prerequisites unchanged (one focus, nine filtered).
Original and exact-prefix observed components each execute24native cases covering
all scalar widths, signed zero/infinity, Unicode/NUL characters/strings, flags,
enums/variants, maps/fixed lists, tuples/records and nested option/result values.
Independent native comparisons check arguments and results around synchronous
prepare/finish and async work; resolver assertions require indirect parameter
and return layouts. Zero-argument/void sync initialization runs once. Each
component checks73sync calls,24async operations/drops,97native collections and24
post-call collections, with genuine pending/immediate results and zero observed
retired allocations/roots/driver state at64bounded slots. Two actual artifacts
and one prefix proof are retained in `mixed-imports-all-shapes-abi-kind-fixed/`.
The preceding RustE0507 fixture compilation failure remains compile-only evidence.
Authority/allocator, cancellation-race/fault, affected and full workspace gates
remain separate from this focused shape corpus.
