# Independent Rust export consumer

Original Rust fixture source, MIT OR Apache-2.0. Pinned wit-bindgen 0.61.1 generates the consumer's asynchronous imports and export, using each WIT function's declared kind; `peek` and the test-only native `gate` remain synchronous. Upstream: https://github.com/bytecodealliance/wit-bindgen/tree/v0.61.1 . Published upstream license: Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT; license texts are retained under `licenses/` and the isolated lock records registry checksums.

The intended executing route is Rust host → generated Rust consumer → generated Suss mixed exports → native Rust provider. The consumer starts two calls to the same or different Suss async exports and checks a synchronous source snapshot while both are pending. Its explicit test-world `gate` releases native operations only after real pending polls. This gate is never an import of the generated Suss component. Exact results and shared state are independently asserted in Rust.

The normal `compiled_wit_export_groups` integration target verifies the checked component and the manifest's Rust source/lock/WIT and Suss source/WIT hashes, then executes the consumer inside a composition with the exact generated Suss component. A Rust Wasm target is not needed for this checked-artifact execution. Both original and observed Suss variants execute four scopes each: same/different exported functions, both native completion orders, synchronous shared-state snapshots and once-only initialization. GC, all sixteen native operation drops and final canonical/operation/driver retirement are checked. Live observations see two allocations (16 bytes), two pending native operations and the corresponding invocation roots; the allocator's u64 observation packs allocation count in the high32bits and live bytes in the low32bits.

Actual build, validation and execution receipts and artifact hashes are retained under `results/m5-wit-adapters/export-rust-consumer-*/`. Execution uses the complete composition, not a claim that its nested components ran standalone. The composition preserves both nested components exactly; observation only appends exports to the Suss component.

Rebuild all independent Rust fixtures and execute the fresh components:

```sh
RUSTUP_TOOLCHAIN=stable scripts/test-wit-interop.sh
```

For only this checked consumer's execution:

```sh
cargo test -p suss-compile --locked --test compiled_wit_export_groups export_rust_consumer:: -- --test-threads=2 --nocapture
```

`SUSS_WIT_EXPORT_RUST_COMPONENT` selects an explicitly rebuilt consumer component; even then, the test verifies the checked artifact and its source manifest before executing the fresh bytes. Resource ownership, typed endpoints, all ordinary export signatures/metadata and the broader M5 Rust lifetime/memory obligations have separate tests and acceptance criteria.
