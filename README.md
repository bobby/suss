# Suss

**Idiomatic Clojure compiled to WebAssembly GC and the Component Model (WASI 0.3.1)—with zero JVM dependency.**

Named after Julie and Gerald Jay Sussman, Suss compiles portable Clojure (including Clojure 1.12's full numeric tower, persistent collections, macros, and a live compiled REPL) into compact, capability-sandboxed WebAssembly components that plug cleanly into Rust, Go, Python, JavaScript, or WASI 0.3.1 hosts via typed WIT contracts.

## Why Suss?

- **Well-behaved Clojure:** `nil`, truthiness, `try`/`catch`/`throw`, persistent collections, protocols, transducers, atoms, dynamic bindings, and Clojure's full numeric tower (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil` or a bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` (`suss.result/unwrap!`), plus typed resources, futures, and streams across canonical async boundaries.
- **WASI 0.3.1 capabilities with least privilege:** Official WASI CLI, clocks, random, filesystem, sockets (`--dir`, `--env`, `--allow-loopback`), and HTTP service/middleware components (`--http`, `--next`).
- **Fast without a JIT:** **0.94×–4.78×** of JVM Clojure 1.12.6 across whole-program benchmarks on Wasmtime/Cranelift, with optional whole-component Binaryen (`--optimize`) optimization.
- **No JVM in shipped code:** The compiler, compiled macro runtime, and persistent REPL run natively on embedded Wasmtime.

## Quick Start

Install the standalone `suss` binary (macOS & Linux, no JVM or Rust required):

```sh
curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
suss doctor
```

Evaluate expressions or start the persistent compiled REPL:

```sh
suss -e '(+ 1 2 3)'
# => 6

suss -e '(= (+ 0.1M 0.2M) 0.3M)'
# => true

suss repl
```

Compile a Suss WIT library or WASI 0.3.1 HTTP component:

```sh
# Compile & run the flagship demo (REPL + Rust-hosted WIT pricing library + WASI 0.3.1 HTTP service)
./examples/flagship/verify.sh
```

Or invoke a WASI 0.3.1 HTTP service directly:

```sh
(cd examples/wasi/service && suss compile --config deps.sus)
suss run --http /hello examples/wasi/service/service.wasm
```

## Documentation & Resources

- **User Guide & Docsite:** [`website/`](website/src/index.md) (Quickstart, WIT Interop, WASI 0.3.1, CLI Reference, Benchmarks, Compatibility)
- **Releases & Binaries:** [GitHub Releases](https://github.com/bobby/suss/releases)
- **Flagship Demo:** [`examples/flagship/`](examples/flagship/README.md) (REPL, Rust-hosted WIT library, WASI 0.3.1 HTTP service)
- **WASI Examples:** [`examples/wasi/`](examples/wasi/README.md) (clock, filesystem, sockets, HTTP service & middleware)
- **Performance Benchmarks:** [`website/src/benchmarks.md`](website/src/benchmarks.md) (M15 results + WasmGC HAMT & call floor experiments)
- **Roadmap & Status:** [Roadmap](ROADMAP.md) · [GitHub Milestones](https://github.com/bobby/suss/milestones) · [Specification](docs/design/suss-0.3.1.md)

## Status

Suss is in **Developer Preview (WASI 0.3.1 Alpha)**. Live milestone and issue completion state is tracked on [GitHub Milestones](https://github.com/bobby/suss/milestones):

- **Available today:** WasmGC compiler & runtime, persistent compiled REPL, persistent collections, Clojure 1.12 numeric tower, generic WIT interop (sync & async), WASI 0.3.1 CLI/filesystem/sockets/clocks/random/HTTP components, and whole-component Binaryen `--optimize`.
- **Upcoming focus:** Remaining portable `clojure.core` conformance edge cases, browser ES modules & DOM/Promise bridge, and CSP/`core.async`.

## Community

- **Discussions & Q&A:** [GitHub Discussions](https://github.com/bobby/suss/discussions)
- **Chat:** `#suss` on Clojurians Slack
- **Bug Reports:** [Open an issue](https://github.com/bobby/suss/issues/new/choose)

## Developing Suss

Interested in building Suss from source, running the JVM Clojure conformance oracle, or contributing to the compiler? See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`AGENTS.md`](AGENTS.md).

## License

The core compiler and Rust source are dual-licensed under MIT / Apache-2.0. The ClojureScript reference submodule and imported/adapted core forms retain their upstream EPL notices and licenses (see [`docs/compatibility/CORE-IMPORT.md`](docs/compatibility/CORE-IMPORT.md)).
