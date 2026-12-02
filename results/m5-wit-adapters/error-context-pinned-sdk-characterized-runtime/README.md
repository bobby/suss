# Pinned SDK error-context limitation characterization

The actual characterization command exits 0 in 2.462 seconds at 6a6db3ad with all
6,610 inputs and HEAD unchanged: one characterization test passes, one public-AOT
regression is filtered. It checks the same actual SDK component bytes and all
five fresh-Store modes as the preceding failed runtime command.

Only retained incoming copies (mode 0) and asynchronous construction (mode 2)
succeed, with sixteen varied scopes each. Synchronous construction (1), synchronous
relay (3) and asynchronous relay (4) still fail at scope zero with `unknown handle
index 1`. The passing characterization test requires exactly these pinned negative
outcomes, consumes each failed Store before Native-only diagnostics, and rejects
unexpected failures or an unexpected pass. It does not turn these unsupported
routes into interoperability success. No guest diagnostic, cleanup, GC, recovery
or replay follows a failed Store; later modes use fresh Stores.

The strict verifier checks exact mixed outcomes, thirteen SDK source hashes, both
exact nested component bytes and the 431,647-byte composition. The original actual
runtime failure is retained unchanged in `error-context-sdk-implements-enabled-runtime/`.
Source construction/codecs, global context identity/refcounts/destructors, varied
stress and issue acceptance remain unassessed. There are zero Suss runtime cases.
