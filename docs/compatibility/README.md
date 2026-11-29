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

Explicit generic WASI mixed bindings pass at `2bb49330` in50.246s, with all
3,621sparse-checkout inputs/HEAD/prerequisites unchanged (one focus, eight others
filtered). The full selected monotonic-clock and random interfaces come from the
unmodified vendored WASI0.3.1 snapshot, checked against its lock hashes. All four
synchronous/two asynchronous members and duration/mark aliases remain present;
canonical/version/use identities and exact outer/member surfaces pass without
hidden imports or interface pruning. Native virtual-clock waits genuinely
suspend in both orders; randomness uses getrandom and native captured values
round-trip with source vector operations. Sync initialization, async startup
denial before provider effects, live GC and zero observed retirement counters
pass with128bounded journal slots. Two actual artifacts/one prefix are retained
in `mixed-imports-wasi-counter-capture-fixed/`. The preceding RustE0382 fixture
compile failure remains compile-only evidence, not an unsupported/runtime result.
This does not establish full WASI product support or remaining mixed indirect,
authority/allocator, cancellation-race/fault, affected and full workspace gates.
