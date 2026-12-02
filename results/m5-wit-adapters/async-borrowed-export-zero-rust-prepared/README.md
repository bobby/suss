# Independent Rust recursive borrows with no Source async imports

Actual PASS in 76.302 seconds with 8,994 unchanged inputs/HEAD6cb4a186 at compiler
379cf2c: one pass, 59 other tests filtered. Original/observed same/different-export
variants each execute 16 overlapping pairs: 64 total. Both calls genuinely park
on Source completions. All 128 caller-owned Rust backings/128 Source completions
retire; native async I/O and callback-entry GC are zero. Native wait is a hard
error, and the selected Source world verifies all five imports are synchronous.

The caller independently creates real CounterState allocations and recursively
borrows them through record/list/option/result/tuple packets. Provider methods
supply actual guest id/value/address; the caller and Source compare exact wide
5/7 cycles and Unicode/NUL data. At least 608 saved leaves are checked live before
first release, and each is actually expired before healthy native access after
its own scope. Typed/caught Source errors and Source assoc/conj reports are
independently decoded. Caller target disposal leaves the other completion/view
Pending and usable. No callee owner destructor is invoked for a caller view.

The caller measures both gates queued before signalling either. Source queued
also requires actual Pending status and unfinished state. Signal resolves true
once, confirms no inline continuation and false duplicate/second settlement;
the result observes that first outcome. Finished gates disappear. Caller target
resources remain readable until explicit disposal, while the sibling remains
queued and independently readable until its later signal/return/disposal.

There are 128 actual post-Pending gate collections (both calls Pending first,
then only sibling Pending after caller target disposal) plus 64 return collections.
No callback-entry collection is misrepresented as that evidence. Every observed
private driver and boundary counter returns to its bound. Six actual artifacts,
one exact Source prefix, nine locked SDK hashes and two exact provider/Source/
consumer compositions independently verify. The Source component is instantiated
with only its synchronous provider instance; it has no external wake import.

The SDK's initial duplicate Rust type imports fail compilation in 0.391 seconds,
producing no components or runtime acceptance. Root world use declarations already
generate those aliases. The corrected SDK build/validated componentization passes
separately in 0.557 seconds. A failed preparation script then caused an empty
0.105-second test selection: zero tests, 59 filtered, explicitly a NONRESULT.
The current actual test exists and runs; no encoding/empty-selection result is
counted as runtime success. Existing scalar/member SDK fixtures remain unchanged.

These explicit focused counts are separate from genuine 10,000 defaults, owning-
result refusal, broader SDK cancellation/failure profiles and complete workspace/
issue/review acceptance. Production remains unchanged. Run python3 verify-rust.py
for raw outcomes, source/SDK/artifact hashes, exact prefixes and compositions.
