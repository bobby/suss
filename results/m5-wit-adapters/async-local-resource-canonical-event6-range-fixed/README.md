# Canonical cancellation/ACK of real Source-defined caller owners

Actual HEAD170c plus captured new fixtures, unchanged compilera46ca886.
One test passes, seven filtered, exit0 in51.390seconds with4883unchanged inputs/HEAD;
actual harness runtime40.43seconds. Sixteen fixed cases cover original/observed,
same/distinct exports and four modes: body cancellation, newly awaited cleanup,
already-entered cleanup and a genuinely Ready/unclaimed ordinary import result.

Real canonical subtask.cancel/event6/status4 precedes target-scope expiration.
The caller checks target saved views expired and sibling views live, reads both
actual owning handles, then canonically destroys its target before Native ACK.
Source cleanup and target I/O drain; the sibling remains Pending through ACK.
All32caller canonical Source destructors,44Native I/O operations,32explicit
post-Pending collections and16returns pass, with Source map identity and pool,
journal,result/private-driver bounds checked. Four cases witness Source Ready
status for an unclaimed ordinary result; this is not an owning-result claim.

`python3 verify-canonical.py` verifies164frozen sources, five artifacts, one exact
Source prefix, the Source/WIT hashes, all sixteen protocol cases, two exact Source
compositions and both caller core modules/all non-component template sections.
Actual template WAT/Wasm are retained. The2226byte template's earlier pure encoding
is separate; its placeholder alone is not a validated or executing component.

The first attempt stops at a Rust Range<u64> byte-slice indexing error before AOT
or runtime and remains separately retained. A test-only usize conversion repairs
that composer. No production change is needed. These fixed native cases establish
no SDK/genuine stress/owning-Ready/input/Native-VM/full-workspace/issue/review gate;
bounded observations do not measure heaps/RSS.
