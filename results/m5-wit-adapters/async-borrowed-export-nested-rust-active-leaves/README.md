# Independent Rust callers of recursive borrowed methods and statics

Actual PASS in 102.105 seconds with 8,413 unchanged inputs/HEAD7863ffc1 at compiler
379cf2c: one pass, 58 other tests filtered. Both original/observed variants execute
16 overlapping pairs through the implicit receiver method and 16 through the
static member. Total 64 pairs dispose 128 actual Rust caller-owned backings and
128 native I/O futures. These are explicit focused overrides, not defaults.

The independent consumer imports ONLY the Suss-exported service interface for
resource constructors/getters/address/statistics/async methods/statics. It cannot
bypass Suss to the provider. Actual constructor forwarding produces caller owners;
Source aliases move out. Counter.read/identity/address/statistics reenter through
Suss sync exports while async scopes are Pending. The provider checks real guest
CounterState type/id/value/address before and after wait; the caller separately
checks addresses and exact wide values before/after each scope. Unicode/NUL labels
and normal/typed/caught Source errors are independently decoded. Projected records
support actual Source assoc/conj updates, checked as typed Rust Report values.

Packet anchors and repeated record/list/option/result/tuple leaves cover four outer
and four inner shapes. The method additionally receives its implicit borrowed
self. At least 672 saved leaves are checked active BEFORE the first release and
expired after their own scope returns. The consumer reads/disposes the first real
owner while the unrelated sibling stays Pending, then observes its exact result
and disposes its owner. Expired views cannot reach a healthy provider read. Source
checks every view's type/id/value/address through finally and rejects close/owned
waiter authority. Both observed private drivers and all boundary state retire.

Actual GC qualifications are separate: 128 callback-entry collections, 128 post-
Pending gate collections (first with both I/O Pending, second with only sibling
Pending after caller target disposal), plus 64 after return. Runtime assertions
check each category; callback entry alone is not the Pending-GC oracle. The
initial 100.849-second passing command checks Source before/finally and caller
expiry, but lacks the later independent caller's active-leaf probe. It keeps its
own components/source qualification and does not claim that stronger probe.

Pinned wit-bindgen 0.61.1 builds actual provider/consumer components; nine exact
SDK source hashes, dependency locks/licenses and separate build-only receipts
remain retained. Six executing artifacts, one exact Source observer prefix and
two exact provider/Source/consumer compositions independently verify. The original
scalar SDK fixture is unchanged. Production hashes match the prior 379cf2c
compiler; only tests/fixtures/evidence are added. Earlier Rust &&str harness
compilation failure executes no tests/components/runtime and remains separate.

This establishes focused independent recursive/member calls, not zero selected
async imports, default 10,000-scope stress, every nominal/own-result/cancellation/
failure SDK profile or complete workspace/issue/review acceptance. Run python3
verify-rust.py for raw outcomes/counts, every SDK source/artifact hash, exact Source
prefix and both exact three-component compositions.
