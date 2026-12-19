# Complete sorted tree collections — authoring checkpoint

This group retains 35 complete pinned ClojureScript declarations at `c4295f303100bbf5afac449242d30bca1126f1a1`. It appends after the rebased 370-form portable import base without changing those forms or extracted bytes. The tree group remains exactly 35 forms; the combined M4 import now has 406 selected forms and 410 generated importer files, including the separately reviewed portable `seqable?` dependency. All new reviews remain in progress. Source authoring is not native acceptance or completion of #18/#19/M4.

Whole forms include tree-map-add/append/remove/replace, TreeMapSeq/cursor construction, ValSeq/vals, TreeMap/TreeSet with every field/protocol/method/arity, all four public factories, take-while with its transducer arity, mk-bound-fn, and both arities of subseq/rsubseq. The public iterator graph includes complete StringIter/ArrayIter/SeqIter, independent INIT/START sentinels, nil-iter's genuine reify, iter dispatch and all three ES6 iterator types/helpers. Existing complete BlackNode/RedNode, balancing/reduction, comparator prerequisites and seven-target IComparable registration remain unchanged.

`provenance.json` binds complete originals, source ranges, hashes and adaptations. `dependency-ledger.json` records exact class fields, protocol markers and method arguments, live dependencies and pending prerequisites. Fifteen complete macro originals and seven full anonymous parents are retained; the shared upstream EPL text and notice remain intact. The two complete TreeMap/TreeSet EMPTY forms are installed in the loader in upstream order; the comparator is captured once, not rebound for every operation. ES6 iterable parents and the full IPrintWithWriter parent are retained but not falsely claimed installed.

The adaptation checker enumerates each whole-form expansion. It preserves recursive rotations/deletion priority, original found-array writes and stored-key replacement, no-op owner identity, original throw behavior, lazy range traversal and actual predicate-function identity membership. Typed calls proven by pinned compiler output use the bounded canonical method adapter; untyped ret/e/tree-map calls, sequence/chunk/destructuring helpers, predicates and bound comparators remain live. The adapter adds IEquiv/-equiv, ILookup/-lookup, IAssociative/-assoc, ISeq/-first, INext/-next and IMapEntry/-val to the previous two pairs, retaining canonical protocol/arity checks and receiver/method capture before argument effects.

Caching-hash reads once, tests nil rather than truthiness, calls the live hash function once and writes only after success. The complete doseq expansion keeps both chunked and nonchunked branches and the original TreeSet pair-destructuring callback behavior; its `.forEach` callers are JavaScript surface that no case tests, and they go with #437. No public comparison recursion or five-target IComparable substitute is introduced.

## Oracle

`tests/oracle/sorted-tree-cases.json` holds 130 cases that `scripts/oracle.py`
records on JVM Clojure 1.12.6 (#597); `portable_sorted_tree_collections` checks
them in both phases. They cover constructors and insertion orders, odd and
duplicate arguments, equivalent stored keys, nil and false values, deletion,
lookup and invocation, both comparator conventions, cursor and value sequences,
both range arities, lazy and transducer `take-while`, metadata, operand
order, and hashing and equality against the unsorted collections. An atom in `tests/oracle/preludes/sorted-tree.cljc` records effects.

The `-sorted-seq-from` and `iter`, `seq-iter` and `nil-iter` cases are
Suss-only: these are ClojureScript functions that Suss keeps and JVM Clojure
lacks. Both sorted map constructors check for a value before inserting
each key. An odd argument count after the comparator throws a catchable
error naming the unpaired key. The corpus checks one-argument set invocation
and the accepted shapes for map entries. The cases that rebound a core var and expected core
to see it are gone, since Suss core is direct-linked, as JVM Clojure's is
(#278). So are the JavaScript `.forEach` cases.

The structural test of update sharing reads its expected node shapes from
`tests/oracle/fixtures/sorted-tree-sharing.json`.
