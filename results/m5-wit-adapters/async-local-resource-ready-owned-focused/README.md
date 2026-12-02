# Local views with Ready/unclaimed owning results

The actual command passes one test (eleven filtered) in 76.428 seconds at
`0b19140c` plus the recorded test edits, compiler `a46ca886`. All 6,137 initial
inputs and HEAD remain unchanged. Original/observed variants use an explicit
16-pair override: 32 pairs, 64 Native owning operations, 128 physical imported Box
destructors, 64 caller canonical Source destructors, 64 canonical donor-result
destructors and 64 imported-backing canonical destructors from Source cleanup.
Claim and Source child cancellation alternate (sixteen cases each).

Actual Source state identity and imported id/value/address survive Pending I/O,
GC and Ready/unclaimed cleanup. Incoming views stay live through cleanup and
expire before Native access. The caller then destroys its real local owner while
the sibling remains Pending; the Source destructor closes its imported backing.
Late owning-result claims reject before Native reads. Observed Ready/retired rows,
64 post-Pending GC checks, 32 return GC checks, local backing state and all three
private drivers retire within bounds. Two artifacts, one exact observer prefix,
actual upstream implicit-borrow/owning-kind checks and independently reconstructed
Source/WIT digests verify (`python3 verify-ready-owned.py`).

This is focused execution, not 10,000-pair defaults, canonical event6/ACK, SDK owning
transfer, invalid-input/allocation/fault matrices, complete workspace verification,
issue completion or promotion review. Each remaining gate needs its own evidence.
