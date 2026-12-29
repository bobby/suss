# Native command components

Given `src/app/core.sus` with `(ns app.core)` and `(defn -main [x y] 73)`,
these invocations all complete successfully.

```sh
suss -m app.core hello world
suss compile -m app.core -o app.wasm
suss run app.wasm hello world
```

`suss -m` compiles the same component in memory with default runner grants.
Every argument after the namespace belongs to the program, including `--` and
strings starting with a dash. With `suss run`, use `--` to separate such
arguments from runner flags. To supply explicit grants, build the component
and use the [native runner](../../examples/wasi/README.md).

Namespace lookup uses the project's `deps.edn` paths and dependencies, or
`:src-paths` in a legacy `deps.sus`, defaulting to `src`. Repeated `--src` on `compile` overrides those paths.
Ambiguous or missing sources fail before execution. Without `-o`, namespace
mode writes the last namespace segment plus `.wasm` in the working directory.
The direct form can use the build cache but writes no output component.
Use `suss --no-cache -m app.core hello world` to disable caching.

Native `suss compile app.sus --main app -o app.wasm` prepares source through the
shared portable pipeline, with isolated compiled macros and ordered Runtime
dependencies. The source namespace must match the selected entry namespace.
`--src` supplies dependency roots. WIT/project selection flags conflict with this
fixed command profile and fail before replacing an output artifact.

The component exports `wasi:cli/run@0.3.1#run` with the official asynchronous
`func() -> result` shape. Default `suss run app.wasm -- ...` selects that exact
interface. Explicit `--invoke wasi:cli/run@0.3.1#run` and the `run` alias
select the same command when there is no freestanding `run` export. The host supplies the artifact path (the namespace for direct execution) as argv[0]. The adapter excludes argv[0] and passes the remaining
strings, in order, to the live source `-main` function. The native runner
validates the exact async, zero-parameter, payload-free result command signature
before guest initialization. Empty strings and Unicode
are preserved. Ordinary completion succeeds regardless of the returned value;
an uncaught source exception fails. A returned number is not a process exit code.

An exception that leaves `-main` prints its message, `ex-data` and causes to
standard error, and the command completes with failure (exit status 1):

```text
Uncaught exception in demo.app/-main: Order rejected
  {:order 7}
Caused by: Out of stock
```

An exception thrown while the namespaces load names the top-level form instead,
such as `Uncaught exception while loading demo/app.cljc:12`. Functions in a
component carry no source lines. To find where one threw, load the namespace in
`suss repl` or `suss -e` and call it there. Those give the innermost source
function that was still running, with its file and line. A function whose last
call threw has already returned to its caller, so the caller is named.

Command sources can explicitly call `(wasi.cli/exit-with-code status)` or require
`wasi.cli` with an alias. The status must be an integer from 0 through 255;
invalid numbers and other values raise a catchable language error. The official
host exit effect stops the instance and native runner with that status, including
when called during Runtime initialization. This capability is available only to
the Runtime phase; compiled macros cannot acquire it or execute a Runtime initializer.

The complete pinned CLI dependency graph is embedded and checked against
[the release lock](../roadmap/wasi-wit-lock.json). Reachable component value and
canonical function types come from the resolved upstream graph. This command
imports the environment argument function and, when explicitly bound by command
preparation, the exit-with-code function. Commands whose application or
dependency fragments reference [output functions or the output writer](printing.md)
also import `wasi:cli/stdout@0.3.1#write-via-stream`. Every command imports
`wasi:cli/stderr@0.3.1#write-via-stream`, for `*err*` and uncaught exceptions. Both need a host with Wasmtime's
`wasm_component_model_more_async_builtins` feature. Each nonempty write
waits for the host completion future. A failed write raises a language error.
The WIT source and
[upstream license](../../vendor/wasi/LICENSE.md) are recorded in the lock; the
Rust adapter and allocator are original code.

Canonical UTF16 buffers live in a separate linear memory. Each argument is copied
into an owned, rooted language string before its canonical buffer is released.
The allocator checks alignment, ownership, memory32 arithmetic and growth failure,
copies the preserved prefix when moving allocations, and reuses freed capacity.
Source cells can retain argument strings across later calls and GC independently
of canonical memory reuse.

For libraries, see [project checks and builds](compiled-aot-projects.md).
Command components use a fixed official world. Published dependency loading
and `--optimize` for command components are unsupported.
