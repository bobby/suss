# Initial error-context AOT diagnostic expectation failure

The actual command exits 101 in 136.517 seconds at `99dd1307`, compiler a46ca886,
with all 4,396 captured inputs and HEAD unchanged. Rust compilation succeeds and
one public file-AOT profile executes: direct root synchronous error-context input
and result, with a verified upstream type graph, complete mappings and no external
interface/callable imports. The compiler refuses with `Portable AOT error-context
boundary adapters remain unimplemented; supported scalar types are bool, integers
and floats`. The test wrongly expected `ErrorContext`, so its diagnostic assertion
fails before the other 41 profiles. Libtest reports zero passes, one failure,
zero filtered/ignored, zero artifacts and zero program runtime cases.

The exact failed command, log, 240 executed source snapshots and attempted
Source/WIT bytes are archived before correcting the test expectation. This is one
actual adapter refusal plus a fixture diagnostic error, not a completed 42-profile
baseline. No production changes accompany the test correction. Byte verification
alone does not establish functional acceptance or execute an artifact.
