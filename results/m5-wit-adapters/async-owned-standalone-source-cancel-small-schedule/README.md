# Standalone source-work cancellation: small-schedule

Actual selected test passes in 76.502s with
4454 unchanged inputs, HEAD and prerequisites. Production
compiler is 84162ddc; test support was uncommitted at base 840f5102 and its exact
executed source is retained and checked against the receipt. Four other tests
are filtered. Body depth 32, awaited cleanup depth 4; each call has
fuel budget 100000000. Logged fuel samples: [13779493, 13775005, 13774265, 13774273, 13779493, 13775005, 13774265, 13774273].

64 cases execute real canonical event6 cancellation after the target body
starts while still Pending, await its finally, and require target canonical
drop before ACK while the sibling remains Pending. The sibling then returns
the same physical owner with exact wide value/address and is explicitly dropped
by the typed caller. Source canonical drops: 64; explicit caller backing
drops: 64. Healthy instrumented variants check zero Suss canonical,
journal, driver and result-lease roots with bounded native slots. No async
imports or provider I/O supply suspension.

All four original/observed x same/different-export rows run sixteen scopes each. The observer extends the exact source bytes; outer compositions preserve exact embedded source and both original caller core modules, and are not source prefixes.

Actual artifacts, raw command/receipt/log and source snapshot are retained.
The empty-callee WAT template is encoding-only; complete compositions are
validated and executed by the test. Counters do not measure entire guest heaps.
Earlier fuel-exhaustion failures remain failed under their recorded budgets;
unexpected errors consume the whole Store before Rust-only trace inspection.
Complete workspace, independent review and remaining issue criteria are separate.
