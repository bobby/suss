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
(#597), and `portable_indexing` checks it in both phases.
The JVM prelude `tests/oracle/preludes/object-arrays.cljc` builds object
arrays for public array operations.

The JVM cases cover `nth`, `indexed?`, `neg?`, search, operand order and
macro shadowing. Bootstrap runs the same corpus.
Array and string seqs support traversal and reduction. Direct indexing of
the underlying array or string remains separate from the seq protocols.
Both arities of `nth` convert the index to a checked signed int before
dispatch. Fractional indices truncate toward zero. Invalid conversions
throw even when a default was supplied.

The Suss cases cover direct calls to `linear-traversal-nth` and `-indexOf`,
protocol implementations, search with a start index and direct linking
when callers rebind `inc`, `dec` or `neg?` (#278).
