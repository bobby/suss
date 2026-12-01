# Borrowed canonical caller template encoding

The existing pinned development encoder exits0 in0.001137s with4722unchanged inputs/HEAD. Output has1864bytes, SHA256bc34714152fc2fe5f1da24921301aadc8dcda51660ffb72e42a60f09a4a6b380. Exact input WAT, encoder wrapper, tool/library hashes, compressed output and raw receipt/log are retained. Both tool and parser-library hashes match the preceding retained static-caller manifest and remain unchanged. Output was written outside the frozen worktree, then archived before source edits.

This is WAT encoding only: no test, component validation, Store, native call, cancellation or ACK executes. The existing encoder is used, not rebuilt. Component validation and actual runtime belong to the subsequent Rust regression.
