# Canonical owned cancellation and affected suites

All **73 tests across eight complete targets pass in 779.292 seconds**. All
4,315 captured inputs, HEAD and prerequisites remain unchanged. Actual compiler
source digest: `278405294be8dbb1ba2c7d5616f433971d7b7ead905f47d8e9c2fedd7e82807d`.
The target totals are six ordinary cancellation, six owned-resource, three
journal, fourteen portable execution, seven future, four retiring invocation,
five invocation-scope and twenty-eight scheduler tests. Native normal and
source-child cancellation controls use explicit 16-scope overrides; cleanup and
receipt controls use their 16-scope defaults. This is not a full workspace run.

The actual canonical caller matrix executes twelve cases: same/different export,
original/observed Suss component, and cancellation during the body, cleanup
started by cancellation, or cleanup already awaiting an owned result. A pure
guest status probe proves the unclaimed result Ready. The caller invokes actual
canonical subtask cancellation, then adds one native ordering observation before
waiting for ACK. Generated Suss core modules are unchanged by the caller, and the
exact executing Suss bytes remain nested in the composed artifact. This derived
caller is not byte-identical to the older caller: its extra ordering observation
is explicit in the adjacent WAT. The WAT/binary parser proof reproduces the
checked binary exactly using the recorded development-only parser.

All twelve cases retire the target before ACK, finish awaited cleanup with an
actual native resource read and destructor, and retain the unrelated pending
sibling. They assert 56 backing/I/O drops and 32 canonical destructor attempts
in total. Actual allocations, journal roots, both driver roots and live leases
return to baseline. Reusable lease capacity is at most three; native resource
table capacity is at most four. Twenty-two actual owned/core artifacts and eight
source observer prefixes are retained. The composed observed caller is NOT an
append-only prefix of its original; its exact nested source is checked instead.
Ordinary cancellation controls print artifact hashes, but their separate artifact
environment was not set, so their bytes are not among these twenty-two files.

The earlier ACK leak and already-awaited cleanup failures are retained in their
own run directories. Before Rust-only trace inspection, each failed Store is
consumed, including pending sibling backing; no guest diagnostic or replay runs.
The later history-only remote restack preserves the entire base tree, index,
tracked working patch and every untracked file, as recorded separately.
