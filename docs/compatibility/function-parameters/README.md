# Portable function parameter lowering — authoring checkpoint

This implements the pinned `maybe-destructured`/`destructure` binding graph at the
compiler's bootstrap `fn` boundary, including named/multiple/variadic signatures
and method entry. Primitive `fn*` retains its symbol-only parameter contract.
Each pattern receives a hygienic raw argument. An inner sequential `let*` performs
extraction inside the existing method recurrence loop, so `recur` replaces raw
arguments and executes extraction again. Captures remain genuine compiler bindings.

Vector patterns retain nested extraction, missing `nth` defaults, rest via
`seq`/`first`/`next`, the pinned advancement-before-nested-extraction order, `:as`
and empty-tail nil. Map patterns retain sequence normalization, alias binding,
nested patterns, qualified keyword and symbol keys, unqualified string keys, unqualified local identities and eager
`get` defaults even when a key exists. Map field lookup captures the original `get` implementation to
match Clojure's inline lookup. See the [checked binding and selector
reference](../../runtime/checked-destructuring.md) for directives, JVM
versions, examples and attribution. Syntax map planning retains array-map promotion, HAMT encounter
order, stable hash collisions and persistent ordering after removals. Numeric
syntax data uses the accepted binary64 portable contract.

The five complete macro parent forms, reader contexts, hashes and upstream EPL
notice are retained here. This is Rust source-aware binding lowering, not a claim
that the retained guest macro graph now executes. Existing pre/post-condition,
general `let`/`loop` pattern lowering and full nominal/reify implementation remain
separate compiler dependencies.

Six whole runtime prerequisites are appended after all 350 existing selections:
`LITE_MODE`, `to-array`, `--destructure-map`, `reverse`, `vector`, `some`.
`--destructure-map` preserves both branches, including odd/trailing-map sequence
normalization; it is not replaced with `apply hash-map`. The pinned default mode
is false. Full ObjMap/Closure build-time LITE_MODE override remains pending.
`reverse` keeps reversible and reducing paths; `vector` keeps the actual IndexedSeq
fast path/fromArray alias flag and vec fallback; `some` returns the first truthy
predicate value, without Booleanizing it. Its exact when-let is expanded through
one temporary/when/inner-let. To-array retains every operation, adapting immutable
nil? and the exact canonical `. ary push` spelling to `.push ary`.

## Author checks

- `tests/oracle/function-parameter-cases.json` is recorded on JVM Clojure by
  `scripts/oracle.py` since #597, and `portable_function_parameters.rs` checks
  it in both phases after GC. The `set!` cases on core vars are replaced by
  `with-redefs` cases; known failures are #631 (core specs) and #632 (inline
  `get`). The earlier ClojureScript runner and its 39 pinned observations are
  deleted.
- `python3 -B scripts/core_import.py --check`: 360 import files verified.
- `python3 -B scripts/provenance.py`: five whole parents.
- `python3 -B scripts/provenance.py`: six exact
  whole runtime adaptations.
- `python3 -B -m unittest discover -s scripts -p 'test_*.py'`: 269 passed, 21.278s.
- Rustfmt parsed/formatted the new Rust modules/tests; `git diff --check` passed.

The corpus includes >8 promotion, nested vector/map pattern key order, symbol
hash collisions and reversed insertion, removals, 24-key promotion, nonselected
eager-default throws, recurrence, `with-redefs` of `nth`, `get`, `first` and
`next` (including `next` before nested extraction), and captured defaults. Each
case's printed value is compared with JVM Clojure's after GC in both phases; a
separate sole-host callable test retains captured vectors and invokes it
repeatedly across GC. Qualified `:strs` and `:or` keys that are patterns are
ClojureScript-only forms that Clojure's core specs reject (#631).

## Retained diagnostics and limits

The parent compiled an isolated authoring snapshot successfully, then advanced the
complete bootstrap through real dependency failures: reverse, vector, some,
canonical dot spelling and when-let. These failed runs are retained, not passes.
After complete dependency adaptations, isolated bootstrap generation exited zero.
The 30-case isolated native gate passed two tests; a later 39-case snapshot passed
two tests in 8.05s. Their exact source hash receipts are retained. They certify
those snapshots only, not this final authoring projection.

The 39-case compiler-library diagnostic was 91 passed/2 failed: the new structural
HIR fixture lacked the canonical Keyword cell, and an older-base sparse fixture
still used dense constructor sizes. Applying the already published sparse fixture
repair and a Keyword declaration produced 92 passed/1 failed, exposing the missing
PersistentVector structural setup. The final authored fixture declares genuine
canonical Keyword/PersistentVector/PersistentArrayMap source cells and inspects the
real method-body Do wrapper before the inner Let. It supplies no fake class body.
The parent rejected a mixed latest-module copy when its production projection
changed; that attempt is not claimed as execution of the final source.

All four author checkout bootstrap files are unchanged and stale. The published
06ac runtime/fixture repairs must be inherited during final integration; this
checkpoint does not edit or weaken the older sparse test. No author Cargo,
bootstrap build or push occurred. Independent review, final-head compiler/native
execution, bootstrap reproduction, unchanged full baseline and CI remain required.
This is a prerequisite for Refs #18/#19, not record/reify or M4 completion.
The next source group is genuine retained reify plus nil-iter, including the
empty-HAMT iterator path; no replacement class or protocol subset.

A coherent later snapshot passed bootstrap and the 39-case native gate (two tests,
8.13s), but compilerlib remained 92 passed/1 failed: the structural assertion
expected a bare GeneralFunction rather than the actual callable-signature
publication Let. The follow-up now inspects the genuine owner's GeneralFunction,
asserts its self name and sole method, retains exact raw arity two, and retains
Do->Let inside the recurrence Loop. Production lowering is unchanged; the corrected
structural assertion still needs its own execution. Coherent logs/receipt retained.
