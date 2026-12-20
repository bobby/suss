# Portable transducer import

Fourteen complete pinned declarations and four complete iterator/setup parents
are selected with EPL-1.0 source/license and explicit patches. The Symbol feature
parent and es6-iterable/lazy-seq macros are retained. This target uses the original
`@@iterator` fallback; native Symbol and instance property lookup are not covered
by the retained execution evidence.

The `sequence-functions` group adds the public higher-order functions,
sequence operations and transducer factories after their dependencies.
Its patches expand the pinned definitions in Suss. Stateful transforms
allocate a fresh volatile per reducing function. Partition buffers hold
persistent vectors and clear before invoking the downstream reducer.

The JVM Clojure cases in `tests/oracle/transducer-cases.json` cover
empty inputs, early reduction, completion, repeated traversal, bounded
infinite sequences, multiple input collections and the 31/32/33 element
boundaries. Creating a transduced `sequence` probes for its first output
immediately, which can step several inputs for a filtering transform.
Realizing a chunk takes up to 32 outputs and probes for the next chunk.
The one-argument form preserves an existing lazy sequence.

Run `python3 scripts/oracle.py --check` and
`cargo test --locked -p suss-cli --test cli_portable_data portable_transducers:: -- --test-threads=2`
to check the JVM recordings and execute both Session phases.

JVM Clojure's eduction is `IReduceInit` only, so `reduce` without an init
throws; the Eduction patch makes Suss throw too (#641). The init arity,
`transduce` without an init and `into` with a transducer over an eduction have
cases of their own. This is bounded evidence; it does not establish every
portable collection or reduction contract.

The complete pinned constantly, int-array and object-array dependencies are
retained as `dependency-<line>-<name>.cljs` with explicit patches. The 14 cases
in `tests/oracle/array-initializer-cases.json`, recorded on JVM Clojure, cover
constantly, int-array sizes, sources, fills and short/long sequences, and
object-array sizes and sources, with ordered effects. The ClojureScript-only
two-argument object-array cases were removed in #597; JVM Clojure's object-array
takes one argument. The native comparison is in
`crates/suss-cli/tests/portable_transducers.rs`. Three int-array cases throw on
JVM Clojure, a non-number source or fill, and must throw in Suss too; invalid
sizes are not covered. Suss's two-argument object-array is now untested.

The retained Jank drop_while source/excerpts carry MPL-2.0 and provide separate
primary source provenance. Whole-suite outcomes must retain failures, unknowns and
unexecuted assertions; supplemental cases do not stand in for unexecuted cases.
Issue acceptance criteria and completion evidence are tracked in GitHub.

`python3 scripts/provenance.py` verifies all fourteen whole
pinned declarations, the three complete dependencies, recipe/patch identities,
case-fold-safe paths and the public lazy-seq adaptation of its declaration head and `^{:once true} fn*`
thunk (#660).
`python3 -m unittest discover -s scripts -p test_transducer_provenance.py` contains
six mutation checks and one positive check covering missing/duplicate declarations, case collisions,
changed source with refreshed retained hashes, stale hashes and license changes.
These verify source retention, not native runtime acceptance.
