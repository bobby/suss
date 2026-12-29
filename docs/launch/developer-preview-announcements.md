# Suss Developer Preview announcement drafts

## Clojureverse

**Suss Developer Preview — Clojure libraries as WebAssembly components**

I’m sharing Suss, a Clojure dialect that compiles to WebAssembly GC and the
Component Model. You can start in a compiled REPL and hand the same pricing
logic to a Rust host through a typed WIT interface. Neither the compiler nor
the component needs a JVM.

The [flagship example](https://github.com/bobby/suss/tree/main/examples/flagship)
calculates a quote with exact decimal arithmetic. It exposes the calculation
both as a library and as a WASI 0.3.1 HTTP handler. You can inspect how WIT
records become Clojure records, how optional values interact with `nil` and
how to turn a failed result into an exception.

Suss projects use an ordinary `deps.edn`, with local, Git and Maven source
libraries, `clojure.test` and nREPL. The same code can target the
[browser](https://bobby.github.io/suss/browser.html), and an application can import
[components written in other languages](https://bobby.github.io/suss/projects.html#use-components-in-other-languages).

Many published libraries do not load yet. A library needs source that is not
specific to the JVM or JavaScript, and `clojure.spec` is not available.

The [quickstart](https://bobby.github.io/suss/quickstart.html) walks through
a smaller example. The [compatibility guide](https://bobby.github.io/suss/compatibility.html)
covers differences you might encounter when porting code. I’d especially
welcome small examples that behave differently on JVM Clojure and Suss.

[Downloads](https://github.com/bobby/suss/releases) · [Benchmarks and methodology](https://bobby.github.io/suss/benchmarks.html) · [Q&A](https://github.com/bobby/suss/discussions/categories/q-a)

## r/Clojure

**Suss compiles Clojure to WebAssembly GC and WASI 0.3.1 components**

I’m looking for feedback on the first Suss Developer Preview. A good place
to start is the [five-minute quickstart](https://bobby.github.io/suss/quickstart.html).
You can try the REPL, compile a small WIT library, and invoke it without a JVM.
Libraries come from your `deps.edn`, as long as their source is portable.
Many published ones do not load yet, and `clojure.spec` is not available.

For a larger example, the [pricing demo](https://github.com/bobby/suss/tree/main/examples/flagship)
shares Clojure code between a Rust application and an HTTP component.
What would you want to run in a host like this?

[Compatibility](https://bobby.github.io/suss/compatibility.html) · [Performance measurements](https://bobby.github.io/suss/benchmarks.html) · [Source and downloads](https://github.com/bobby/suss)

## Hacker News and Lobsters

**Hacker News title** — Show HN: Suss – Compile Clojure to WebAssembly components

**Lobsters title** — Suss, a Clojure dialect targeting WasmGC and WASI 0.3.1

**Submission URL** — https://github.com/bobby/suss

**Introductory comment**

I built Suss to explore how much of Clojure can run inside a portable
WebAssembly component. The compiler and REPL embed Wasmtime. A WIT interface
describes what a library exports and which host functions it imports.

You can [compile a component](https://bobby.github.io/suss/quickstart.html)
with the standalone binary. The [flagship example](https://github.com/bobby/suss/tree/main/examples/flagship)
uses Rust to call the same pricing code that runs inside a WASI HTTP service.
I’ve also published [measurements](https://bobby.github.io/suss/benchmarks.html)
of whole programs against JVM Clojure and smaller experiments on the costs of
WasmGC calls and persistent maps.

## Bytecode Alliance and Wasmtime community

**Suss Developer Preview — WasmGC, WASI 0.3.1 and the cost of typed calls**

Suss is a Clojure dialect targeting WebAssembly GC and the Component Model.
Its [Rust host and WASI HTTP example](https://github.com/bobby/suss/tree/main/examples/flagship)
exercises generated WIT adapters for records, variants and asynchronous calls.
The [quickstart](https://bobby.github.io/suss/quickstart.html) shows how to
build and run a smaller component.

I’d welcome feedback on two [WasmGC experiments](https://bobby.github.io/suss/benchmarks.html).
One isolates persistent map operations. The other compares `call_ref` from
a global with the same call through a GC struct field, and measures casts
to final and non-final types across three Wasmtime builds. The source,
commands and caveats are available alongside the whole-program results.

[Repository](https://github.com/bobby/suss) · [Releases](https://github.com/bobby/suss/releases)
