# Full portable lazy map and filter source

Suss retains the pinned ClojureScript `map` and `filter` declarations
and their `ChunkBuffer` dependency. JVM Clojure supplies the expected
demand, chunking and reduction behavior.

The upstream pin is `c4295f303100bbf5afac449242d30bca1126f1a1`. Originals,
notices, source hashes, ranges, patches and adapted hashes are reproduced by
`docs/compatibility/core-import.json` and `runtime/core-import/manifest.json`.
All existing main selections stay unchanged and ordered. EPL-1.0 notices and
upstream license files are included with the extracted library.

| Declaration | Pinned lines | Retained contract |
| --- | --- | --- |
| ChunkBuffer | 3673–3685 | Both mutable fields, Object add/chunk and ICounted; write before end increment, storage captured before clearing |
| chunk-buffer | 3687–3688 | Capacity forwarded to the existing owned-array construction adapter |
| chunk-append | 3800–3801 | Live nominal add dispatch |
| chunk | 3803–3804 | Live nominal chunk dispatch |
| map | 4902–4947 | Transducer and all lazy/multiple-input arities, complete chunked/nonchunked branches and named variadic step recursion |
| filter | 5370–5397 | Transducer and lazy arities, chunked/nonchunked branches, second indexed read after the predicate |

`ChunkBuffer` is extracted unchanged. Five hash-bound patches expand `defn` to
`def`/`fn`, preserving documentation and every signature/body. `lazy-seq` becomes
the owned pinned `LazySeq` constructor with a deferred `^{:once true} fn*`. `when-let` uses a
once-only temporary and conditional inner binding. `dotimes` retains its pinned
once-only bound, loop, ordered body and qualified comparison/increment expansion.
Map's single shorthand `#(apply f %)` becomes an explicit one-parameter `fn*`
that captures `f` and retains live `apply`. These explicit adaptations establish
neither general reader shorthand support nor full upstream macro compilation.
No collection branch or transducer reducer arity is omitted.

## Shared executing reference cases

The JVM cases in `tests/oracle/lazy-transformation-cases.json` check demand
on both sides of chunk boundaries. Vectors of length 31 and 32 have a single
chunk. Lengths 33, 64 and 65 require further chunks. The tests cover empty/nonchunked inputs, nil/false values, shortest inputs,
all map input counts and transducer reducer arities, empty/rejected filter
chunks, truthy zero, arbitrary thrown false/nil with retry, Reduced identity and
callback/reducer effect ordering. Source realization order is recorded for two,
three and four inputs.

Live `first`, recursive map/filter, chunk and variadic apply replacements expose
lookup at demand. The first helper is invoked in the transformation body and in
`LazySeq.-first`, producing 21 from the original 1 with two additions of 10.
Multi-arity replacements retain the entrypoint shape required by pinned compiled
ClojureScript. A single-arity replacement initially failed with TypeError and is
retained as failed oracle evidence.

The backing-mutation cases distinguish map's value 1 from filter's value 99:
filter deliberately rereads its chunk after the predicate changes storage.
Finalization observations check backing identity, cleared buffer storage,
unchanged count after failed append and the unreadable repeated-finalization
chunk. These checks preserve the upstream behavior rather than supplying a new
post-finalization policy.

## Native gates and current limits

`crates/suss-cli/tests/portable_lazy_transformations.rs` authors four native tests
for both Runtime and Macro phases:

- Decode all 41 cases through bounded `FormBridge` after GC, with closed IDs and
  lossless tags; unknown result kinds fail.
- Retain captured callbacks across GC before demand and between independent
  source fragments, then verify cached-head reuse.
- Keep unforced map/filter results only in host handles, force GC and invoke a
  separately compiled projection.
- Inspect actual Wasmtime references to prove an ArrayChunk retains the same
  backing array after GC, independently of guest identity or printing.

All four native tests passed in 14.63s with zero failures/ignores/filters after
bootstrap regeneration; each test executes both phases. Their finite 100M
operation allowance follows the existing sequence stress policy but remains
unmeasured, so no default-budget claim is made. Full provenance,
bootstrap reproducibility, unfiltered workspace baseline, independent final-head
review and final-head CI remain required for PR readiness.

Twenty-four original complete-source CLI probes exited successfully and their
printed closed values matched. All 17 additional complete-source probes also passed with matching printed values.
They use unchanged production compiler source and provide supplemental execution
information; they do not replace the regenerated-bootstrap/two-phase/raw-storage
gates. A whole-library reload through the older REPL binary failed captured
canonical descriptor identities; exit zero with printed errors was recorded as
failure. Sorted collections, records and the remaining original M4 contract are
still separate work.

Since #597 `tests/oracle/lazy-transformation-cases.json` is recorded on JVM
Clojure by `scripts/oracle.py`; its counters and trace are atoms in
`tests/oracle/preludes/lazy-transformation.cljc`, lazy inputs are `lazy-seq`s,
thrown values are `ex-info`s, and redefinitions use `with-redefs`. Two cases
that called the ClojureScript `-first` protocol method were deleted.
Vectors of all nonzero sizes use chunked traversal. Realizing a seq
again after it threw sees the thunk's captured locals cleared, as in JVM Clojure,
so a lazy map or filter is then empty: lazy-seq's thunk is a `^:once` fn, which
clears each captured object local at its last use outside a loop (#660).

With a transducer, `sequence` looks for the first output when called.
A filtering step can consume several inputs before producing that output.
An empty or fully filtered input can reach completion during the call.
Further traversal is lazy. The transducer corpus checks these effects,
including early termination and bounded demand on infinite inputs.

```sh
python3 scripts/oracle.py --check
cargo test --locked -p suss-cli --test cli_portable_data -- portable_transducers:: --test-threads=2
cargo test --locked -p suss-cli --test cli_portable_lang -- portable_lazy_transformations:: --test-threads=2
scripts/verify-core-import.sh
scripts/verify-bootstrap.sh
cargo test --workspace --locked -- --test-threads=2
```

[execution-archive]: https://github.com/bobby/suss/blob/915be2fb1b8892b99a830d15bdf8a405e479c5f6/docs/roadmap/handoff.md
