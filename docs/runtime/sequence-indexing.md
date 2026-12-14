# Sequence indexing and index-search execution

The isolated preparation retains pinned indexed?1606, neg?3086,
linear-traversal-nth1927, nth1947, -indexOf1610 and -lastIndexOf1627.
Explicit source-hash-bound defn patches preserve original algorithms, name
metadata/docstrings/arities and EPL packaging. Checked language errors replace
host Error; in-range string charAt(int n) uses exact UTF-16 numeric indexing;
numeric min/max expansions bind their operands once. Bounded original neg? macro
lowering follows pinned core.cljc1201 less-than-zero comparison. No new runtime
ABI/type/bootstrap-cell or fake indexing implementation.

Unsupported-value str_/type/type->str formatting remains explicitly
uninitialized; other persistent types, full compiled macros and surrounding
collection/release gates remain unfinished. No completed issue/milestone claim.

Commands use shared target/build2, --locked/--test-threads=2, no RUSTFLAGS:

```
python3 scripts/oracle.py --check
cargo test -p suss-cli --test portable_indexing --locked -- --test-threads=2
python3 scripts/core_import.py --check
python3 scripts/provenance.py
python3 scripts/cljs_reviews.py
cargo test --workspace --locked -- --test-threads=2
```

Rebased onto reviewed104 f7e0fca. Next inspect the full baseline and dispatch
independent PR review after opening the indexing PR. Independent PR review/fixes and
exact final reviewed-head CI remain mandatory before readiness; no merges.

Pinned generated core.js confirms indexing helpers inline inc/dec rather than
reading runtime function cells. Original bounded unary arithmetic expansions
follow core.cljc1189/1192, evaluate the operand once and use existing checked
arithmetic. First-class runtime functions remain retained. Three fresh oracle
probes redefine core inc/dec and certify search/nth independence; the original53
certified observations remain unchanged. No upstream macro implementation copied.

Fresh10401 terminal0, /private/tmp/suss-indexing-macro56.log: primary56/native2.
Native99611 terminal output shows2 pass, /private/tmp/suss-indexing-native-final.log.
Python80/import96/setup4/reviews185+880 and diff-check pass. Full75515 running,
/private/tmp/suss-indexing-full.log; no full acceptance claim until terminal.

Full75515 ended101 on two old tests using direct inc/dec calls while asserting
retained function errors. Tests now explicitly capture function values, retaining
all prior effect/error/recovery checks; separate macro arity guards cover inc/dec.
Focused40549 ended0: core_import17/indexing2. Full52953 retry running,
/private/tmp/suss-indexing-full-retry.log. No certified oracle result retargeted.

Required full52953 ended0; inspected /private/tmp/suss-indexing-full-retry.log
through final reader doc tests. Commands: CARGO_TARGET_DIR=/Users/bobby/code/
github/bobby/suss/target CARGO_BUILD_JOBS=2 cargo test --workspace --locked
-- --test-threads=2. All required enabled suites pass, including indexing2/56,
core_import17 and reviewed parent corpora. Existing manual ignores and explicit
diagnostic9passes/7knownfailures remain unchanged. PR105 draft candidate26a7443
opened with independent reviewer review_pr105 dispatched; exact reviewed-head
CI remains mandatory. All root heavy handles terminal; release slot to reviewer
after evidence push. No merges or issue/milestone closures. Next verify reviewer
findings/CI then retained hashing/printing and remaining M2–M9 acceptance.

Independent review preserves complete extracted private defn- source and inventory
visibility; bootstrap runtime Var metadata/privacy enforcement remain unfinished.
The first-class inc/dec functions and new bounded macros remain distinct.

Independent PR105 review found no significant production defect; six additional
fresh-certified observations preserve every original56 and all reviewed parent
corpora. Fresh92436 ended0 with62 exact primary/native3; namespace/phase guards
and typed-error/GC tests pass. Required independent full92345 ended0 through final
doc tests, /private/tmp/suss-pr105-review-full.log; Python80/import96/setup4/
reviews185partial+880unassessed verified. Provisional review fixture failures and
corrections are recorded in [archived execution notes][execution-archive]. Exact final reviewed-head CI remains root's
readiness gate; no merges or acceptance claim for unfinished collection/macros.

[execution-archive]: https://github.com/bobby/suss/blob/915be2fb1b8892b99a830d15bdf8a405e479c5f6/docs/roadmap/handoff.md

## Oracle

`tests/oracle/indexing-cases.json` is recorded on JVM Clojure 1.12.6 by `scripts/oracle.py`
(#597), and `portable_indexing` checks it in both phases. Of its 61 cases, 34 run on the JVM:
`nth` on lists, `Cons`, strings and nil, with defaults and negative, fractional
and out-of-range indexes, and its errors; one-argument `.indexOf` and
`.lastIndexOf`; `indexed?`; `neg?`; lexical shadowing of the indexing macros; and
operand effects, which use atoms. A string's elements are compared with
characters, which are one-unit strings in Suss (design doc §4). The test also
runs the corpus through the bootstrap path. One case is a known failure: `nth`
on a list with a fractional index and a not-found value returns the not-found
value, where JVM Clojure truncates the index (#669).

The other 27 are Suss-only:
- JavaScript arrays and `IndexedSeq`;
- `linear-traversal-nth`, `-indexOf` and the deftype probes over `IIndexed` and
  `ICounted`;
- the two-argument `.indexOf` and `.lastIndexOf`, which take a start index;
- the rebinding probes, which check that core ignores a rebound `inc`, `dec` or
  `neg?`, as direct linking guarantees (#278).
