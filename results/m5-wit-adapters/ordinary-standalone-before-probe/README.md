# Ordinary standalone source-future baseline

Actual public file AOT and Wasmtime execution at frozen635df029/compiler
EFA101b1: the plain scalar control returns73; nested source futures and a
source-created completion intended to be resolved from a synchronous export
both compile/validate but throw uncaught exceptions at runtime. Overall probe
exit1 with two failures,58.454s,4,718 unchanged workspace inputs/HEAD/tools.
All three actual components and exact WIT/source/driver/wrapper inputs are retained.

The independently compiled native driver links explicitly hashed cached compiler
and Wasmtime libraries; its compiled compiler-source function confirms EFA101b1.
The wrapper checks all external script/library inputs unchanged after execution.
Their hashes, native-driver binary hash and actual rustc command are retained;
native driver/rlib bytes are not archived. Build the frozen source/profile before
reproducing the external probe; these input scripts retain the original ignored
probe-directory layout and paths. The maintained Cargo regression is the portable
entry point for later source changes, not a reconstructed execution artifact.

Every failed Store is consumed before Rust-only error formatting; no diagnostic
or recovery guest entry follows a failure. Each case uses a fresh Store. The
manual-completion case does not prove successful suspension or signaling; it
fails before an accepted result. Source futures are function task roots, not
WIT future<T> values. No lifetime/stress/workspace or broader M5 acceptance claim.
