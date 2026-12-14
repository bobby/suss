# Retained sequence iteration and reversal

Current #230 follow-up: Array length assignment is supported. The unchanged
`iterator-array-shrink` pinned fixture expects Boolean false; its native test now
checks that exact result after GC. The original59 shared observations, wrong-rseq
arity error, retained iterator/reverse handles and subsequent growth assertions
remain unchanged. Native execution of this correction is pending while the frozen
7f71 baseline runs. Historical rejection evidence below is retained as historical,
not current behavior or a newly passing observation.

The canonical import selects complete pinned IndexedSeqIterator1644 and RSeq1768
type forms, preserving every upstream Object/protocol method and mutable field.
It also retains reversible?3356 and rseq3361 with explicit source-hash-bound defn
patches preserving name metadata/docstrings/arity and dispatch algorithms. Original
extracted source, patch hashes and EPL notices/packaging reproduce from
c4295f303100bbf5afac449242d30bca1126f1a1. Import86/artifacts90 and176 partial/
889 unassessed remain bounded evidence, not compatibility completion.

IndexedSeqIterator reads live underlying array/string values with a mutable offset.
It checks current length on hasNext, advances after next and supplies exact UTF-16
units. Separate iterator objects have independent offsets. RSeq carries the
indexed collection, fixed reverse offset and metadata; its retained methods now
execute source equality and reduction over live indexed values. It shares storage,
clears tail metadata as upstream requires, retains metadata on cloning and stops
reduction on Reduced. rseq preserves direct protocol dispatch and returns nil for
an empty IndexedSeq. RSeq itself is not IReversible. No runtime intrinsic algorithm,
shared ABI/type/bootstrap-cell change or fake dependency is introduced.

The corpus (see Oracle below) covers actual iterator
methods, offset/exhaustion, array growth/current values, UTF-16/nil/false values,
independent offsets, Object-method operand effects, direct iterator reduction,
RSeq fields/order/count/metadata/tails/cloning, cross-sequence nested equality,
source reduction/early termination, live indexed storage and captured reverse count.
Two native tests additionally retain objects across fragments/GC and check typed
errors, unchanged array storage and recovery before subsequent growth/read calls.

## Historical named-property boundary before Array length support

The earlier adapter supported length reads and rejected writes. The exact pinned
shrink probe was retained in tests/oracle/iteration-length-boundary.json and
certified false in the reference, while the historical native test required a
language error and recovery. Those outcomes document the earlier implementation;
they do not justify a current rejection or count as current reference parity.
Both primary corpora and their expected values remain unchanged. The current
follow-up above replaces that obsolete native expectation with an exact Boolean
observation, pending execution on the repaired head.

Initial fresh47858 ended101: all53 original primary values matched, then native
failed at the length-write boundary. Moved that exact probe to the separate explicit
boundary catalog; the other52 source/expected objects remain unchanged. Fresh8957
certified52 shared and1 boundary primary values, then failed one new native guard
that wrongly expected Object single-fixed-method extras to raise arity error.
Existing pinned Object semantics intentionally evaluate and ignore extras. Removed
that provisional error expectation and added an exact primary/native operand-effect
probe instead. Final26590 ended0 with53 shared matches,1 separate primary boundary
match and native2. Logs preserve both failures; no certified expected value changed.

Pending public/ordered hashing, printing and index-search helpers remain
uninitialized; invoking those methods does not silently succeed. Generic reverse,
vector/sorted collection reversal, complete lazy/chunked/transducer behavior,
compiled macros and host ES6 iteration remain unfinished. This port does not
certify those methods or close an issue/milestone.

Commands use shared target/build2, --locked/--test-threads=2, no RUSTFLAGS:

```
python3 scripts/oracle.py --check
cargo test -p suss-cli --test portable_iteration --locked -- --test-threads=2
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/core_import.py --check
python3 scripts/provenance.py
python3 scripts/cljs_reviews.py
cargo test --workspace --locked -- --test-threads=2
```

Next close public/ordered hashing and printing/index-search dependencies while
implementing remaining persistent types and compiled macro/release acceptance.

## Independent PR104 review

Reviewed candidate1d4cbf0379510bd551ced43914d36ad2801edace against reviewed
PR103 basee11771eb368a75b559a31a90a8737440a12a4a66 in isolated
/private/tmp/suss-review-pr104 with the actual detached pinned upstream. Complete
retained type methods, defn adaptations, source hashes/EPL, public dispatch, mutable
offsets, storage sharing, metadata and source Reduced behavior were inspected.
No significant production defect was identified in this bounded source slice.
The separate named length-write boundary is faithful to the explicit unsupported
host-property adapter; it does not justify excluding a portable core declaration.

Independent fresh61992 ended0 with all original53 shared matches and the separate
exact boundary/native2. Six review probes add exhausted offset advancement, UTF-16
starting offset, direct IReversible dispatch, clone storage/metadata sharing, live
reverse tails and Reduced avoiding subsequent indexed reads. Fresh12322 ended0
with59 shared matches and1 separate primary boundary/native2, log
/private/tmp/suss-pr104-review-oracle59.log. All original53 source/expectation
objects, boundary text and parent corpora are unchanged. Python80/import90/
licensed setup4/reviews176+889 and diff-check pass. No certified expectation was
retargeted and no failure was skipped.

Independent full30823 ended0; inspected /private/tmp/suss-pr104-review-full.log
through final reader doc tests. Required command: CARGO_TARGET_DIR=/Users/bobby/
code/github/bobby/suss/target CARGO_BUILD_JOBS=2 cargo test --workspace --locked
-- --test-threads=2. All enabled required suites pass, including iteration2/59,
parent sequence6/137, reduction2/65, control3/81, HIR if-let1, closure14 and ABI41.
Existing manual ignored tests and explicit diagnostic9passing/7knownfailures
remain unchanged. All reviewer handles61992/12322/30823 terminal; reviewer
releases heavy slot after committing/pushing review tests and evidence. Root
must verify successful exact reviewed-head CI before readiness. No merge or
issue/milestone closure; M2–M9 acceptance remains incomplete.

## Oracle

`tests/oracle/iteration-cases.json` is recorded on JVM Clojure 1.12.6 by `scripts/oracle.py`
(#597), and `portable_iteration` checks it in both phases. Of its 67 cases, 14 run on the JVM:
`reversible?` and public `rseq` on vectors and sorted collections, covering order,
equality, empty collections, tails, count, reduction with and without `reduced`,
metadata, `conj`, `empty`, and the errors for strings and lists. Two are known
failures with one cause (#670): a string's seq, and the seq of a vector of up to
32 elements, are ClojureScript's reversible `IndexedSeq`; JVM Clojure's string
and vector seqs aren't reversible.

The other 53 are Suss-only. They probe ClojureScript's `IndexedSeq`, `RSeq` and
`IndexedSeqIterator` over JavaScript arrays and strings, which Suss keeps. Six of
them construct those types directly and evaluate as core.
