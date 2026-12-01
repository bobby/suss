# Existing interface engine async-feature repair

All ten existing interface-import tests pass, with zero failures/ignores/filters, in 241.108s. All 4354 captured inputs, HEAD and prerequisites stayed unchanged. The async export makes twenty exact nested-data calls and checked collections; the other nine controls retain their original assertions.

The only test change enables Wasmtime's `more_async_builtins` feature in this target's engine. The standalone async route emits `subtask.cancel`, and the actual preceding CI run failed to parse that component before runtime. The failed job log and exact source remain separately retained in `../ordinary-interface-engine-ci-regression/`. All compiler source inputs match published 776c93471854d51ccc52bb2cb6846f1c8be7029e; no compiler behavior changed. No component byte-identity claim is made because this helper does not retain output blobs. Full final-head CI and independent review remain separate gates.
