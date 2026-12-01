# Incoming async views with Ready/unclaimed owning results

Actual HEAD `3043e7c1278d0bf60ece96dbc940010bef171ccd` plus the captured new test
and registration edits; compiler `379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497`.
One selected test passes, 61 are filtered, exit 0 in 248.601 seconds including the
parent-worktree build. All 10,343 initial inputs and HEAD remain unchanged.
The harness runtime reports 43.96 seconds. No production compiler change is made.

Original/observed variants each execute an explicit 16 pairs (32 total), with 64
Native owning operations and 128 actual physical Box destructor calls. Callees
canonically dispose only 64 owned donor results; callers explicitly dispose the
64 distinct borrowed receiver backings after incoming-scope retirement. Source
claim and child cancellation alternate (16 of each across the two variants).

The nested owning import genuinely becomes Ready while unclaimed and its parent
waits on an independent Source completion. Both incoming views remain live at
that point. Target claim/cancellation retires only its donor and incoming scope;
its caller backing remains physically unchanged until caller disposal. A sibling
keeps its incoming view and Pending I/O throughout target retirement/disposal.
Expired views and late claims reject before Native read. Actual id/value/address
triples, no-inline/duplicate controls, Ready status and bounded ownership/result/
journal/private driver observations are asserted. Explicit GC counts distinguish
64 post-Pending gates and 32 returns; they do not measure whole heaps/RSS.

`verify-ready-owned.py` checks the frozen inputs, exact Source/WIT hashes and
selected upstream kinds/mappings, two artifacts and one exact observer prefix,
every explicit scope summary and the observed Ready/retired lease rows. Run it
here with `python3 verify-ready-owned.py`.

This focused override does not establish genuine defaults, canonical event6/ACK,
independent SDK coverage, complete workspace/issue acceptance or promotion/review.
The existing incoming event6 fixture returns an ordinary u64; the inherited
owning-result fixture uses a Source-owned receiver. Their distinct evidence does
not replace execution of this incoming-view/Ready-owning-result combination.
