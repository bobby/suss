# Suss

**Suss** is a Clojure dialect that compiles to **WebAssembly GC (WasmGC)** and the **WebAssembly Component Model (WASI 0.3.1)**, named after Julie and Gerald Jay Sussman.

Write portable Clojure—with Clojure's full numeric tower, persistent collections, macros, and a live compiled REPL—and ship compact, capability-sandboxed WebAssembly components that run on **Wasmtime / Rust** and WASI 0.3.1 hosts with **zero JVM dependency** (other Component Model hosts such as Go, Python, and JavaScript can consume the same WIT components as their WasmGC and async support matures).

## Highlights

- **Well-behaved Clojure semantics:** `nil`, truthiness, `try`/`catch`/`throw`, persistent lists/vectors/maps/sets/queues/records, protocols, transducers, dynamic bindings, atoms, and Clojure 1.12's full numeric tower (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil` or a bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` values (`suss.result/unwrap!`), plus typed resources, futures, and streams across canonical async boundaries.
- **WASI 0.3.1 ready:** Official WASI CLI, clocks, random, filesystem, sockets (with explicit capability grants), and HTTP service/middleware components.
- **Measured performance.** On seven [whole-program benchmarks](benchmarks.md), the Developer Preview candidate took 3.79× to 15.27× the time of JVM Clojure 1.12.6. An earlier build on different hardware measured 0.94× to 4.78×.
- **No JVM in shipped code:** The compiler, compiled macro runtime, and persistent REPL run natively on Wasmtime.

## Where to Start

- New to Suss? Read [Why Suss?](why-suss.md) or jump straight into the [5-Minute Quickstart](quickstart.md).
- Embedding Suss inside Rust or another host? See [WIT Interoperability](wit-interop.md).
- Building WASI CLI tools or HTTP components? See [WASI 0.3.1 Applications](wasi-applications.md).
- Curious about performance numbers? Read [Performance & WasmGC Benchmarks](benchmarks.md).
