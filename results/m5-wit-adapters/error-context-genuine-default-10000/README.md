# Error-context default lifetime stress

Actual command at `2518e73e12bd0d53087e236909b3a662b28d0be7`, compiler
`432c4028f2ec619dd999954b21b52fa8c09eaaf7ce03f68e579424b887dda669`:
five selected tests pass in 2754.618 seconds, with thirteen other tests filtered.
All 8,414 captured inputs, HEAD and prerequisites stayed unchanged. The command
explicitly removes `SUSS_ERROR_CONTEXT_SCOPES`; `live-process.json` independently
records its absence from the actual executing test process. Each original and
observed variant executes the genuine 10,000-scope default.

The tests independently decode Native identity/close behavior, Source/SDK
retention, all seven synchronous/asynchronous Source composite shapes, the five
supported stock SDK synchronous inputs, and overlapping Pending operations with
GC, cancellation and awaited cleanup. Across original/observed variants they
execute 20,000 Native Pending pairs (80,000 I/O operations), 20,000 Native Source
identity scopes, 40,000 Source/SDK calls, 280,000 Source/Source payload transports
and 100,000 supported independent SDK composite calls. Observed Source/Source
references total 180,000 provider and 360,000 caller references; asserted local
references and temporary canonical buffers retire to zero.

`verify-runtime.py` runs the byte verifier and checks actual successful test
summaries, all progress milestones, eighteen retained artifacts, six exact
observer prefixes, six exact nested compositions and all twenty-seven unchanged
stock SDK source hashes. Both verifiers pass. Twelve actual Source/WIT input
files and 366 executed-source snapshots are retained.

The nine unsupported stock SDK input routes remain explicit earlier failures and
are excluded from interoperability success. Local counts do not measure global
reference counts, physical context destruction or the whole heap. This focused
run does not establish complete workspace verification or issue acceptance.
