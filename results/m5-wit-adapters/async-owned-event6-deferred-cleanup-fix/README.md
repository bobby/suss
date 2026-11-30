# Protect already-awaited owned cleanup

The focused canonical test passes all twelve body/cleanup cases in 189.469
seconds, with all 4,312 captured inputs, HEAD and prerequisites unchanged.
Compiler source digest: `1e95f3e4a141206036cb050557973874cbfc1aadbc0ea7519c4b33edb9b667e6`.
Five other tests in this target are filtered here. The later complete affected
run separately executes the final formatted source.

Cases cover same/different exports, original/observed Suss, and body,
cancellation-created cleanup, or already-awaited cleanup. Physical native reads,
canonical destructors before ACK, pending sibling isolation and actual memory,
journal, driver and lease retirement are checked. Four actual source/composed
artifacts and one source observer prefix are retained. The observed composed
caller is NOT a prefix; exact nested Suss bytes are asserted. The derived caller
adds a native ordering observation after actual subtask.cancel. It does not
simulate cancellation or modify production Suss modules.
