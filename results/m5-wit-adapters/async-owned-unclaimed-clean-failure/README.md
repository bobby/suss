# async-owned-unclaimed-clean-failure

Actual exit101 in27.606seconds at HEADda4d2f43 plus the test edits in the exact input receipt. All4180inputs/HEAD/prerequisites unchanged; compiler source664eb675.

The same guest Ready probe and normal source-child cancellation reproduce the resource leak with clean harness failure, exit101. The test releases the trace mutex before its assertion; Rust destructors can retire the Store during unwinding without an abort. Original component executed; observed variant is unreached because the original fails. This is the executing regression baseline before adding task-owned result leases.
