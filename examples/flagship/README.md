# Suss Flagship Demo

A self-contained walkthrough of Suss's core value proposition—Clojure compiled
to WebAssembly GC and the Component Model with zero JVM dependency:

1. **Persistent compiled REPL** ([`repl-demo.sus`](repl-demo.sus)) — persistent
   data structures, exact `BigDecimal` money math, and `Ratio` promotion.
2. **Polyglot WIT library + Rust host** ([`pricing/`](pricing/) & [`host/`](host/)) —
   a Suss pricing rules engine (`pricing_core.sus` + `pricing.sus`) compiled to
   `pricing.wasm` and invoked from Rust via Wasmtime across typed WIT records
   (`defrecord`), variants, options, nominal `Result`s (`Ok`/`Err`), exact
   `BigDecimal` arithmetic rounded to cents, and both synchronous and
   asynchronous WIT exports (plus `--optimize` with Binaryen).
3. **WASI 0.3.1 HTTP service** ([`http-service/`](http-service/)) — a Suss HTTP
   handler targeting `wasi:http/service@0.3.1` that shares `pricing-core` and
   serves `/health`, `/quote`, and 404 responses via `suss run --http`.

The service selects `wasi:http/service@0.3.1` in [api.wit](http-service/api.wit).
With `:imports :wasi` in [deps.edn](http-service/deps.edn), Suss derives the
bindings for that world, including `fields/make` and `response/new`. The service
uses the pricing library as a `:local/root` dependency.

## Current Limitations (Developer Preview)

- **`--optimize` and async exports:** Binaryen `--optimize` currently runs
  synchronous exports only (`--sync-only` on `suss-flagship-host`); async WIT
  exports run on the unoptimized continuation profile.
- **String byte conversion:** `http-service/app.sus` uses `.charCodeAt` because
  Suss UTF-16 strings currently iterate as single-character strings rather than
  numeric `char` values.

## Run Everything End-to-End

With a prebuilt `suss` binary (`SUSS_BIN=...`) and prebuilt host, the walkthrough
takes seconds; from a clean source checkout, `./examples/flagship/verify.sh`
builds `suss` and `suss-flagship-host` first (~3–4 minutes on a warm Cargo cache,
no JVM required):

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
(cd examples/flagship/pricing && suss compile)
cargo run --profile test --locked -p suss-flagship-host -- examples/flagship/pricing/pricing.wasm
```

With Binaryen (`wasm-opt` 133+) installed, you can also optimize the component
and verify the synchronous scenarios (`--sync-only` — async WIT exports
currently run unoptimized):

```sh
(cd examples/flagship/pricing && suss compile --optimize pricing.sus --src . -w api.wit --wit-world engine \
  --export "suss:flagship/pricing#quote-order=pricing/quote-order" \
  --export "suss:flagship/pricing#quote-order-async=pricing/quote-order-async" \
  -o pricing.opt.wasm)
cargo run --profile test --locked -p suss-flagship-host -- --sync-only examples/flagship/pricing/pricing.opt.wasm
```

### 3. WASI 0.3.1 HTTP Component

```sh
(cd examples/flagship/http-service && suss compile)
suss run --http /health examples/flagship/http-service/service.wasm
suss run --http /quote examples/flagship/http-service/service.wasm
suss run --http /missing examples/flagship/http-service/service.wasm
```
