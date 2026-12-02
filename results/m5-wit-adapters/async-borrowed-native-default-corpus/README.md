# Complete native imported-borrow default corpus

The actual command passes in 5,766.345 seconds (about 96 minutes) with 5,420
unchanged inputs and HEAD b85066e0 at production compiler d3750145. All 12 selected
native borrowed-module tests pass; 35 unrelated/already separately checked Rust
tests are filtered. No scope override is set. Twenty-two stress configurations
each execute 10,000 scopes: 220,000 total, with 580,000 physical backing disposals
and 320,000 native I/O disposals. Basic methods, overlapping loans in both orders,
scoped/later-argument guards, freestanding/static nested calls through named and
canonical providers, nominal/expired views with both allocator variants, Ready
owning results with claim/Source-child cancellation, and Source cancellation with
an unrelated Pending loan all execute original/observed variants.

The fixed matrices retain separate counts: both argument variants total 192 valid
native calls, 576 physical disposals and 192 I/O disposals; twelve real canonical
event6/ACK cases add 24 physical disposals/32 I/O disposals. Four healthy fault
controls add 10 physical disposals/2 I/O disposals; ten actual failed Stores add
40 physical disposals/20 I/O disposals. Each failed Store is consumed before
native-only traces; failed-Store teardown is not a healthy root/allocation reading.
These counts are not invented 10,000-scope fault/canonical-control claims.

All 55 actual artifacts and 22 exact production observer prefixes are retained.
Standalone verification reconstructs twelve allocator-instrumented core modules,
three single-instruction VM patches, and two exact Source/canonical-caller
compositions. Paired rejected/valid calls have equal actual canonical/frame
allocation entries. Ready producer rows include the Pending sibling: two before
target control, one after target retirement, zero at completion. All 10,000
observed readiness/retirement rows match claim/cancel parity. Healthy final state
and reusable bounds remain asserted by the actual tests. Whole guest heap/RSS is
not bounded by these observations.

The summary verifier initially predicted 420,000 stress I/O disposals due to an
arithmetic error. The retained per-profile summaries sum to 320,000. Its corrected
sum and added individual per-profile disposal checks pass; no runtime result,
source input or acceptance criterion was changed. An earlier prepared retirement
row pattern was also corrected to the actual emitted target-retired label.

Exact relevant sources, raw command/log/input receipts and every reported artifact
are archived before edits. Generated Rust defaults retain their own actual
passing captures. This proof certifies the selected native corpus at b85066e0;
it does not certify a child compiler, full workspace CI or independent review.
The evidence is published with the next substantive child change to preserve the
parent's review head and final-head CI identity.
