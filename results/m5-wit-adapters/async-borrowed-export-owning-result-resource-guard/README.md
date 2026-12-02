# Incoming borrowed views cannot become owning results

Actual PASS: 74.101 seconds, 9,296 unchanged inputs/HEAD eea0c976, compiler
379cf2c; one pass and 60 other tests filtered. Original and observed components
execute two safe controls and four illegal-return cases. The safe path returns
a newly created, distinct owner with the same wide u64 value; the caller owns
and explicitly disposes both resources, with four total physical drops and zero
callee canonical destructor calls.

Direct own<counter> and nested result<own<counter>,string> paths attempt to return
the incoming borrowed view. Each case keeps an unrelated incoming borrowed call
actually Pending on a Source completion, with a real post-Pending GC. The return
is rejected. The entire failed Store is consumed before native-only error/trace
inspection. All eight caller backings retire through Store teardown, with no
callee canonical owner destructor and no native async I/O.

Wasmtime reports an uncaught component exception without exposing the Source
payload. The harness parses the actual resource.adapter.check export from the
compiled core and checks that the first native backtrace frame has that exact
function index and module export. The offline verifier independently reconstructs
the index (54) from both retained components and checks all four error frames.
This identifies the resource ownership guard rather than accepting any ABI error.
Two actual artifacts and one exact instrumentation prefix are retained.

The preceding command fails only an overstrict textual payload expectation after
its safe control and actual direct-return refusal. It remains separate evidence;
it does not certify the subsequent observed or nested cases. No production
source changes separate the commands. These fixed controls do not establish
10,000-scope defaults, full workspace or issue acceptance. Run python3
verify-own-result.py to check the raw outcomes, source/artifact hashes and guard.
