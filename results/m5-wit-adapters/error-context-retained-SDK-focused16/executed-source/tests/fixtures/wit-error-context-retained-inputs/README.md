# SDK context-argument lifetime control

Original Suss fixture code, MIT OR Apache-2.0, copied byte exactly from the pinned composite caller/probe baseline before a development-only generator patch. The original published fixtures remain unchanged. Local wit-bindgen-rust 0.61.1 source is copied from the registry with exact source hashes and upstream licenses. The patch retains error-context argument owners through lowering and the actual canonical call: lexical guards for synchronous imports and Subtask-owned guards for asynchronous imports.

This is a patched SDK control, not unmodified pinned-SDK acceptance. generator-provenance.json and context-argument-retention.patch retain the original source identities and exact changes. Cargo.lock records the local generator patch. build.py performs a locked Rust guest build and standard componentization; successful build, Native input entry, Source interoperability and stress are separate observations. No runtime result is implied by this fixture source.

Rebuild from the Suss repository root using:

```sh
python3 tests/fixtures/wit-error-context-retained-inputs/build.py --compiler-root . --guest-target /tmp/suss-context-retained-guest --output tests/fixtures/wit-error-context-retained-inputs
```

The stock fixtures retain their original unsupported-input controls. Global reference counts and physical context destruction are unassessed by these controls.
