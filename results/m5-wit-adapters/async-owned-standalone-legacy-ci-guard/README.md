# Correct the standalone owned-export diagnostic assertion

Both tests in the complete resource-export target pass in 21.538 seconds, all
4,318 captured inputs, HEAD and prerequisites unchanged, compiler `27840529`.
The negative still requires rejection before the throwing user Macro, now with
the specific standalone-owned-adapter diagnostic. The positive companion
executes synchronous resource members, identity, moves, borrows and lifetimes.

The old expected text fails in the actual complete CI at `2735c355`; that failure
is retained separately and is not changed into a passing CI result by this
focused command. No artifact environment used by this target was set; this run
retains source receipts and execution logs, not additional Wasm bytes. This is
not complete workspace verification.
