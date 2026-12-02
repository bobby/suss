# Independent recursive incoming-borrow resource members

Original MIT OR Apache-2.0 fixtures use pinned wit-bindgen 0.61.1. The provider
owns real CounterState allocations. The independent caller imports the Source
service interface for constructor/read/identity/address/statistics, async receiver
inspect and static gather. This makes exported resource members actual calls,
rather than bypassing Source through a direct provider import. Repeated borrowed
leaves traverse records/lists/options/results/tuples. Exact u64 cycles, Unicode/
NUL, physical guest addresses, typed/Source errors, projected assoc/conj reports,
Pending GC gates and separate caller ownership/expiry have assertions in the
fixture source; acceptance requires actually executing the composed runtime. Building/componentizing alone does not establish runtime
acceptance. The original scalar fixture remains independent and unchanged.

Run build.py with --guest-target and --output to build with the locked SDK and
componentize using the repository's standard pinned tool. Runtime evidence and
native/GC qualification belong to the executing per-run results. Zero selected
async imports, cancellation/fault and default stress require their own controls.
