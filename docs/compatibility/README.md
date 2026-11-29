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

Mixed Returned-receipt cancellation passes at `c2665272` in135.437s, with all
3,645inputs/HEAD/prerequisites unchanged (one focus, four filtered). Normal and
raced controls each execute12dynamic Unicode payloads and12source probes. Actual
compiled source cancellation runs before the unchanged production Returned
callback; the returned payload is retired while source stays cancelled. Both
controls verify synchronous cleanup before and after genuinely pending async
cleanup, native routing/results/drops, live GC and zero retired canonical
allocations/operation roots/driver state at128bounded slots. Five actual blobs,
two exact-prefix proofs and unchanged original core-module proof are retained in
`mixed-imports-returned-receipt-order-fixed/`; validated-only predecessors are
qualified separately from executing observed components. The earlier fixture
import-order assertion failure remains retained before any native execution.
Canonical event6, native/VM faults and full authority/affected/workspace gates
remain separate.
