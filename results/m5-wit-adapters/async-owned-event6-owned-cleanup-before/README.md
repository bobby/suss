# Actual event6 interrupts already-awaited owned cleanup

This command fails in 27.148 seconds with all 4,309 inputs, HEAD and prerequisites
unchanged, at compiler source `a94a9ecf`. Original same-export body and
cancellation-created cleanup cases pass. The already-awaited cleanup case fails:
ACK occurs without reading or returning cleanup operation 301; its backing and
operation abort, while only the body owner receives a canonical destructor.
Distinct-export and observed cases are unreached.

A pure guest probe establishes Ready. The caller invokes actual canonical
subtask.cancel and records its post-call ordering observation; the cleanup was
already entered and natively pending. The failed Store is consumed before
Rust-only trace inspection, including sibling backing. No guest diagnostic or
replay runs. Two actual source/composed artifacts are retained with exact nested
source assertions. The caller adds one ordering observation to the older
protocol; no production Suss core module is patched.
