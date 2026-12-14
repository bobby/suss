#!/bin/sh
# Executing M2 foundation acceptance suites; the full workspace remains required.
set -eu
m2_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$m2_root"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo test -p suss-reader --locked -- --test-threads=2
cargo test -p suss-compile --locked --test pipeline --test portable --test runtime_abi_tests \
  -- --test-threads=2 portable_resolution:: portable_modules:: portable_pipeline:: portable_closures:: portable_nominal:: portable_exceptions:: portable_dynamic_bindings:: compile_expr:: runtime_abi::
cargo test -p suss-cli --locked --test cli_misc --test cli_portable_data --test cli_portable_lang \
  -- --test-threads=2 persistent_session:: portable_collection_literals:: portable_native_protocols:: portable_object_methods:: portable_exceptions:: portable_dynamic_bindings::
