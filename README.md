# Suss

Suss is an experimental Clojure dialect compiling to WebAssembly, named after
Julie and Gerald Jay Sussman. It targets **Clojure** semantics, porting
ClojureScript's portable core, for WASI 0.3.1 commands, WIT libraries and browser
ES modules.

The current compiler is a prototype. It does not yet implement that target:
WIT support is partial, the persistent compiled REPL is incomplete, and the core library has
known semantic gaps. See the [accepted specification](docs/design/suss-0.3.1.md),
[roadmap](ROADMAP.md) (status in [milestones](https://github.com/bobby/suss/milestones)), [compatibility inventory](docs/compatibility/README.md)
and [historical run results](results/). Current progress and next work live
on the relevant [GitHub issues](https://github.com/bobby/suss/issues).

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
