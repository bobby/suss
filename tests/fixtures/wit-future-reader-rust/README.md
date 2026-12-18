# Independent Rust future-reader caller

Original Suss fixture source, MIT OR Apache-2.0, with unmodified pinned wit-bindgen 0.61.1. Equivalent incoming/outgoing future<u64> declarations exercise structural schema aliases. The caller moves a reader through Source echo, checks saved moved aliases reject close, and then receives the exact payload through its original writer. The abandon route verifies Source explicit readable closure returns the unsent exact value to the writer. Repeated stale probes must not duplicate closure or trigger the SDK fallback.

The Source program is compiled separately by the public file-AOT integration test. A locked SDK build and standard componentization establish caller bytes only; actual Source/SDK execution and stress retain separate evidence. The generic suss.resource close/scope machinery manages this opaque owning reader; its private schema and canonical drop callback are a future type, not a canonical resource definition. Source future creation/read/write operations and mandatory writer completion policy remain separate work. Global endpoint counts and physical destruction are not measured here.

Rebuild from the repository root:

```sh
python3 tests/fixtures/wit-future-reader-rust/build.py --compiler-root . --guest-target /tmp/suss-future-reader-guest --output tests/fixtures/wit-future-reader-rust
```
