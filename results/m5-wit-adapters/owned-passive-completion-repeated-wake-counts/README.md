# Repeated owned passive completions with checked GC and wake retirement

The selected test passes in49.181s with4,762 unchanged inputs/HEAD at635 plus
retained implementation/test changes, compiler6df1b5e9. All256 scopes execute:
64 EACH original/observed x task/direct-root. A synchronous clear/probe proves the
current Source gate exists before native collection and settlement. All256
Pending-GC and256 return-GC operations have their Result checked; a GC error is
propagated and the failed Store would be consumed before Rust-only reporting.
Source double settlement is false and waiting task effects do not run inline.

Every returned resource preserves its original physical Box address and exact
varied nativeu64 value. All256 backings drop once through explicit native caller
disposal; each Store reuses one native resource slot. After every observed scope,
the private wake registry, both driver roots, canonical allocations, import
journal and result-lease counters are zero. The original selected import is only
the type-only storage provider; no async import, provider I/O or hidden host call
supplies suspension. Two actual Source components, their exact observer prefix,
full implementation/test/wake-observer source and raw command/receipt/log remain
retained. Nine other tests are filtered.

This corrects the first helper's unchecked GC Result and extends its four-case
control. The unchanged635/EFA four-case deadline failure remains separate. Existing
canonical cancellation, whole current default ownership target, shared affected
controls, final-head workspace CI and independent re-review retain their own
gates. These64-scope cases do not replace the existing10,000-scope corpora or
certify whole-engine heaps.
