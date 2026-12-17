# Architecture decision proposals

Proposals do not change the [accepted design](../design/suss-0.3.1.md) or certify
implementation. Accepted ADRs record scoped decisions and their evidence;
changes to the language contract require a dated design decision and aligned
roadmap, compatibility contracts, and executing evidence. Machine-readable
metadata for each ADR lives in its Markdown YAML frontmatter; issue and
milestone state lives in GitHub.

| ID | Proposal | Status |
| --- | --- | --- |
| ADR-0001 | [Nominal results and options, explicit absence, and panic](0001-result-option-and-panic.md) | Rejected 2026-12-17 ([#731](https://github.com/bobby/suss/issues/731)) |
| ADR-0002 | [Defer MLIR compiler adoption after the bounded evaluation](0002-defer-mlir-adoption.md) | Accepted — defer adoption |
| ADR-0003 | [Clojure's numeric tower](0003-clojure-numeric-tower.md) | Accepted 2026-11-06 |
| ADR-0004 | [Calling convention](0004-calling-convention.md) | Accepted 2026-11-10 |
| ADR-0005 | [Whole-component Binaryen optimization of AOT builds](0005-binaryen.md) | Accepted |
| ADR-0006 | [Where Suss behavior belongs](0006-implementation-boundaries.md) | Accepted 2026-12-16 |

## ADR-0001 work tracking (closed)

[ADR-0001](0001-result-option-and-panic.md) was **rejected on 2026-12-17**
([#731](https://github.com/bobby/suss/issues/731)); Suss retains Clojure's
`nil` and exception semantics. Its [dedicated milestone](https://github.com/bobby/suss/milestone/11)
and the `ADR1-*` tracking issues (`#50`–`#57`) are closed as not planned
and retained below for historical reference only.

| ID | Work package | Dependencies |
| --- | --- | --- |
| ADR1-01 | [Decide tactical and strategic adoption](https://github.com/bobby/suss/issues/50) | None |
| ADR1-02 | [Specify types, propagation, and migration](https://github.com/bobby/suss/issues/51) | ADR1-01 |
| ADR1-03 | [Implement nominal types and error inspection](https://github.com/bobby/suss/issues/52) | ADR1-02 |
| ADR1-04 | [Adopt nominal WIT types and compatibility adapters](https://github.com/bobby/suss/issues/53) | ADR1-03 |
| ADR1-05 | [Implement matching and lexical propagation](https://github.com/bobby/suss/issues/54) | ADR1-03 |
| ADR1-06 | [Implement panic, cleanup, and async supervision](https://github.com/bobby/suss/issues/55) | ADR1-02, ADR1-03 |
| ADR1-07 | [Migrate native core from nil and throw/catch](https://github.com/bobby/suss/issues/56) | ADR1-04, ADR1-05, ADR1-06 |
| ADR1-08 | [Audit adoption and publish migration evidence](https://github.com/bobby/suss/issues/57) | ADR1-04, ADR1-05, ADR1-06, ADR1-07 |
