# Minimal pinned scalar error-context SDK probe

The original Rust probe exports exactly one synchronous zero-argument function
returning builtin error-context. It isolates SDK generation from Suss and all
other interface members. The lock retains every registry entry from the adjacent
wit-error-context-controls fixture, using only this local package. Exact upstream
license bytes/provenance remain in that adjacent fixture. Actual locked Cargo
commands and outcomes are retained in separate captures. No passing SDK build or
runtime is inferred from this source preparation.
