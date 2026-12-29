# Suss

**Suss** is a Clojure dialect that compiles to **WebAssembly GC (WasmGC)**, the **WebAssembly Component Model (WASI 0.3.1)** and browser ES modules, named after Julie and Gerald Jay Sussman.

Write portable Clojure—with Clojure's full numeric tower, persistent collections, macros, and a live compiled REPL—and ship compact, capability-sandboxed WebAssembly components that run on **Wasmtime / Rust** and WASI 0.3.1 hosts with **zero JVM dependency** (other Component Model hosts such as Go, Python, and JavaScript can consume the same WIT components as their WasmGC and async support matures).

## Highlights

- **Well-behaved Clojure semantics:** `nil`, truthiness, `try`/`catch`/`throw`, persistent lists/vectors/maps/sets/queues/records, protocols, transducers, dynamic bindings, atoms, and Clojure 1.12's full numeric tower (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil` or a bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` values (`suss.result/unwrap!`), plus typed resources, futures, and streams across canonical async boundaries.
- **WASI 0.3.1 ready:** Official WASI CLI, clocks, random, filesystem, sockets (with explicit capability grants), and HTTP service/middleware components.
- **Ordinary Clojure projects:** `deps.edn` with aliases, local, Git and Maven source libraries, a lockfile, tests, file watching and an nREPL server for your editor.
- **Components in any language:** type-checked imports from C, Rust or other WebAssembly components, shipped as one file.
- **Browser packages:** ES modules with TypeScript declarations and typed access to the DOM, events, fetch and timers.
- **Measured performance:** seven [whole-program benchmarks](benchmarks.md) took 1.35× to 4.85× the time of JVM Clojure 1.12.6 in the latest published run. Results vary with the CPU.
- **No JVM in shipped code:** The compiler, compiled macro runtime, and persistent REPL run natively on Wasmtime.

## Where to Start

- New to Suss? Read [Why Suss?](why-suss.md) or jump straight into the [5-Minute Quickstart](quickstart.md).
- Starting a project or adding libraries? See [Projects & Dependencies](projects.md).
- Embedding Suss inside Rust or another host? See [WIT Interoperability](wit-interop.md).
- Building WASI CLI tools or HTTP components? See [WASI 0.3.1 Applications](wasi-applications.md).
- Building for the web? See [Browser Packages](browser.md).
- Curious about performance numbers? Read [Performance & WasmGC Benchmarks](benchmarks.md).
