# Canonical local cancellation with Ready owning results

The actual command passes one test (twelve filtered) in 68.835 seconds at
`0b19140c` plus captured test additions, compiler `a46ca886`. All 7,035 initial
inputs and HEAD remain unchanged. Original/observed components each execute
same/distinct exported methods across body/new/entered cleanup and Ready/unclaimed
owning results: sixteen fixed cases, including four owning-Ready cases.

An explicit Source status check followed by a Native witness proves the owning
result is Ready and unclaimed, with all four physical backings live, before the
actual canonical subtask.cancel. Cancellation can dispose that payload while
awaited cleanup remains Pending; the post-cancel observer allows this retirement.
Source map identity and exact borrowed imported id/value/address remain intact.
Payloads and nested loans drain before incoming local scope expiration, real
caller Source destruction and ACK; the sibling remains Pending throughout.

Totals: 32 caller canonical Source destructors, 64 physical imported Box drops,
56 canonical imported destructors, 44 Native I/O operations, 32 explicit post-Pending
GC checks and sixteen return GC checks. Pending Native Box teardown stays distinct
from canonical result disposal and Source local destruction. Canonical/loan/result/
backing state and both private drivers retire within their asserted bounds.

Five artifacts, one exact Source observer prefix and two exact Source/caller
compositions verify. Both original caller core modules and every non-component
section remain unchanged within each composition. Exact Source/WIT/kind/mapping
and WAT/Wasm inputs are retained. Run `python3 verify-canonical-owned.py`.

The initial Rust binding error and subsequent post-cancel observation failure
remain failed commands in separate captures. This fixed matrix does not establish
genuine stress defaults, independent SDK owning transport, invalid-input/allocation/
fault matrices, complete workspace verification, issue completion or promotion
review. No production compiler repair was required.
