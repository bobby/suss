# Community & Contributing

Suss is an open-source project and welcomes bug reports, compatibility regressions, WIT/WASI examples, and compiler contributions.

## Where to Connect

- **Clojurians Slack:** Chat in [#suss](https://clojurians.slack.com/archives/C0D10QGERBL). If you are not a member yet, [join Clojurians](https://clojurians.net) first.
- **GitHub Discussions:** Ask questions, share what you're building, and follow announcements on [github.com/bobby/suss/discussions](https://github.com/bobby/suss/discussions).
- **Bug Reports:** File minimal, reproducible issues using the [Bug Report template](https://github.com/bobby/suss/issues/new/choose).

## Contributing

See [`CONTRIBUTING.md`](https://github.com/bobby/suss/blob/main/CONTRIBUTING.md) and [`AGENTS.md`](https://github.com/bobby/suss/blob/main/AGENTS.md) in the repository for:

- Setting up the Rust edition 2024 toolchain and pinned `clojurescript` reference submodule.
- Running focused tests and the full workspace baseline (`cargo test --workspace --locked -- --test-threads=2`).
- Following [ADR-0006](https://github.com/bobby/suss/blob/main/docs/adr/0006-implementation-boundaries.md) on where Suss, Rust, and Wasm behavior belongs.
- Recording upstream EPL provenance when porting core forms.
