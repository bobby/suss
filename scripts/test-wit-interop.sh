#!/bin/sh
# Rebuild independent Rust providers/consumer and execute canonical controls.
set -eu
interop_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$interop_root"
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_BUILD_JOBS
interop_guest_target="${SUSS_WIT_RUST_TARGET_DIR:-$interop_root/target/probe/wit-rust-guest}"
interop_output="$interop_root/target/probe/wit-rust-component"
mkdir -p "$interop_output"
rustup target add wasm32-unknown-unknown
cargo build --locked --manifest-path tests/fixtures/wit-interop-rust/Cargo.toml --target wasm32-unknown-unknown --target-dir "$interop_guest_target"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$interop_guest_target/wasm32-unknown-unknown/debug/suss_wit_rust_guest_fixture.wasm" "$interop_output/provider.wasm"
SUSS_WIT_RUST_GUEST_COMPONENT="$interop_output/provider.wasm" cargo test -p suss-compile --locked --test aot_wit wit_interop_rust_guest:: -- --test-threads=2 --nocapture

cargo build --locked --manifest-path tests/fixtures/wit-export-consumer-rust/Cargo.toml --target wasm32-unknown-unknown --target-dir "$interop_guest_target"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$interop_guest_target/wasm32-unknown-unknown/debug/suss_wit_export_consumer_fixture.wasm" "$interop_output/export-consumer.wasm"
SUSS_WIT_EXPORT_RUST_COMPONENT="$interop_output/export-consumer.wasm" cargo test -p suss-compile --locked --test aot_wit compiled_wit_export_groups::export_rust_consumer:: -- --test-threads=2 --nocapture

cargo build --locked --manifest-path tests/fixtures/wit-resource-rust/Cargo.toml --target wasm32-unknown-unknown --target-dir "$interop_guest_target"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$interop_guest_target/wasm32-unknown-unknown/debug/suss_wit_rust_resource_fixture.wasm" "$interop_output/resource-provider.wasm"
SUSS_WIT_RUST_RESOURCE_COMPONENT="$interop_output/resource-provider.wasm" cargo test -p suss-compile --locked --test aot_wit wit_interop_rust_resources:: -- --test-threads=2 --nocapture
SUSS_WIT_RUST_RESOURCE_COMPONENT="$interop_output/resource-provider.wasm" cargo test -p suss-compile --locked --test aot_wit compiled_wit_mixed_resources:: -- --test-threads=2 --nocapture

cargo build --locked --manifest-path tests/fixtures/wit-async-owned-rust/Cargo.toml --target wasm32-unknown-unknown --target-dir "$interop_guest_target"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$interop_guest_target/wasm32-unknown-unknown/debug/suss_wit_async_owned_provider_fixture.wasm" "$interop_output/async-owned-provider.wasm"
cargo run --profile test --locked -p suss-compile --example wit_interop_componentize -- "$interop_guest_target/wasm32-unknown-unknown/debug/suss_wit_async_owned_consumer_fixture.wasm" "$interop_output/async-owned-consumer.wasm"
SUSS_ASYNC_OWNED_RUST_PROVIDER="$interop_output/async-owned-provider.wasm" SUSS_ASYNC_OWNED_RUST_CONSUMER="$interop_output/async-owned-consumer.wasm" cargo test -p suss-compile --locked --test compiled_wit_async_owned_resources async_owned_nested::generated_rust_caller_and_provider_preserve_nested_owners_through_suss -- --test-threads=2 --nocapture

python3 tests/fixtures/wit-standalone-owned-rust/build.py --guest-target "$interop_guest_target" --output "$interop_output/standalone-owned"
SUSS_STANDALONE_OWNED_RUST_PROVIDER="$interop_output/standalone-owned/provider.wasm" SUSS_STANDALONE_OWNED_RUST_CONSUMER="$interop_output/standalone-owned/consumer.wasm" cargo test -p suss-compile --locked --test async_runtime compiled_wit_async_owned_standalone::standalone_owned_rust:: -- --test-threads=2 --nocapture

cargo test -p suss-compile --locked --test aot_wit wit_interop_malformed_responses:: -- --test-threads=2 --nocapture
