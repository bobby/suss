# Compatibility & Known Limitations

Suss targets **Clojure 1.12 semantics** using JVM Clojure 1.12.6 and the vendored [jank-lang/clojure-test-suite](https://github.com/jank-lang/clojure-test-suite) as the behavior oracle—with host-side, lossless value decoding (never trusting self-hosted `clojure.test` verdicts).

## Language & Platform Choices

- **Numbers:** Full Clojure 1.12 numeric tower—`Long` (64-bit), `Double` (binary64), `BigInt` (`N`), `Ratio` (`1/3`), and `BigDecimal` (`M`) with overflow checking, `+'`/`-'`/`*'`, contagion, exact `=` vs. `==`, and 64-bit bitwise operations. Narrow JVM boxed classes (`Byte`, `Short`, `Integer`, `Float`) do not exist as separate value types; narrow types exist as packed WasmGC arrays (`byte-array`, `int-array`, `float-array`, etc.) and at the WIT boundary.
- **Strings:** UTF-16 code units (matching ClojureScript and Java `String` indexing semantics).
- **Reader conditionals:** Suss selects `:suss` and `:default` branches in source order. It claims neither `:clj` nor `:cljs`.
- **No Java or JS interop:** `java.*` classes, `js/` globals, npm, and Closure interop are not part of Suss's compatibility contract. Host capabilities are expressed through typed WIT worlds.
- **Namespaces:** `suss.core` is canonical; `cljs.core` aliases the same bindings. `.sus`, `.cljs`, and `.cljc` files are accepted.

## Current Core Coverage & Roadmap

Live milestone and issue state is maintained on [GitHub Milestones](https://github.com/bobby/suss/milestones) and [ROADMAP.md](https://github.com/bobby/suss/blob/main/ROADMAP.md).

Core library coverage is **not yet complete** on `main` while [M7 (Portable compatibility beta)](https://github.com/bobby/suss/milestone/8) is in progress. Notable missing forms and namespaces today include:

- **Core macros & functions:** `for`, `dotimes`, `condp`, `some->`, `time`, `with-out-str`, `subs`, `sort-by`, `keep`, `distinct`, `frequencies`, `memoize`, `format`, `re-find`, `re-matches`, `nthnext`, `pop!`.
- **Standard library namespaces:** `clojure.string` and `clojure.set`.

See the [M7 milestone](https://github.com/bobby/suss/milestone/8) for the full, live list of open compatibility issues.

- **Available today:** WasmGC compiler & runtime, persistent compiled REPL, persistent collections, Clojure 1.12 numeric tower, generic WIT interoperability (records, options, results, variants, resources, futures, streams), WASI 0.3.1 CLI/filesystem/sockets/clocks/random/HTTP components, and whole-component Binaryen `--optimize`.
- **Portable compatibility beta ([M7](https://github.com/bobby/suss/milestone/8)):** Completing the missing `clojure.core` functions/macros, `clojure.string`/`clojure.set`, and conformance edge cases against JVM Clojure 1.12.6.
- **Browser beta ([M8](https://github.com/bobby/suss/milestone/9)):** Distributable ES modules, typed DOM/fetch/Promise bridge, and cross-browser semantics corpus.
- **CSP extension ([M9](https://github.com/bobby/suss/milestone/10)):** `core.async`-style channels, buffers, and `go` state machines built on futures & streams.

## Current Limitations

- **16-item single-chunk limit on `suss.wit.stream/write` ([#772](https://github.com/bobby/suss/issues/772)):** `suss.wit.stream/write` currently writes one chunk of at most 16 items with no append operation, which caps WASI HTTP response bodies at 16 bytes until multi-chunk streaming writes land in `#772`.
- **`--optimize` restrictions:** Binaryen `--optimize` (requires Binaryen 133+ on `PATH` or `SUSS_WASM_OPT`) is not yet supported with `--main` command components, synchronous WIT imports/resources, or async WIT imports; async WIT exports currently run on the unoptimized continuation profile. `suss run -O` optimizes embedded core modules individually without cross-module merging.
- **Verified host ecosystem:** End-to-end WIT hosting is currently tested on **Rust with Wasmtime**. Other Component Model hosts (Go, Python, JavaScript) require host support for both WasmGC and Component Model async and have not yet been verified.
- **Optional WASI timezone:** The pinned Wasmtime host does not yet provide `wasi:clocks/timezone@0.3.1`; `suss doctor` reports this explicitly.
- **Wasmtime WasmGC maturity:** Suss pins Wasmtime `51.0.0-rc.1` with `Collector::Copying`; host-driven cancellation of individual concurrent tasks awaits upstream Wasmtime support (`wasmtime#11833`).
