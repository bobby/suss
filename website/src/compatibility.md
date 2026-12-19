# Compatibility & Known Limitations

Suss targets **Clojure 1.12 semantics** using JVM Clojure 1.12.6 and the vendored [jank-lang/clojure-test-suite](https://github.com/jank-lang/clojure-test-suite) as the behavior oracle—with host-side, lossless value decoding (never trusting self-hosted `clojure.test` verdicts).

## Language & Platform Choices

- **Numbers:** Full Clojure 1.12 numeric tower—`Long` (64-bit), `Double` (binary64), `BigInt` (`N`), `Ratio` (`1/3`), and `BigDecimal` (`M`) with overflow checking, `+'`/`-'`/`*'`, contagion, exact `=` vs. `==`, and 64-bit bitwise operations. Narrow JVM boxed classes (`Byte`, `Short`, `Integer`, `Float`) do not exist as separate value types; narrow types exist as packed WasmGC arrays (`byte-array`, `int-array`, `float-array`, etc.) and at the WIT boundary.
- **Strings:** UTF-16 code units (matching ClojureScript and Java `String` indexing semantics).
- **Reader conditionals:** Suss selects `:suss` and `:default` branches in source order. It claims neither `:clj` nor `:cljs`.
- **No Java or JS interop:** `java.*` classes, `js/` globals, npm, and Closure interop are not part of Suss's compatibility contract. Host capabilities are expressed through typed WIT worlds.
- **Namespaces:** `suss.core` is canonical; `cljs.core` aliases the same bindings. `.sus`, `.cljs`, and `.cljc` files are accepted.

## Current Scope & Roadmap

Live milestone and issue completion state is maintained on [GitHub Milestones](https://github.com/bobby/suss/milestones) and [ROADMAP.md](https://github.com/bobby/suss/blob/main/ROADMAP.md).

- **Available in the Developer Preview:** WasmGC compiler & runtime, persistent compiled REPL, persistent collections, Clojure 1.12 numeric tower, generic WIT interoperability (records, options, results, variants, resources, futures, streams), WASI 0.3.1 CLI/filesystem/sockets/clocks/random/HTTP components, and whole-component Binaryen `--optimize`.
- **Portable compatibility beta ([M7](https://github.com/bobby/suss/milestone/8)):** Completing remaining portable `clojure.core` functions and conformance edge cases against JVM Clojure 1.12.6.
- **Browser beta ([M8](https://github.com/bobby/suss/milestone/9)):** Distributable ES modules, typed DOM/fetch/Promise bridge, and cross-browser semantics corpus.
- **CSP extension ([M9](https://github.com/bobby/suss/milestone/10)):** `core.async`-style channels, buffers, and `go` state machines built on futures & streams.

## Current Limitations

- **Optional WASI timezone:** The pinned Wasmtime host does not yet provide `wasi:clocks/timezone@0.3.1`; `suss doctor` reports this explicitly.
- **Binaryen required for `--optimize`:** Unoptimized builds need no external tools; `--optimize` requires Binaryen (`wasm-opt` and `wasm-merge`) version 133 or later on `PATH` or via `SUSS_WASM_OPT`.
- **Wasmtime WasmGC maturity:** Suss pins Wasmtime `51.0.0-rc.1` with `Collector::Copying`; host-driven cancellation of individual concurrent tasks awaits upstream Wasmtime support (`wasmtime#11833`).
