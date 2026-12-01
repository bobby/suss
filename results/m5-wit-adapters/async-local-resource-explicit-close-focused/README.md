# Explicit Source destruction of transferred local owners

Actual HEAD6fdad91f plus captured fixture/registration edits,unchanged compilera46.
One test passes,ten filtered,exit0 in57.866seconds with5774unchangedinputs/HEAD;
actual harness runtime40.06seconds. Both original/observed variants execute16pairs:
32pairs,64explicit Source close/destructor calls,64Native I/O operations,64wait-entry
and64actual post-Pending collections,32returns. Normal/typed/caught outcomes vary
independently of first completion order (12normal,10typed,10caught across variants).

Both local owners are transferred into Source. Its actual map survives Pending I/O
and GC; finally closes the owner exactly once. The first real Source destructor
executes while the other owning call remains Pending. Saved aliases are closed
before Native probe and never revive. The Rust caller does not reuse or dispose
its handed-off handles, so caller-triggered destructor count is zero. Source
explicit destruction stays distinct from returned-owner canonical destruction.

`python3 verify-dispose.py` verifies167frozen sources,two artifacts/one exact prefix,
complete Source/WIT hashes,actual upstream own/context/mapping checks and both scope
summaries. Pool/journal/result/private-driver bounds are checked per pair; these
observations do not measure whole heaps/RSS. No production change is needed.

This explicit16scope capture is not genuine defaults or cancellation/Ready-owning/
SDK/input/Native-VM/full-workspace/issue/review acceptance. Those controls retain
separate source-qualified evidence.
