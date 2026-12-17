# Typed stream interoperability

Original Suss fixture, MIT OR Apache-2.0. The caller uses unmodified
`wit-bindgen` 0.61.1. The dependency versions and upstream license texts
match the adjacent [future reader](../wit-future-reader-rust/) fixture.
The local crate name is the only lockfile change.

The Rust caller sends a varied vector of exact wide values to the Suss
provider and closes its writer. It reads the response one element at a
time, compares every value, then checks EOF. The return fields identify
the initial value, count and number of Pending send polls.

Build from the repository root with the `wasm32-unknown-unknown` target installed.

```sh
fixture=tests/fixtures/wit-stream-exchange
cargo build --locked --manifest-path "$fixture/Cargo.toml" --target wasm32-unknown-unknown --target-dir target/wit-stream-exchange
cp target/wit-stream-exchange/wasm32-unknown-unknown/debug/suss_wit_stream_caller.wasm "$fixture/caller.core.wasm"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$fixture/caller.core.wasm" "$fixture/caller.wasm"
```

Update the SHA-256 digests and byte lengths in `manifest.json` after rebuilding.
The interoperability harness verifies these inputs before composition.
