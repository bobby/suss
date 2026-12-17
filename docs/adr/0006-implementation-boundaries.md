---
id: ADR-0006
title: Where Suss behavior belongs
status: accepted
date: 2026-12-16
issue: 725
milestone: 16
---

# ADR-0006 — Where Suss behavior belongs

**Accepted 2026-12-16.** The repository owner approved these boundaries and
the exception process in the [decision recorded in #725](https://github.com/bobby/suss/issues/725).
Each new or wider exception requires separate approval.

The [accepted design](../design/suss-0.3.1.md), especially sections 3–9, defines
observable behavior. This ADR concerns implementation placement. Changes to the
language contract still require a dated design decision.

## Choose the owner of a change

| Question | Owner | Examples |
| --- | --- | --- |
| What should a program observe? | Suss core or standard library | Collection behavior, exception data, future settlement, scheduling and stream policy |
| What can the compiler prove or generate? | Rust compiler | Name resolution, analysis, lowering, representation choices, guards and WIT adapter generation |
| What requires direct access to the machine or host? | Narrow primitives and ABI glue | WasmGC layout, boxing, typed calls, raw continuation storage, canonical memory and host callbacks |

Start with a public example and its expected result, effects or diagnostic.
Use JVM Clojure and the vendored suite for Clojure behavior. Apply the design
for platform choices. Keep imported forms and adaptations in the
[core import recipe](../compatibility/CORE-IMPORT.md) with provenance and
licenses. Use the shared compiled Macro and Runtime pipeline.

When Suss needs a missing operation, expose the smallest useful primitive.
Keep the caller's decisions in Suss. Use the existing
[leaf registry](../../crates/suss-compile/src/runtime_abi/leaves.rs) for
operations it supports. A [Suss function exported to Wasm](../../crates/suss-compile/src/portable/stdlib/exceptions.sus)
can satisfy an ABI entry point. An export name alone says nothing about which
language should implement the function.

For example, adding a stream operation can involve all three layers. Suss
decides when a waiting reader resumes. Rust resolves the WIT payload and
generates its adapter. The adapter moves bytes and calls the host. A reviewer
should be able to find the resumption rule in one place.

## Why we keep these boundaries

* **Preserve a general path while optimizing a measured case.** The
  [M15 transient map experiment](../../results/m15-transient-map-20261120/README.md)
  measured about 12.0 million user instructions per construction on its
  baseline and 4.0 million with bitmap promotion. The
  [guarded edit](../../crates/suss-compile/src/runtime_abi/transient_maps.rs)
  checks eligibility before writes. Suss handles collisions, copy-on-write
  and unsupported keys. Replaying operands after a failed guard would change
  program behavior. See also [the calling convention](0004-calling-convention.md).
* **Keep policy readable even when it has a cost.** The
  [M16 scheduler comparison](https://github.com/bobby/suss/pull/700)
  measured up to 1.473× the dynamic operators across ten sampled turns.
  [Suss](../../crates/suss-compile/src/portable/stdlib/scheduler.sus) owns
  future transitions and stream behavior. Rust retains continuation layout
  checks and the component wake callback. Different workloads and metrics
  need their own budgets.
* **Simplify emission without changing semantics.** Separating
  [runtime assembly](../../crates/suss-compile/src/runtime_abi/assembly.rs)
  from registration, layout and dispatch preserved the
  [runtime bytes](https://github.com/bobby/suss/pull/715). The
  [runtime placement analysis](https://github.com/bobby/suss/issues/603#issuecomment-7715636079)
  explains why GC access and bounded numeric kernels have different homes.
  Its 1.2× screening criterion applied to that investigation only.

## Exception process

Routine lowering, existing ABI maintenance, primitive storage operations and
refactors that preserve the boundary follow normal review. Obtain explicit
repository-owner approval **before implementing** any of the following changes.

* Introduce language policy in Rust or handwritten Wasm.
* Duplicate a general Suss operation in a specialized runtime path.
* Expand the inputs, effects or lifetime covered by an existing exception.

If placement is unclear, describe the boundary on the issue first.
Independent work can continue.

1. **Propose the smallest exception on the issue.** Name the operation,
   affected paths and inputs, the Suss alternative and the constraint it
   cannot meet. For performance, give a reproducible baseline, workload,
   metric and target. For a platform or bootstrap constraint, give a minimal
   reproducer or the relevant ABI requirement. Define the fallback or failure
   path and a concrete condition for removal or reconsideration.
2. **Obtain explicit repository-owner approval for that scope.** Link the
   owner's written decision on the issue or PR. A bounded experiment may be
   authorized separately. Approval to measure does not authorize shipping.
   Prior examples, silence, passing CI, agent review and an ordinary merge
   do not grant an exception. Return for approval if the scope changes.
3. **Keep the exception auditable.** Place a short rationale and a permanent
   link to the approval beside the guard or primitive. In the PR, identify
   the general implementation, the exact guard and the fallback. Link the
   decision, measurements and removal trigger. Keep raw evidence out of Git.
4. **Verify before promotion.** Execute the affected artifact. Cover successful
   and rejected inputs, including the fallback, evaluation order and effects.
   Check traps, GC, ownership and cancellation where relevant. For performance
   claims compare both paths with the baseline under the same toolchain and
   workload. If the agreed target fails, retain the general path and revisit
   the decision. Independent review checks scope and evidence alongside the
   usual acceptance and CI requirements.

Existing implementations keep their current scope. Revisit an exception when
its removal condition occurs or its assumptions change. Remove obsolete paths
and their code references together. Keep the decision history on GitHub.

### Exception request template

- **Operation and scope** — Which inputs, effects and modules would change?
- **Constraint** — Which Suss implementation was considered? What evidence rules it out?
- **Boundary** — What remains in Suss? When does the guard decline, and what happens next?
- **Verification** — Which executed cases, baseline and target establish acceptance?
- **Revisit** — What would let us retire this implementation?
- **Decision** — Link the owner's explicit approval and its precise scope.
