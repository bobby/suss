#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIR="$ROOT/examples/flagship"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

if [ -n "${SUSS_BIN:-}" ]; then
  SUSS="$SUSS_BIN"
else
  echo "==> Building suss CLI (no JVM required)"
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build --profile test --locked -p suss-cli --bin suss --manifest-path "$ROOT/Cargo.toml"
  SUSS="$TARGET_DIR/debug/suss"
fi

if [ -n "${HOST_BIN:-}" ]; then
  HOST="$HOST_BIN"
else
  echo "==> Building Rust WIT host"
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build --profile test --locked -p suss-flagship-host --bin suss-flagship-host --manifest-path "$ROOT/Cargo.toml"
  HOST="$TARGET_DIR/debug/suss-flagship-host"
fi

echo "==> 1. Interactive compiled REPL walkthrough"
REPL_OUT="$("$SUSS" repl < "$DIR/repl-demo.sus")"
echo "$REPL_OUT"
printf '%s\n' "$REPL_OUT" | grep -q '60.17M'
printf '%s\n' "$REPL_OUT" | grep -q 'true'
printf '%s\n' "$REPL_OUT" | grep -q '1N'

echo "==> 2. Compiling Suss WIT pricing library (unoptimized)"
(cd "$DIR/pricing" && "$SUSS" compile --config deps.sus)

echo "==> 2a. Running Rust host against unoptimized pricing.wasm (sync + async)"
"$HOST" "$DIR/pricing/pricing.wasm"

if command -v wasm-opt >/dev/null 2>&1 || [ -n "${SUSS_WASM_OPT:-}" ]; then
  echo "==> 2b. Compiling Suss WIT pricing library (--optimize)"
  (cd "$DIR/pricing" && "$SUSS" compile --optimize pricing.sus --src . -w api.wit --wit-world engine \
    --export "suss:flagship/pricing#quote-order=pricing/quote-order" \
    --export "suss:flagship/pricing#quote-order-async=pricing/quote-order-async" \
    -o pricing.opt.wasm)
  echo "==> 2c. Running Rust host against optimized pricing.opt.wasm (sync scenarios)"
  "$HOST" --sync-only "$DIR/pricing/pricing.opt.wasm"
else
  echo "==> Skipping --optimize check (wasm-opt not found on PATH)"
fi

echo "==> 3. Compiling WASI 0.3.1 HTTP quoting service"
(cd "$DIR/http-service" && "$SUSS" compile --config deps.sus)

echo "==> 3a. Invoking /health"
HEALTH_OUT="$("$SUSS" run --http /health "$DIR/http-service/service.wasm")"
echo "$HEALTH_OUT"
printf '%s\n' "$HEALTH_OUT" | grep -q '^HTTP 200 OK$'
printf '%s\n' "$HEALTH_OUT" | grep -q '^ok$'

echo "==> 3b. Invoking /quote"
QUOTE_OUT="$("$SUSS" run --http /quote "$DIR/http-service/service.wasm")"
echo "$QUOTE_OUT"
printf '%s\n' "$QUOTE_OUT" | grep -q '^HTTP 200 OK$'
printf '%s\n' "$QUOTE_OUT" | grep -q '^subtotal=60\.17$'
printf '%s\n' "$QUOTE_OUT" | grep -q '^discount=11\.02$'
printf '%s\n' "$QUOTE_OUT" | grep -q '^tax=3\.93$'
printf '%s\n' "$QUOTE_OUT" | grep -q '^total=53\.08$'

echo "==> 3c. Invoking /missing"
MISSING_OUT="$("$SUSS" run --http /missing "$DIR/http-service/service.wasm")"
echo "$MISSING_OUT"
printf '%s\n' "$MISSING_OUT" | grep -q '^HTTP 404 Not Found$'
printf '%s\n' "$MISSING_OUT" | grep -q '^not found$'

echo "==> Flagship demo verification passed!"
