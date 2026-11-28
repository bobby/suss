# Malformed canonical responses

The original Rust harness in
[`wit_interop_malformed_responses.rs`](../../../crates/suss-compile/tests/wit_interop_malformed_responses.rs)
builds deliberate raw-core faults, wraps them with pinned `wit-component`, and
composes them with actual compiled Suss. The generated Rust data/resource guests
run alongside these fault-injection fixtures.

Run the corpus directly:

```sh
cargo +stable test -p suss-compile --locked --test wit_interop_malformed_responses -- --test-threads=2 --nocapture
```

Rebuild and execute both generated Rust guests and this corpus:

```sh
RUSTUP_TOOLCHAIN=stable scripts/test-wit-interop.sh
```

The harness derives canonical names and signatures from resolved upstream WIT,
derives record layout with upstream `SizeAlign`, and embeds WIT metadata before
normal component encoding. It compiles one composition per schema/encoding and
instantiates a fresh Store for every selected scenario.

The 31 calls decode actual Rust values and inspect independent ordered effects:

| Calls | Expected behavior | Host effect trace |
| --- | --- | --- |
| 13 valid provider responses | Exact Unicode/scalar/nested values | Provider entry `0`, source continuation `1` |
| 17 malformed responses | Exact canonical trap or encoding-error cause | Provider entry `0` |
| 1 source-language exception | Caught error returns `"caught"` | Source continuation `1` |

Faults include string/list ranges and size overflow, invalid UTF-8/UTF-16,
alignment, surrogate/out-of-range chars, invalid enum tags in scalar and nested
data, and invalid indirect return frames. Empty ranges at memory end, nonzero
booleans and unused narrow-integer high bits are valid controls. Encoding errors
and Wasmtime trap codes are checked separately. A broad source catch cannot
substitute for canonical rejection; a compile/link/decode failure fails the test.

The contract reference is the [Canonical ABI at the recorded revision](https://github.com/WebAssembly/component-model/blob/585526aa1f2c7f76f07557d16e265dede38b3acb/design/mvp/CanonicalABI.md).
[`reference.json`](reference.json) pins that document and the actual runtime/tool
versions and runtime source hashes. Actual pinned execution supplies the
implementation evidence; this corpus does not claim every proposal revision or
limit is identical.

`SUSS_WIT_MALFORMED_ARTIFACT_DIR` optionally retains generated WIT/source and the
actual core/provider/Suss/composed artifacts. Their hashes are printed in the
raw test log. Failed canonical calls retire their Stores. Only the independent
Rust trace is inspected after Store drop; no post-trap reuse or language cleanup
is claimed. Async/cancellation and guest-defined resources keep their separate
adapters and acceptance obligations.

This fixture is original MIT OR Apache-2.0 code. Pinned upstream tool licenses
are retained in the [Rust resource fixture](../wit-resource-rust/licenses/).
