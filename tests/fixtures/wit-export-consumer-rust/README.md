# Independent Rust export consumer

Original Rust fixture source, MIT OR Apache-2.0. Pinned wit-bindgen 0.61.1 generates the consumer's asynchronous imports and export, using each WIT function's declared kind; `peek` and the test-only native `gate` remain synchronous. Upstream: https://github.com/bytecodealliance/wit-bindgen/tree/v0.61.1 . Published upstream license: Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT; license texts are retained under `licenses/` and the isolated lock records registry checksums.

The intended executing route is Rust host → generated Rust consumer → generated Suss mixed exports → native Rust provider. The consumer starts two calls to the same or different Suss async exports and checks a synchronous source snapshot while both are pending. Its explicit test-world `gate` releases native operations only after real pending polls. This gate is never an import of the generated Suss component. Exact results and shared state are independently asserted in Rust.

This source has not yet been built or executed. A checked artifact, source/toolchain manifest and executing regression are required before this provides interoperability evidence. Resource ownership, typed endpoints and the broader M5 obligations remain separate.
