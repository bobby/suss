# Developer Preview Launch Announcements (Draft Kit)

Ready-to-review announcement drafts for `[M17-07]` (#737). Fill in the release tag URL, docsite `/benchmarks.html` URLs, and final M7 `clojure-test-suite` numbers before posting.

---

## 1. Clojureverse / r/Clojure

**Title:** Suss Developer Preview: Clojure on WebAssembly GC + Component Model (WASI 0.3.1, zero JVM)

Hey folks—I'd like to share the first Developer Preview of **Suss**, an open-source Clojure dialect compiling to **WebAssembly GC (WasmGC)** and the **WebAssembly Component Model (WASI 0.3.1)**.

### Why another Clojure dialect?
- **Clojure (JVM)** is unbeatable for HotSpot JIT throughput and the Java ecosystem, but heavy to embed or sandbox.
- **ClojureScript** owns the browser/Node, but inherits JS binary64 numbers and JS-host interop.
- **ClojureNative (Jank)** brings native C++/LLVM speed and C++ interop, but produces OS/arch-bound native binaries without capability sandboxing or the Component Model.
- **Suss** targets **WasmGC + WIT/WASI 0.3.1**: true Clojure semantics compiled to a portable, capability-sandboxed WebAssembly component you can embed in Rust, Go, Python, JS, or run as a WASI 0.3.1 CLI/HTTP component—with **zero JVM dependency**.

### What works today
- **Clojure 1.12 numeric tower** (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`, overflow checks, `i31` small longs, unboxed locals)—verified against JVM Clojure 1.12.6 and the vendored `clojure-test-suite` with host-side decoding.
- **Persistent compiled REPL** (one long-lived Wasmtime store, compiled macros, no source replay).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil`/bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` (`suss.result/unwrap!`), plus resources, futures, and streams across canonical async boundaries.
- **WASI 0.3.1:** CLI, clocks, random, filesystem, sockets (with explicit least-privilege grants `--dir`, `--env`, `--allow-loopback`), and HTTP service/middleware components (`suss run --http`).
- **Performance:** **0.94×–4.78×** of JVM Clojure 1.12.6 across whole-program benchmarks on Wasmtime/Cranelift (no speculative JIT), plus optional whole-component Binaryen `-O3` optimization.

### Try it in 5 minutes
- **Install:** `curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh`
- **Flagship demo** (REPL + Rust-hosted WIT pricing engine with `BigDecimal` & async + WASI 0.3.1 HTTP service): `examples/flagship/`
- **Benchmarks & WasmGC floor write-up:** https://bobby.github.io/suss/benchmarks.html
- **Docs & Quickstart:** https://bobby.github.io/suss/
- **Repo & Discussions:** https://github.com/bobby/suss/discussions

Browser ES modules (M8) and `core.async`/CSP (M9) are next on the roadmap. Feedback, bug reports, and questions are very welcome!

---

## 2. Hacker News / Lobsters

**Title:** Show HN: Suss – Clojure compiled to WebAssembly GC and WASI 0.3.1 (0.94x–4.78x JVM, zero JVM)

Suss is an open-source Clojure dialect that compiles ahead-of-time to WebAssembly GC (WasmGC) and the Component Model (WASI 0.3.1), embedding Wasmtime with zero JVM or JS runtime dependency.

Key technical choices:
- **Clojure 1.12 semantics, not JS semantics:** full numeric tower (`i31` small longs, boxed `i64`/`f64`, `BigInt`, `Ratio`, `BigDecimal`), persistent HAMT/vector collections, compiled macros, and a persistent compiled REPL.
- **Idiomatic WIT bindings:** WIT records generate `defrecord`s, `option<T>` maps to `nil`/value (`suss.wit/present` for nested options), `result<T, E>` maps to nominal `Ok`/`Err`, with typed resources, futures, and streams across Component Model async.
- **WasmGC performance:** Across seven whole-program benchmarks on Wasmtime/Cranelift (no speculative JIT), Suss runs within 0.94x–4.78x of JVM Clojure 1.12.6 (with optional `wasm-merge` + `wasm-opt -O3`). We also published standalone WasmGC HAMT floor (1.2x JVM `get`, 1.9x `assoc`) and Wasmtime call/cast floor experiments.

Links:
- Repo: https://github.com/bobby/suss
- Flagship demo (Rust host + Suss WIT library + WASI 0.3.1 HTTP component): https://github.com/bobby/suss/tree/main/examples/flagship
- Docs & Quickstart: https://bobby.github.io/suss/
- Benchmark & WasmGC floor write-up: https://bobby.github.io/suss/benchmarks.html

---

## 3. Bytecode Alliance / Wasmtime Community

**Title:** Suss: A Clojure-to-WasmGC + WASI 0.3.1 compiler (and Wasmtime WasmGC floor measurements)

Sharing **Suss**, a Clojure dialect built directly on **WasmGC**, **typed function references**, **tail calls**, **Wasm exceptions**, and **WASI 0.3.1 / Component Model async** (pinned on Wasmtime 51.0.0-rc.1).

Highlights that may interest the Wasmtime / Component Model community:
- Full generic WIT adapter generation (records, variants, options, results, owned/borrowed resources surviving task suspension and cancellation, typed futures & streams, and official WASI 0.3.1 CLI/fs/sockets/HTTP service & middleware worlds).
- Standalone WasmGC microbenchmark floors in `experiments/hamt-floor` (persistent HAMT `get` at 1.2x JVM HotSpot and `assoc` at 1.9x under `Collector::Copying` with 64 MiB initial heap) and `experiments/call-floor` (measuring `get_interned_func_ref` and `is_subtype` costs across Wasmtime 49–51-rc1).
- Whole-component `wasm-merge` + `wasm-opt -O3` integration (`--optimize`).

Repo: https://github.com/bobby/suss · Docs: https://bobby.github.io/suss/ · Benchmarks: https://bobby.github.io/suss/benchmarks.html
