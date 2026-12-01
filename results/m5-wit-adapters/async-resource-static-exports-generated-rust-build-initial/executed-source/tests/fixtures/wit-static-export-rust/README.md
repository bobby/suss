Independent generated Rust consumer for Suss asynchronous static resource exports.
Original fixture source: repository MIT OR Apache-2.0. The pinned wit-bindgen0.61.1
SDK uses Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT; upstream license texts
are retained at ../wit-interop-rust/licenses/. Cargo.lock pins the generator and
transitive packages. No JVM/Node is required by the shipped implementation.

The guest calls actual resource-associated asynchronous make, relay and consume
functions. Its independent five-value wide-u64 payload cycle and three-step
Rust-drop/native-consume outcome cycle exercise owning canonical transport.
It is intended to be instantiated independently against each selected Source
export alias. Exact compiled Suss and generated Rust bytes must be composed and
executed; encoding-only templates and a successful build are not runtime proof.
A native provider must establish real Pending I/O and independently witness
physical address/id/value and disposal. Per-run receipts retain actual supported
scope and source qualifications; no full guest-heap or process-RSS bound is claimed.

Rebuild with a locked Cargo guest target and output directory:

    python3 tests/fixtures/wit-static-export-rust/build.py \
      --guest-target target/probe/wit-static-export-rust-guest \
      --output target/probe/wit-static-export-rust-build

Build output records exact core/component/source identities. Runtime control and
10,000-scope commands belong in the resource runtime docs once implemented.
