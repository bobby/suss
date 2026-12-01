# Local Source state through actual Pending async methods

Actual PASS in 38.108 seconds with 4,979 unchanged inputs/HEAD ee6f4570 plus
recorded runtime test registration/helper inputs, compiler a46ca886. One test
passes with one other test filtered. Original/observed native callers each run
an explicit sixteen-scope override: 32 overlapping pairs, 64 real Source
canonical destructor calls by the caller and 64 native I/O retirements.

Two caller-owned guest resources retain their actual Source backing maps through
real externally released Pending I/O and GC. Source identical? checks the same
state before/after suspension and in finally. Independent native decoding checks
wide values and both completion orders. Every prior saved scope stays expired
after slots reuse. Source close/owned-waiter authority rejects for incoming views.
After the first return its saved view expires before a Native read probe, while
the caller can still read its own backing. ResourceAny.resource_drop_concurrent
executes the REAL guest Source destructor while the sibling remains Pending,
with its exact value readable. Source backing live counts go 2 -> 1 -> 0 and
slots stay at most two. The sibling later returns, expires and is explicitly
disposed once. Callee disposal of caller resources is always zero.

Counts distinguish 64 async-wait callback-entry GC calls, 64 Source-destructor
callback collections, 64 actual post-Pending collections and 32 final collections.
Canonical/journal/result and every observed private driver retire within their
bounds. Two artifacts and one exact instrumentation prefix verify. Source state
identity/destruction is distinct from an imported Rust Box address or whole-heap
measurement. The earlier 23.691-second test fails because a Ready-only host poll
loop never yields to queued guest work: constructors/reads execute, but native
I/O/suspension is unreached. It remains separate failed evidence. The corrected
harness yields through a guest read, with production source unchanged.

Run python3 verify-runtime.py. These explicit focused counts do not establish
genuine defaults, canonical/static/owning/recursive/zero-import local variants,
Source/canonical cancellation, invalid input/Native-VM matrices, independent
Rust, complete workspace, issue completion, review or promotion acceptance.
