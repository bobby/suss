# Canonical cancellation with an actually Ready, unclaimed borrowed import

Actual PASS76.549seconds/7,492unchanged inputs/HEAD99ae793a
at unchanged compiler379cf2c;1pass56filtered. The original/observed native caller
variants each execute8fixed cases:two export selections × four cancellation modes
(body,new awaited cleanup,already-Pending cleanup,Ready/unclaimed import).
Thirty-two caller backings/44native I/O retire with32Pending/16return GC checks.
All modes keep an unrelated sibling Pending through target retirement/disposal.

Mode3actually resolves the nested borrowed native import, then requires the
shipped Source future status to be Ready1 BEFORE real canonical cancellation.
The enclosing export is still parked on an independent Source completion and
has not awaited that import. The Source status probe also reads its saved incoming
view, proving the view is still live at actual Ready/unclaimed observation. The
native cancellation witness independently requires the native import returned and
its I/O retired with both caller-owned boxes alive. Cancellation enters actual
awaited cleanup301;the incoming target view stays live across that Pending gate
and GC. Cleanup and target loans drain before canceled-subtask status4and caller
disposal/ACK. The saved target then rejects before native entry while its sibling
remains readable and Pending. Four actual Ready/unclaimed cases execute; native
return alone is not used as the Source-Ready oracle.

The caller owns both resources and explicitly drops the target AFTER status4and
an actual native witness requiring both boxes live/zero callee disposal. It drops
the sibling only after its exact result. Canonical/journal/result state and both
private Source drivers retire. New caller cores and every non-component section
are byte-identical to the NEW2,105-byte template, with exact generated Source
embedded once per composition;the older owner-backed caller modules intentionally
differ. Five artifacts/one prefix/two exact compositions, frozen initial sources,
parser encoding provenance and standalone verification are retained.

The preceding Ready attempt FAILS57.054seconds after the fixture wrongly indexed
suss.async/completion as a pair. It actually returns a future directly. The wrong
fixture enters cleanup before canonical cancellation is requested, then exhausts
fuel waiting for readiness. The whole failed Store is consumed before native-only
tracing. Its three emitted artifacts do not establish Ready acceptance and later
variants are unreached. Only the corrected Source expression changes;production
code and caller template remain unchanged. The earlier complete12case control
has its own source qualification;none of these commands is default stress,
native/VM fault acceptance, wider independent Rust, complete workspace or review.
Run python3 verify-event6.py for actual raw counts, Source-Ready gating, ownership
ordering, exact original new caller cores and Source embeddings.
