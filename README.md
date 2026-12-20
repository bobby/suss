# Suss

Suss is an experimental Clojure dialect compiling to WebAssembly, named after
Julie and Gerald Jay Sussman. It targets **Clojure** semantics, porting
ClojureScript's portable core, for WASI 0.3.1 commands, WIT libraries and browser
ES modules.

The native compiler targets Wasmtime. The
[compiled REPL](docs/runtime/compiled-repl.md) keeps definitions across inputs.
The [core subset](docs/compatibility/README.md) includes persistent collections
and has known semantic gaps. See the [accepted specification](docs/design/suss-0.3.1.md)
and [roadmap](ROADMAP.md) for the broader design. Current work lives in
[GitHub milestones](https://github.com/bobby/suss/milestones).

## Run a WASI command

Build with `cargo build --locked -p suss-cli` and put `target/debug` on your
path. In a fresh directory, save this as `src/app/core.sus`.

```clojure
(ns app.core)

(defn -main [name]
  (println "Hello" name))
```

```sh
suss doctor
suss -m app.core Ada
suss compile -m app.core -o app.wasm
suss run app.wasm Ada
```

Both invocations print `Hello Ada`. Normal completion succeeds. See
[command arguments, status and output](docs/runtime/compiled-official-command.md)
for explicit exit codes and [printing](docs/runtime/printing.md) for redirection.

For a [WIT library](docs/runtime/compiled-aot-projects.md), use `suss check`
in the project directory to validate the configured worlds and export mappings.
The [clock example](examples/wasi/clock/) awaits a timer. The
[WASI examples](examples/wasi/README.md) cover read-only files, loopback
sockets and in-process HTTP. Host grants are explicit. The native reference
host lacks the optional timezone interface. See the
[WIT value conventions](docs/runtime/wit-values.md),
[stream limits](docs/runtime/wit-streams.md) and
[compiler memory limits](docs/runtime/compiler-memory.md).

## Development

Initialize the pinned ClojureScript reference with `git submodule update --init
clojurescript`. Rust edition 2024 is required; use the checked-in Cargo.lock.

```sh
cargo run -p suss-cli -- -e '(+ 1 2 3)'
cargo run -p suss-cli -- --help
cargo test --workspace --locked -- --test-threads=2
python3 scripts/cljs_inventory.py --check
```

Integration tests run in suites. To run one module, use its name as a
filter, for example `cargo test --locked -p suss-compile --test pipeline
portable_pipeline:: -- --test-threads=2`. The `[[test]]` entries in each
crate's Cargo.toml identify suite roots. Add new modules to a suite root.
The shard tests check that each integration source belongs to one suite.

The native CLI embeds Wasmtime. External `wasmtime` and `wasm-tools` are useful
for artifact inspection. A JVM is not required to build or run Suss. Development-only
oracles may use Java (JVM Clojure and the ClojureScript compiler) and Node.

The core compiler and Rust source use the repository license. The ClojureScript
reference and any future imported forms retain their upstream EPL notices.
Contributors and coding agents should read [AGENTS.md](AGENTS.md).
[ADR-0006](docs/adr/0006-implementation-boundaries.md) explains how Suss,
Rust and Wasm share a feature and when to obtain explicit owner approval
before implementing an exception.

The [bootstrap core import](docs/compatibility/CORE-IMPORT.md) packages its
ClojureScript-derived source and byte-preserved EPL notices/licenses separately.
See the [migration examples](docs/runtime/core-migration.md) and
[compatibility report commands](docs/compatibility/CORE-IMPORT.md#reproduce-the-compatibility-report)
for portable APIs, host exclusions and the full verification gate.
