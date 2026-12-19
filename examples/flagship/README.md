# Suss Flagship Demo

A self-contained, 5-minute walkthrough of Suss's core value proposition—idiomatic
Clojure compiled to WebAssembly GC and the Component Model with zero JVM
dependency:

1. **Persistent compiled REPL** ([`repl-demo.sus`](repl-demo.sus)) — persistent
   data structures, exact `BigDecimal` money math, and `Ratio` promotion.
2. **Polyglot WIT library + Rust host** ([`pricing/`](pricing/) & [`host/`](host/)) —
   a Suss pricing rules engine compiled to `pricing.wasm` and invoked from Rust
   via Wasmtime across typed WIT records (`defrecord`), variants, options,
   nominal `Result`s (`Ok`/`Err`), exact `BigDecimal` arithmetic, and both
   synchronous and asynchronous WIT exports (plus `--optimize` with Binaryen).
3. **WASI 0.3.1 HTTP service** ([`http-service/`](http-service/)) — a Suss HTTP
   handler targeting `wasi:http/service@0.3.1` serving `/health`, `/quote`, and
   404 responses via `suss run --http`.

## Run Everything End-to-End

From the repository root (no JVM required):

```sh
./examples/flagship/verify.sh
```

Or run each piece individually with `suss` on your `PATH`:

### 1. Interactive REPL

```sh
suss repl < examples/flagship/repl-demo.sus
```

### 2. Suss WIT Library Called from Rust

```sh
(cd examples/flagship/pricing && suss compile --config deps.sus)
cargo run --profile test --locked -p suss-flagship-host -- examples/flagship/pricing/pricing.wasm
```

With Binaryen (`wasm-opt` 133+) installed, you can also optimize the component
(passing `--sync-only` because async WIT exports currently use the unoptimized
continuation profile):

```sh
(cd examples/flagship/pricing && suss compile --optimize pricing.sus -w api.wit --wit-world engine \
  --export "suss:flagship/pricing#quote-order=pricing/quote-order" \
  --export "suss:flagship/pricing#quote-order-async=pricing/quote-order-async" \
  -o pricing.opt.wasm)
cargo run --profile test --locked -p suss-flagship-host -- --sync-only examples/flagship/pricing/pricing.opt.wasm
```

### 3. WASI 0.3.1 HTTP Component

```sh
(cd examples/flagship/http-service && suss compile --config deps.sus)
suss run --http /health examples/flagship/http-service/service.wasm
suss run --http /quote examples/flagship/http-service/service.wasm
suss run --http /missing examples/flagship/http-service/service.wasm
```
