# Initial generated Rust runtime harness: compilation failure

The command exits 101 in 2.254 seconds with 5,045 unchanged inputs/HEAD. The new
harness uses the wrong wasmparser ComponentExternName field when discovering
private driver observation exports. No test, Source AOT, component composition
or runtime case executes. Exact attempted source and raw receipt/log remain
retained before changing field access from .0 to .name. This is a harness compile
failure, not a runtime result or an unsupported interop profile.
