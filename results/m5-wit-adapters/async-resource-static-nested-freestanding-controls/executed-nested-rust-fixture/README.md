# Independent generated async ownership fixtures

Original Rust fixtures, MIT OR Apache-2.0. Pinned wit-bindgen 0.61.1 generates canonical async import/export glue from WIT annotations. Upstream: https://github.com/bytecodealliance/wit-bindgen/tree/v0.61.1 ; upstream license Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT. License texts are retained under licenses/. The isolated workspace lock retains registry checksums.

The provider owns real generated resources and checks the state id, exact u64 value and actual state address before and after awaiting a genuinely pending native import. Nested records preserve tuple/Unicode metadata. Successful calls return the same physical owners; typed errors dispose them. Its generated caller constructs real owners, starts two Suss async exports, verifies both actually suspend, checks exact identities/values/option shapes and disposes the first result before acknowledging release of its still-pending sibling. Suss source separately checks moved aliases before/after await and retains owned reply payloads through a caught source exception.

The composed route is native host -> generated Rust caller -> exact Suss component -> generated Rust provider -> pending native wait. The outer composition retains all three components byte-for-byte. Neither a handwritten successful resource representation nor patched production instructions stand in for generated glue. Source/component identities belong in manifest.json; raw build, componentization and actual execution receipts are retained under results/m5-wit-adapters/async-owned-generated-*/. Build/validation alone do not prove executing ownership, bounded storage, cancellation or fault acceptance.

The source-qualified generated composition control executes16 scopes per original/observed Suss variant, checking24 actual Rust backing drops and32 native I/O drops per variant. All six actual component/composition artifacts and exact nested relationships are retained in `results/m5-wit-adapters/async-owned-generated-root-type-control/`. The source-only observer is an exact prefix; composed outer bytes are not. This control is not the default10,000 stress or complete async-owned fault/context/authority acceptance.

Execute the checked fixture control without requiring a Rust Wasm target:

```sh
SUSS_ASYNC_OWNED_RUST_SCOPES=16 cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_owned_nested::generated_rust_caller_and_provider_preserve_nested_owners_through_suss -- --test-threads=2 --nocapture
```

`SUSS_ASYNC_OWNED_RUST_SCOPES` defaults to10,000 with a minimum16. `SUSS_ASYNC_OWNED_RUST_PROVIDER` and `SUSS_ASYNC_OWNED_RUST_CONSUMER` select fresh explicitly rebuilt components; even with these overrides the checked source manifest and artifacts are verified. Rebuild all independent Rust fixtures and execute them with `RUSTUP_TOOLCHAIN=stable scripts/test-wit-interop.sh`. A temporary initial duplicate Parcel alias and missing outer root type binding are retained as failures, not successful interoperability or pinned-ABI limitations.
