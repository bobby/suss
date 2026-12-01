# Standalone owned-export native and VM faults

One selected test passes in 177.503s with 4503
unchanged inputs, HEAD and prerequisites. Five other tests are filtered.
Production compiler remains 84162ddc; exact uncommitted executed test/helper
sources at base a9476761 are retained and checked against the receipt.

Native read and destructor errors plus real VM traps after result allocation,
complete write/before move commitment, and move commitment execute EACH original
and instrumented variant. All ten failed Stores are consumed before Rust-only
trace inspection, releasing all twenty target/sibling backings. The sibling has
read once and remains Pending before its second source read. A source catch would
invoke an actual constructor; no recovery constructor executes. Destructor faults
record one attempt without replay; no guest diagnostics, GC or recovery run after
the unexpected error. There are zero async imports and no native I/O operations.

All fifteen actual artifacts and raw commands/receipts/logs are retained.
Independent section/body byte comparisons verify three patches each insert only
one00 byte into one existing body, preserving all original bytes and other
sections. The executing helper identifies call boundaries and Wasmtime confirms
an actual unreachable trap. Each observer extends its respective injected or
unmodified base; injected bases are not production prefixes. Failure traces do
not imply healthy root counters. Complete targets/workspace and independent
promotion review remain separate.
