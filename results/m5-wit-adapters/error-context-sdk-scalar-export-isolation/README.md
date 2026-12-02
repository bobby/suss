# Isolated pinned SDK scalar-return generator failure

The actual locked Cargo command exits 101 in 0.050 seconds at 6a6db3ad with
all 5,257 inputs and HEAD unchanged. The independent workspace has exactly one
export: synchronous `make: func() -> error-context`. wit-bindgen 0.61.1's proc
macro panics with `assertion failed: sig.retptr`; missing generated Guest/export
errors follow. Zero component artifacts, compositions or runtime cases execute.
All 261 selected source snapshots are retained before any later fixture edits.

This isolates the direct scalar synchronous export signature. Pinned primary
source marks ErrorContext as needing post-return but the post-return generator
asserts an indirect result pointer; that explains the observed panic. Other
signatures, including structured and asynchronous results, require actual builds
and fresh-Store execution. This is an SDK limitation, not Suss support evidence.
