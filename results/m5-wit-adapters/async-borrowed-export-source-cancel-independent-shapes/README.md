# Incoming views through Source child cancellation and cleanup

The actual refined test passes in68.388seconds with6,914unchanged inputs/HEAD3697e657
at compiler379cf2c;one pass,55filtered. Each original/observed native variant
executes16scopes, independently varying first target, synchronous/awaited cleanup
and same/distinct exports. All eight shapes run twice per variant. The preceding
68.546-second run passes too but correlates cleanup mode and export selection;
it remains separately qualified and does not establish this independent matrix.

A real caller owns two native Counter boxes. Both incoming borrowed views cross
real Pending nested I/O and GC. Source cancels an entered child, with no inline
cleanup and false duplicate cancellation. The target body is NEVER released by
the native host. Half the children enter actual cleanup and await another borrowed
native import, retaining the same physical type/id/address and exact wide value.
Both incoming views remain live during awaited cleanup. Target returns canceled
only after cleanup finishes; all nested target loans retire before canonical
return, leaving exactly the unrelated sibling loan. The saved target view then
actually expires before native access. Its caller disposes its physical box while
the sibling stays Pending and its view stays usable. The sibling later returns
its unchanged value, expires before native access, and its caller disposes it.
Callee canonical owner destructors remain zero throughout. Both private drivers
and canonical/journal/result observations return to asserted bounds.

Totals64caller physical disposals,80native I/O retirements,16awaited cleanups,
48checked Pending and32return collections. Production code is unchanged; the
existing incoming-scope and nested-loan machinery handles this profile. Two actual
components, one exact observer prefix, frozen executing sources and complete raw
command/log receipts independently verify. Scope overrides are explicitly16;
this is not10,000default stress, external event6/ACK, Ready/unclaimed variants,
native/VM faults, generated Rust or complete workspace/issue/review acceptance.
