# Pinned SDK future lifecycle control

Original Suss test code, MIT OR Apache-2.0, using unmodified wit-bindgen 0.61.1. Six modes exercise normal rendezvous, explicit fallback completion on writer Drop, reader close before write, cancellation before write entry, cancellation of an actually Pending write, and cancellation/retry of an actually Pending read. Outcome fields expose exact u64, scope, mode, fallback invocations and Rust Pending observations for independent Native decoding.

The SDK requires a caller-supplied fallback constructor; this fixture explicitly chooses u64::MAX - 31 and counts its calls. This is not a fabricated successful Source payload or a public Suss endpoint implementation. An actual recorded offline workspace-only lock update creates the lock graph before the locked build. Build/componentization and runtime outcomes retain separate raw evidence; fixture source alone proves none of them. These controls do not measure global endpoint counts or physical destruction.

Rebuild from the repository root:

```sh
python3 tests/fixtures/wit-future-controls/build.py --compiler-root . --guest-target /tmp/suss-future-sdk-guest --output tests/fixtures/wit-future-controls
```
