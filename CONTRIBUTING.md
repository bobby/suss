# Contributing to Suss

Thank you for your interest in contributing to Suss!

Before changing architecture or compiler boundaries, please read:
- [AGENTS.md](AGENTS.md) — workflow, testing, PR discipline, and repository rules
- [Accepted design specification](docs/design/suss-0.3.1.md)
- [ADR-0006: Where Suss behavior belongs](docs/adr/0006-implementation-boundaries.md) — how Suss, Rust, and handwritten Wasm share a feature
- [ROADMAP.md](ROADMAP.md) and [GitHub Milestones](https://github.com/bobby/suss/milestones)

## Development Setup

Rust 1.96+ (edition 2024) is required; always use the checked-in `Cargo.lock`.
Initialize the pinned ClojureScript reference submodule if you are working on core compatibility or running inventory checks:

```sh
git submodule update --init clojurescript
```

The native CLI embeds Wasmtime. A JVM is **not** required to build or run Suss; JVM Clojure 1.12.6 and Node are development-only oracles for compatibility verification.

## Common Commands

```sh
# Evaluate an expression or start the REPL from source
cargo run -p suss-cli -- -e '(+ 1 2 3)'
cargo run -p suss-cli -- --help

# Run a single integration test module first (fast feedback)
cargo test --locked -p suss-compile --test pipeline portable_pipeline:: -- --test-threads=2

# Full workspace baseline (do not set RUSTFLAGS)
cargo test --workspace --locked -- --test-threads=2

# Inventory and Python verification checks
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/cljs_inventory.py --check
```

Integration tests run in consolidated suite binaries (see `[[test]]` entries in each crate's `Cargo.toml`). Add new integration test modules to an existing suite root.

## Pull Request Guidelines

- Open a Draft PR early with `Refs #N` while work is in progress; switch to `Closes #N` once all acceptance criteria pass.
- Add focused regressions for semantic bugs and preserve source evaluation order.
- Record source provenance and upstream EPL licenses when porting core forms (see [docs/compatibility/CORE-IMPORT.md](docs/compatibility/CORE-IMPORT.md)).
- Never commit archives, raw logs, captures, or files larger than 1 MB (enforced by CI `guardrails`).
