# Working on Suss

Read [the accepted design](docs/design/suss-0.3.1.md),
[GitHub milestones](https://github.com/bobby/suss/milestones),
[compatibility inventory](docs/compatibility/README.md) before changing architecture.

Follow [ADR-0006](docs/adr/0006-implementation-boundaries.md) when choosing
where behavior belongs. Keep language behavior in Suss, compiler logic in
Rust and direct Wasm emission limited to low-level primitives and ABI glue.
Obtain explicit repository-owner approval before implementing a new or wider
exception. Link the decision on the issue or PR. During independent review,
verify the approved scope, fallback or failure path, evidence and removal trigger.

* Suss is a well-behaved Clojure. Clojure semantics and the vendored jank
  clojure-test-suite are the behavior oracle. Pinned ClojureScript is an
  implementation reference for porting core and for the design's platform
  choices (UTF-16 strings), not an oracle for its implementation details such
  as hash caching, built-in internals or object identity of compiler data. See
  the 2026-10-25 design decision.
* Numbers follow Clojure, not ClojureScript: longs, doubles, BigInts, ratios and
  BigDecimals (2026-11-06 design decision,
  [ADR-0003](docs/adr/0003-clojure-numeric-tower.md)). The binary64
  implementation is a known gap; don't cite ClojureScript recordings of numeric
  behavior as expected values.
* The current compiler is a prototype. Do not infer support from old comments or
  an encoding-only test; validate and execute the relevant artifact.
* Keep behavior, tests, inventory and evidence aligned. Never replace unknown
  results with success, hide failures with blanket skips, or claim milestones
  complete without their acceptance tests.
* Add focused regressions for semantic bugs. Preserve source evaluation order.
* Record source provenance and upstream licenses when porting core forms.
* Do not set RUSTFLAGS in commands; the developer environment manages it.
* Use `cargo test --workspace --locked -- --test-threads=2` for the full baseline.
  Run focused tests first. Shared Wasmtime engines and lean test profiles keep
  local resource use bounded. Do not delete unrelated files to make disk space.
* Open Draft PRs early to publish meaningful progress before an issue is fully
  addressed. Link them with `Refs #N` while acceptance criteria remain unmet.
  Push subsequent work to the appropriate existing draft until it fully resolves
  one or more issues, keeping its description and evidence current.
* Before reviewing a draft for promotion, satisfy all acceptance criteria for at
  least one issue and add its `Closes #N` reference. Then dispatch an independent
  subagent review, push fixes to the same PR and require passing final-head CI
  before marking it ready for review. Partial progress may additionally `Refs`
  umbrella issues. Do not merge PRs without a later explicit user instruction.
* Split broad work into bounded issues with meaningful acceptance criteria.
  Do not weaken criteria or create bookkeeping-only issues merely to satisfy
  the requirement to resolve an issue before promoting a draft.
* No Java dependency in shipped code. JVM/Node may be development test oracles.
* Completion state lives only in GitHub milestones and issues. Do not record
  milestone or work-package status in repository files. Post progress, evidence
  and the next unblocked task as comments on the relevant issue; close an issue
  only when its acceptance criteria pass.
* Each work package is one GitHub issue in its milestone, created with the
  [work package form](.github/ISSUE_TEMPLATE/work-package.yml). Its title starts
  with an ID such as `[M3-05]`; never renumber or reuse an ID. Commands it lists
  for planned suites are acceptance targets, not existing scripts.
* Keep supported commands and limitations in the relevant runtime/example docs.
  Keep progress, dependencies and next work on GitHub issues and PRs. Temporary
  agent/session notes belong in ignored local files; do not maintain a shared
  execution diary.
* Evidence is a short summary in the PR or issue: the commands, revisions and
  outcomes. Never commit archives, raw logs, captures or transcripts, and never
  add a file over 1 MB; CI rejects them. Attach raw output as a CI artifact or
  keep it local.
* A new compatibility check is a data case in an existing corpus and test, not
  a new script, shell driver or test binary.
* Add no new top-level `portable_*.rs` modules; new compiler code goes under
  `portable/`. Split a module past about 1,000 lines in the change that grows it.

Existing crates: `suss-core` (forms), `suss-reader`, `suss-compile`, `suss-cli`.
The tree-walking macro evaluator and prototype expression route are removed;
all compilation uses the compiled Macro/Runtime pipeline and the shipped bootstrap.
