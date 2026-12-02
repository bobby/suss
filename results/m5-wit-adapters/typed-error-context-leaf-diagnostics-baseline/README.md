# Error-context public file-AOT refusal baseline

The actual command exits 101 in 0.651 seconds at `99dd1307`, compiler
`a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446`,
with all 4,644 inputs and HEAD unchanged. Rust compilation and upstream WIT
resolution succeed. The single regression executes all **42 public file-AOT
profiles** before its final assertion fails: direct/root, selected named and
canonical versioned interfaces; direct values, aliases, records, tuples, nested
lists/options and results; synchronous and asynchronous exports.

Every case verifies the actual builtin ErrorContext leaf through the upstream
type graph, exact selected path, actual function kind, complete mapping and absence
of external interface/callable imports before invoking public file AOT. All 42
calls refuse at an explicit error-context adapter gate or ErrorContext leaf.
Libtest reports zero passes, one failure, zero ignored/filtered. There are **zero
validated artifacts and zero program runtime cases**. No production code changes
precede this capture.

The preceding 136.517-second attempt successfully compiled Rust and reached one
actual root synchronous refusal, but its test expected a differently spelled
diagnostic and stopped there. It is retained separately under
`typed-error-context-public-aot-before-support/`; its other 41 profiles remain
unreached. Only the explicit test diagnostic expectation changes for this run.

`verify-baseline.py` checks the exact raw receipt/log, 240 retained source
snapshots, both accepted explicit leaf-refusal routes and all 42 distinct resolved
profiles. It independently reconstructs all 84 actual Source/WIT files and checks
the executing test's graph/kind/mapping guards. Its result is a verified failing
baseline, not support: no construction/debug/drop API, Source-produced values,
independent incoming runtime, lifetime/refcount/identity, SDK interoperability,
stress corpus or workspace acceptance is established.

```sh
python3 results/m5-wit-adapters/typed-error-context-leaf-diagnostics-baseline/verify-baseline.py
```
