# Suss

**Suss compiles Clojure to WebAssembly components and browser modules.**
Write a library in Clojure, describe its API in WIT and call it from Rust,
JavaScript or another component. The host grants capabilities such as filesystem
access. Projects use an ordinary `deps.edn`. The compiler, REPL and generated
code run without a JVM.

[Quickstart](https://bobby.github.io/suss/quickstart.html) · [Releases](https://github.com/bobby/suss/releases) · [Compatibility](https://bobby.github.io/suss/compatibility.html)

## Why Suss?

- **Clojure semantics on WasmGC:** `nil`, truthiness, `try`/`catch`/`throw`, persistent collections, protocols, transducers, atoms, dynamic bindings, and Clojure 1.12's full numeric tower (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`).
- **Native WIT interoperability:** WIT records lift to generated `defrecord`s, `option<T>` lifts to `nil` or a bare value (`suss.wit/present` for nested options), `result<T, E>` lifts to nominal `Ok`/`Err` (`suss.result/unwrap!`), plus typed resources, futures, and streams across canonical async boundaries (verified with Rust / Wasmtime).
- **WASI 0.3.1 capabilities with least privilege:** Official WASI CLI, clocks, random, filesystem, sockets (`--dir`, `--env`, `--allow-loopback`), and HTTP service/middleware components (`--http`, `--next`).
- **Ordinary Clojure projects:** `deps.edn` with aliases, local, Git and Maven source libraries, a lockfile, `clojure.test`, `clojure.spec`, file watching and an nREPL server for your editor.
- **Components in any language:** import functions from C, Rust or other WebAssembly components with generated, type-checked bindings, and ship the result as one file.
- **Browser packages:** ES modules with TypeScript declarations and typed access to the DOM, events, fetch and timers.
- **Measured performance:** seven [whole-program benchmarks](https://bobby.github.io/suss/benchmarks.html) took 1.35× to 4.85× the time of JVM Clojure 1.12.6 in the latest published run. Results vary with the CPU.

## Quick Start

### Install

The Developer Preview targets Apple Silicon Macs and Linux on x86-64 and
Arm64 with glibc 2.34 or later. Install the latest
[release](https://github.com/bobby/suss/releases) with the following commands.
The installer also prepares the runtime, which can take a minute.

```sh
curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
suss doctor
```

To build the current source instead, run these commands from a
checkout with Rust 1.98 or later.

```sh
cargo build --release --locked -p suss-cli --bin suss
export PATH="$PWD/target/release:$PATH"
suss doctor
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

### Start a Project

```sh
suss new app demo/hello
cd hello
suss -M:run
# => 42
suss -A:test test
```

Use the `component` or `browser` template for a WIT library or a web page. The
[project guide](https://bobby.github.io/suss/projects.html) covers dependencies,
named builds, smaller output and components in other languages.

For a deeper multi-component walkthrough (persistent REPL + Rust-hosted WIT pricing library + WASI 0.3.1 HTTP service), see [`examples/flagship/`](examples/flagship/README.md).

## Documentation & Resources

- **User Guide & Docsite:** [bobby.github.io/suss](https://bobby.github.io/suss/) (Quickstart, Projects, WIT Interop, WASI 0.3.1, Browser, CLI Reference, Benchmarks, Compatibility)
- **Releases & Binaries:** [GitHub Releases](https://github.com/bobby/suss/releases)
- **Flagship Demo:** [`examples/flagship/`](examples/flagship/README.md) (REPL, Rust-hosted WIT library, WASI 0.3.1 HTTP service)
- **WASI Examples:** [`examples/wasi/`](examples/wasi/README.md) (clock, filesystem, sockets, HTTP service & middleware)
- **Browser Example:** [`examples/browser/`](examples/browser/README.md) (a request explorer and a TypeScript consumer)
- **Cross-Language Example:** [`examples/interchange/`](examples/interchange/README.md) (C and Rust components used from Suss, and Suss from C)
- **Compatibility & Migration:** [Migration examples](docs/runtime/core-migration.md) · [Compatibility report commands](docs/compatibility/CORE-IMPORT.md#reproduce-the-compatibility-report) · [Known limitations](website/src/compatibility.md)
- **Performance Benchmarks:** [Five Clojure runtimes](website/src/benchmarks.md#five-clojure-runtimes) · [JVM comparisons and WasmGC experiments](website/src/benchmarks.md)
- **Roadmap & Status:** [GitHub Milestones](https://github.com/bobby/suss/milestones) · [Specification](docs/design/suss-0.3.1.md)

## Status

Live milestone and issue state is tracked on [GitHub Milestones](https://github.com/bobby/suss/milestones):

- **Available today:** the WasmGC compiler and runtime, persistent compiled REPL, Clojure 1.12 numbers and portable core, WIT interop (sync and async, verified with Rust and Wasmtime), WASI 0.3.1 components, browser packages, [channels and go blocks](docs/runtime/csp.md), and `deps.edn` projects with dependencies, tests and editor support.
- **Opt-in:** `--tree-shake` removes unused code from components, and `--optimize` runs Binaryen.
- **Not available:** Java and JavaScript interop. Libraries need portable source. See the [known limitations](website/src/compatibility.md#current-limitations).

## Community

- **Chat:** [#suss](https://clojurians.slack.com/archives/C0D10QGERBL) on Clojurians Slack ([join](https://clojurians.net))
- **Discussions & Q&A:** [GitHub Discussions](https://github.com/bobby/suss/discussions)
- **Bug Reports:** [Open an issue](https://github.com/bobby/suss/issues/new/choose)

## Developing Suss

Suss is named after Julie and Gerald Jay Sussman.

Interested in building Suss from source, running the JVM Clojure conformance oracle, or contributing to the compiler? See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`AGENTS.md`](AGENTS.md).

## License

The core compiler and Rust source are dual-licensed under [MIT](LICENSE-MIT) / [Apache-2.0](LICENSE-APACHE). The [bootstrap core import](docs/compatibility/CORE-IMPORT.md) packages its ClojureScript-derived source and byte-preserved EPL notices/licenses separately.
