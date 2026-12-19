# Suss

**Clojure compiled to WebAssembly GC and the Component Model (WASI 0.3.1)—with zero JVM dependency.**

Named after Julie and Gerald Jay Sussman, Suss compiles Clojure (including Clojure 1.12's full numeric tower, persistent collections, macros, and a live compiled REPL) into compact, capability-sandboxed WebAssembly components verified on **Rust / Wasmtime** and WASI 0.3.1 hosts via typed WIT contracts.

> **Status: Early Developer Preview.** Core library coverage is actively being completed in [M7](https://github.com/bobby/suss/milestone/8) (for example, `for`, `dotimes`, `condp`, `some->`, `subs`, `sort-by`, `keep`, `distinct`, `frequencies`, `re-find`, `clojure.string`, and `clojure.set` are not yet on `main`). See [Compatibility & Known Limitations](website/src/compatibility.md) and the [M7 milestone](https://github.com/bobby/suss/milestone/8) for the live list.

## Why Suss?

- **Clojure semantics on WasmGC:** `nil`, truthiness, `try`/`catch`/`throw`, persistent collections, protocols, transducers, atoms, dynamic bindings, and Clojure 1.12's full numeric tower (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil` or a bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` (`suss.result/unwrap!`), plus typed resources, futures, and streams across canonical async boundaries (verified with Rust / Wasmtime).
- **WASI 0.3.1 capabilities with least privilege:** Official WASI CLI, clocks, random, filesystem, sockets (`--dir`, `--env`, `--allow-loopback`), and HTTP service/middleware components (`--http`, `--next`; note the current 16-byte response body limit in [#772](https://github.com/bobby/suss/issues/772)).
- **Credible performance without a JIT:** **0.94×–4.78×** of JVM Clojure 1.12.6 across whole-program benchmarks on Wasmtime/Cranelift, with optional whole-component Binaryen (`--optimize`) optimization.
- **No JVM in shipped code:** The compiler, compiled macro runtime, and persistent REPL run natively on embedded Wasmtime.

## Quick Start

### Install

Once the first tagged Developer Preview release is published on [GitHub Releases](https://github.com/bobby/suss/releases), you can install the standalone `suss` binary (macOS & Linux, no JVM or Rust required):

```sh
curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
suss doctor
```

Until the first release tag is published, build from source (Rust 1.98+, edition 2024, no JVM required):

```sh
cargo build --release --locked -p suss-cli --bin suss
```

### Evaluate & REPL

```sh
suss -e '(+ 1 2 3)'
# => 6

suss -e '(= (+ 0.1M 0.2M) 0.3M)'
# => true

suss repl
```

### Compile & Run a WIT Component (No Rust Required)

Create `math.wit`:

```wit
package demo:math;

world api {
  export add: func(a: s64, b: s64) -> s64;
}
```

Create `math.sus`:

```clojure
(ns math)

(defn ^:export add [a b]
  (+ a b))
```

Compile and invoke it with only the `suss` binary:

```sh
suss compile math.sus -w math.wit --wit-world api -o math.wasm
suss run math.wasm --invoke add 40 2
# => 42
```

For a deeper multi-component walkthrough (persistent REPL + Rust-hosted WIT pricing library + WASI 0.3.1 HTTP service), see [`examples/flagship/`](examples/flagship/README.md).

## Documentation & Resources

- **User Guide (source):** [`website/`](website/src/index.md) (Quickstart, WIT Interop, WASI 0.3.1, CLI Reference, Benchmarks, Compatibility — GitHub Pages URL will be added once published)
- **Releases & Binaries:** [GitHub Releases](https://github.com/bobby/suss/releases)
- **Flagship Demo:** [`examples/flagship/`](examples/flagship/README.md) (REPL, Rust-hosted WIT library, WASI 0.3.1 HTTP service)
- **WASI Examples:** [`examples/wasi/`](examples/wasi/README.md) (clock, filesystem, sockets, HTTP service & middleware)
- **Performance Benchmarks:** [`website/src/benchmarks.md`](website/src/benchmarks.md) (M15 results + WasmGC HAMT & call floor experiments)
- **Roadmap & Status:** [Roadmap](ROADMAP.md) · [GitHub Milestones](https://github.com/bobby/suss/milestones) · [Specification](docs/design/suss-0.3.1.md)

## Status

Live milestone and issue state is tracked on [GitHub Milestones](https://github.com/bobby/suss/milestones):

- **Available today:** WasmGC compiler & runtime, persistent compiled REPL, persistent collections, Clojure 1.12 numeric tower, generic WIT interop (sync & async, verified on Rust/Wasmtime), WASI 0.3.1 CLI/filesystem/sockets/clocks/random/HTTP components, and whole-component Binaryen `--optimize`.
- **In progress ([M7](https://github.com/bobby/suss/milestone/8) & [#772](https://github.com/bobby/suss/issues/772)):** Completing missing `clojure.core` forms, `clojure.string`/`clojure.set`, conformance edge cases against JVM Clojure 1.12.6, and multi-chunk `suss.wit.stream/write` for >16-byte WASI HTTP bodies.
- **Upcoming:** Browser ES modules & DOM/Promise bridge ([M8](https://github.com/bobby/suss/milestone/9)), and CSP/`core.async` ([M9](https://github.com/bobby/suss/milestone/10)).

## Community

- **Discussions & Q&A:** [GitHub Discussions](https://github.com/bobby/suss/discussions)
- **Bug Reports:** [Open an issue](https://github.com/bobby/suss/issues/new/choose)

## Developing Suss

Interested in building Suss from source, running the JVM Clojure conformance oracle, or contributing to the compiler? See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`AGENTS.md`](AGENTS.md).

## License

The core compiler and Rust source are dual-licensed under [MIT](LICENSE-MIT) / [Apache-2.0](LICENSE-APACHE). The ClojureScript reference submodule and imported/adapted core forms retain their upstream EPL notices and licenses (see [`docs/compatibility/CORE-IMPORT.md`](docs/compatibility/CORE-IMPORT.md)).
