# Independent Rust resource guest

This original MIT OR Apache-2.0 fixture defines canonical resource state in a
separate Rust guest. `wit-bindgen` 0.61.1 generates its resource bindings from
`api.wit`; the isolated Cargo lock retains the exact dependency graph. Upstream
generator/tool licenses are retained in `licenses/`.

Construction assigns an independent identity. Guest counters record calls,
construction, destruction, live resources and destructor order. Statistics reads
do not increment the call counter. `app.sus` forwards typed operations through
compiled Suss; Rust supplies the resource implementation rather than a source
equality or printing oracle.

Run the checked-artifact corpus with normal Cargo:

```sh
cargo +stable test -p suss-compile --locked --test wit_interop_rust_resources -- --test-threads=2
```

Rebuild and execute both the data and resource guests from their locked sources:

```sh
RUSTUP_TOOLCHAIN=stable scripts/test-wit-interop.sh
```

The resource corpus executes the original component and an exact-prefix copy
with a read-only canonical allocator observer. Each executes 10,000 mixed
normal/exceptional scopes. Guest resource counters and Suss canonical live
blocks/bytes must return to zero; every scope's destructor order is checked.
Owned allocations retained by a live resource are distinct from canonical
transfer buffers. Committed linear-memory capacity need not shrink.

A final deliberate Rust `unreachable` must escape a Suss language `catch` as a
canonical trap. That control consumes and retires its Store; it does not claim
language cleanup or recovery across canonical traps.

`SUSS_WIT_RUST_RESOURCE_COMPONENT` selects a freshly built guest for the same
normal Cargo test. `SUSS_WIT_RESOURCE_ARTIFACT_DIR` optionally retains the actual
compiled Suss and composed components for each original/observed execution.
Their hashes are also printed in the raw test log. The standard test verifies
checked source/artifact hashes and never silently skips a missing fixture.

The fixture is a development oracle, not shipped application code. Its scope is
synchronous resource interoperability. General async cancellation, future/stream
values and Suss-defined exported resources require their own adapters and tests.
