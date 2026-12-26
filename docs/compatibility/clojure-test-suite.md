# jank clojure-test-suite conformance corpus

The vendored [jank-lang/clojure-test-suite](../../vendor/clojure-test-suite/README.md)
is the function-level basis of the conformance corpus (issue #211). Its 248 test
namespaces cover about 220 `cljs.core`, `clojure.string` and `clojure.edn` vars,
one file per function, with arity, edge-case and exception assertions. This suite
is the behavior conformance oracle (design decision 2026-10-25): its assertions,
read as Clojure semantics, define the expected behavior. Running it on JVM
Clojure records what each assertion observes, and every recorded assertion
passes there; Suss is judged host-side against those observations (ADR-0003,
#334). The suite's own `clojure.test` verdicts are never evidence for Suss. The
targeted differential corpora (effects order, binary64 bits, UTF-16, reader)
remain the precision layer.

## Reader features

Suss reads the suite as it reads any source: it selects the first `:suss` or
`:default` branch and claims neither `:cljs` nor `:clj`. The suite's `:default`
branches state Clojure's behavior; `:cljs`, `:cljr`, `:lpy` and the others mark
where other platforms differ. JVM Clojure selects `:clj` branches, so at the
suite's 33 `:clj` sites the two run different assertions. About half of those
check JVM classes and remain platform-specific. Patch `0007` adds meaningful
Suss assertions for the six scalar cast families: byte/short/int/long results
are Long, and float/double results are Double (ADR-0003). It does not introduce
JVM narrow scalar classes or claim those classes exist in Suss. The original
JVM branches remain untouched; short's four strict range failures are also
selected for Suss. Where another site states a rule Suss follows, patch `0006`
(and `0003` and `0004` for operand checks and atoms) adds a `:suss` branch with
the same assertion.
These are worth offering upstream as `:default` branches:

| File | Rule |
| --- | --- |
| `abs.cljc` | `(abs Long/MIN_VALUE)` is `Long/MIN_VALUE` |
| `empty.cljc` | `empty` of a record throws |
| `juxt.cljc` | `((juxt nil))` throws |
| `merge.cljc` | merging a vector of more than two items throws |
| `not_eq.cljc` | `(not= ##NaN ##NaN)` is false, through identity |
| `edn_test/read_string.cljc` | `foo/bar/baz` reads leniently; an integer beyond the long range reads as a BigInt |
| `repeat.cljc` | a boolean count throws (`0003`) |

`add_watch.cljc`'s `catch` clauses have no `:default`, so `0006` gives them Suss's
`:default`, and `atom.cljc` checks atoms with `(type (atom nil))` where it names
`clojure.lang.Atom` (`0004`).

### Host projections

Patch `0008` runs the following portable checks on Suss. JVM Clojure still
runs the unmodified sources. The host compares the same assertion IDs, counts,
heads, verdicts and tagged observations except at the five explicitly paired
sites below.

* For JVM class inheritance checks, the harness combines the actual hierarchy
  query with protocols satisfied by witnesses of the requested concrete type.
  It uses counted collections for the Object relationship and IAssociative
  for associative records. A protocol value passed directly to `parents` or
  `ancestors` gets no synthetic parents. Class-valued JVM operands remain
  opaque and count as guest-judged. The tap test detects its completion
  promise via IPending and checks the delivered values before and after removal.
* Suss booleans are primitive. Parsing the same three strings and coercing
  to boolean covers the boxed Boolean inputs. A fieldless type stands in for
  a plain Object. An ordinary type returns nil from `empty` and a record throws.
* Suss has no Java overload selection. For the four Checker assertions, the
  JVM reporter also evaluates numeric predicates over the same inputs before
  and after `num`. The comparator checks the long or double tags and values.
  The fifth projection checks `parse-uuid` on the one-unit string corresponding
  to the character input. The original JVM Character exception is preserved
  in the recording. Other non-string inputs must still throw on both sides.
  Both UUID halves are compared as signed longs.
  The full suite compares all 18 JVM `num` assertions. A separate source-body
  test reads the unpatched `num.cljc` in its temporary tree to exercise the
  26 default-branch assertions. It still requires the three documented
  differences for short, byte and int values under ADR-0003.
* A projection requires the reviewed ID, original form, testing contexts and
  projected head. All JVM runs must agree on its operands. The usual checks
  for unexpected, missing, shifted and undecodable observations still apply.

## Oracle

`python3 scripts/clojure_test_suite.py oracle` runs the unpatched suite on JVM
Clojure 1.12.6 with the runner in
[`tests/oracle/jvm`](../../tests/oracle/jvm/src/suss_oracle/clojure_test_suite_jvm.clj),
four times, requires every recorded assertion to pass, and fails unless the
result equals the reviewed `tests/oracle/clojure-test-suite-observations.json`
(schema 2, `"upstream": "clojure-1.12.6"`). After recording with `--write`,
review the diff and update the digest in `pinned_reference` in
`scripts/clojure_test_suite.py`. The offline check and isolated source-body
tests verify this same digest.
Java and the Clojure CLI are development dependencies; Suss ships no Java, and
ordinary CI uses the checked-in file.

The runner replaces `clojure.test`'s reporter. Each assertion becomes one
record with a stable ID `<namespace>/<test>#<ordinal>`, its form, testing
contexts, kind and observations:

| Kind | `clojure.test` path | Observation |
| --- | --- | --- |
| `predicate` | head resolves to a function var (`assert-predicate`) | tagged operand values |
| `value` | any other form (`assert-any`) | tagged value |
| `thrown` | `p/thrown?` (the suite's portable throw assertion) | whether it threw |
| `error` | unexpected exception | thrown value and message |

Recorded forms canonicalize process-global auto-gensym counters (`p1__N#`).
Values use transport tags: binary64 bits for doubles, `long`, `bigint`,
`ratio` and `decimal` for Clojure's other numbers, UTF-16 code units for
strings, and collection kinds. A character is a one-unit string, as Suss
represents characters. Set items and map entries are sorted, because the JVM
iterates identity-hashed elements differently in each run and the comparison is
unordered. Observation never changes the program: a sequence with an unrealized
tail is recorded as `opaque` instead of being forced, and values the transport
can't represent (functions, atoms, classes, Java objects) or that exceed a
20,000-node budget are `opaque`. Assertions whose observations differ between
runs are rejected unless they are in the reviewed `RANDOMIZED` list
(random-number tests); those keep only kind and verdict.

At `95d4a91` the oracle records 247 tests and **6,939 assertions, 0 failures,
0 errors**, and no skips: JVM Clojure has every var the suite guards with
`when-var-exists`. 51 assertions are randomized (verdict only).

The comparator requires exact integer and decimal representations. It checks
longs, BigInts, ratio components and decimal unscaled values and scales
independently. Doubles retain their bits except for the canonical NaN sign.

## Suss harness

`scripts/test-clojure-test-suite.sh` (the issue's acceptance command) runs the
offline checks and `cargo test --locked -p suss-compile --test pipeline clojure_test_suite::`. The
harness builds its source tree with `clojure_test_suite.py suss-sources`: the
vendored tests, the Suss-only patches `0003`–`0008` (`:suss` branches for
Clojure assertions that the suite writes as `:clj`, and core types where it
names host classes) and the harness namespaces in
[`tests/clojure-test-suite/suss`](../../tests/clojure-test-suite/suss). It loads
every namespace, in the oracle's order, through the production `Session` and
`CompiledMacros` with the shipped compiled core, then runs each namespace's tests
as one group under its `:once`/`:each` fixtures in the oracle's test order.

The full corpus uses the shared semantic-test compilation allowance of ten
billion fuel units, independently of its unchanged 200-million-unit Runtime
operation limit. This allows finite corpus compilation to reach semantic
checks; it does not relax their expected results. Harness initialization, the
self-test fixtures and the separate pinned-map regression retain their original
200-million-unit compilation and Runtime controls. Shipped fuel defaults and
dedicated exhaustion/cancellation tests are unchanged.

The suite requires `clojure.test` and its portability helpers, which define
macros beside functions and are referred with `:refer-macros` or `:refer`. A Suss
runtime namespace cannot yet define macros, and Suss lacks `clojure.*`/`cljs.*`
aliasing and `:refer-macros`. The harness therefore rewrites only each suite
file's `ns` form, after reading it with the Suss reader: the `clojure.test` and
portability libspecs become runtime requires of `suss.harness.test` and the Suss
`clojure.core-test.portability`, plus `:require-macros` of the harness macros for
names that are macros upstream. Every other clause and all other source is
unchanged; files Suss cannot read are not rewritten, and their read error is
recorded. The Suss `when-var-exists` always expands its body: a var Suss lacks
fails its namespace with an exact diagnostic, and the oracle's skip becomes a
recorded mismatch. Suss never reports a skip it did not prove.

The harness `is` evaluates predicate operands once, left to right, then applies
the predicate, evaluates the message, returns the result as `cljs.test` does and
records the raw values with the assertion's head symbol. The host decodes them
with the independent test decoder in `crates/suss-test-support/src/portable_decode.rs`.
The decoder captures each operand at assertion time. An undecodable operand
is opaque on its own.

`scripts/clojure_test_suite.py compare` decides each oracle assertion:

* Pass: same kind, same head symbol and a passing verdict, and every deterministic oracle operand
  matches the Suss operand with `suite_matches` (exact binary64 bits
  apart from the canonical NaN sign, distinct collection kinds, unordered maps and
  sets). A predicate the oracle reports by value is compared by its result.
* Verdict only (`guest-judged`, counted separately from `pass`): randomized
  assertions and opaque oracle operands. An opaque Suss operand where the oracle
  has a value is a failure.
* Fail: wrong kind, head, verdict or observation; unexpected assertions; every
  assertion of a test whose assertion count differs from the oracle's (ordinals
  no longer align, so none may pass by coincidence); each skip mismatch.
* Not executed: the namespace failed to load, the test failed outside an
  assertion before reaching it, or control flow never reached it.
* Skips are compared as multisets: a Suss skip the oracle did not make, or the
  reverse, is a failure. A skip is never a pass.

Namespace failures record a stage: `read` when the Suss reader reproduces the
diagnostic, `macro` for compiled macro failures, and `namespace` otherwise.

The host reads canonical storage for realized lazy tails, UTF-16 strings,
bounded ranges, integer chunks and finite repeats. It never invokes a thunk,
printer or equality method. Pending tails and unbounded repeats stay opaque.
The harness registers reviewed record constructors and declared fields before
test execution. The decoder checks descriptor identity and layout, includes
extension entries and ignores metadata and cached hashes. Record comparison
requires the same qualified type and unordered entries. A plain map is distinct.

Results must equal the reviewed known-failure baseline exactly:
`tests/oracle/clojure-test-suite-known-failures.json` lists each failed
namespace with its stage and exact diagnostic (which accounts for all of its
assertions), test failures, individual assertion failures and skip mismatches.
New failures, changed failures and unexpected passes all fail the test. After an
intentional change, record with `SUSS_CLOJURE_TEST_SUITE_WRITE=1` and review the
diff.

### Harness self-test

[`tests/clojure-test-suite/fixture`](../../tests/clojure-test-suite/fixture) holds
three namespaces written exactly in the suite's `ns` shape, limited to what Suss
executes today, with their own oracle reference and baseline. They cover
predicates over scalars and collections, a negative-zero bits check, value forms,
`and`/`let` heads, `p/thrown?`, `ex-data`, `are` templates, ordered effects, an
opaque function operand, a `:once` fixture and a `when-var-exists` skip of a
missing var. Current result: **22 of 23 assertions pass (21 host-decided, 1
verdict-only)**; the skip namespace fails to load as designed, so its one
assertion is not executed and the oracle's skip is a recorded mismatch. The
Python unit tests cover the remaining failure paths.

## Historical suite results

With ABI v3's longs and doubles (#335, 2026-11-08), the reviewed baseline
records 2,151 host-decided passes, 54 guest-judged observations, 268 failures
and 4,466 assertions not executed because 131 namespaces fail to load, out of
6,939 recorded assertions. An oracle long now matches only a Suss long of the
same value; before, it matched a binary64 holding that integer.

- `clojure.core-test.int` now loads, since `int?` exists. Its 28 assertions
  fail as a count mismatch (Suss runs 27); `int`'s narrowing is #336's.
- One assertion each of `print-str`, `println-str` and `take-nth` now passes.
- `bit-set#4` and `unsigned-bit-shift-right#3` now return a wrong value instead
  of throwing: 64-bit bitwise operations are #336's.
- `long`, `mod`, `quot`, `rem` and `nan?` now stop at `long`, `double` and
  `decimal?` rather than `int?` (#336, #339).

Before longs, against the JVM Clojure oracle, with `:suss`/`:default` reader features
(#334, 2026-11-07), the reviewed baseline records 2,148 host-decided passes, 54
guest-judged observations, 243 failures and 4,494 assertions not executed
because 132 namespaces fail to load, out of 6,939 recorded assertions. The
ClojureScript-era figures below aren't comparable: those recordings were
5,834 assertions of `:cljs` branches, and Suss ran the same branches.

- Namespaces now stop where a `:default` branch needs what Suss lacks: most
  at `^:const` definitions (35); others at `clojure.string` requires (9),
  reader dispatch Suss doesn't support yet (8), `#uuid` (4), `letfn`,
  `macroexpand`, `future`, `alter-var-root` (#28), or vars such as `int?`,
  `sorted?`, `any?` and `bigdec`.
- 161 failures are assertions that throw in Suss, many on exact numeric
  literals (#333) that the oracle records as Clojure values (#335).
- 63 are verdict differences, where Suss's binary64 numbers or one-unit-string
  characters behave differently from Clojure's (#335, #336).
- `test-map#68` is one of them: `(map identity \a)` throws in Clojure, but `\a`
  is a one-unit string, and so a seq, in Suss.
- 10 are values the test decoder can't read yet, and `test-seq` fails on one
  outside an assertion.

After #333's numeric literals (2026-11-07), the reviewed baseline records
2,327 host-decided passes, 54 guest-judged observations, 232 failures and 3,241
assertions not executed because 124 namespaces fail to load. The reader now
reads every Clojure numeric literal, so none of the 87 namespaces it used to
reject fails to read. 33 of them load: `compare`, `counted?`, `even?`, `>`,
`>=`, `ident?`, `keyword?`, `list`, `list?`, `<`, `<=`, `map?`, `max`, `min`,
`odd?`, `partition`, the qualified and simple ident predicates, `reversible?`,
`seq`, `seq?`, `seqable?`, `set?`, `/`, `subvec`, `symbol?`, `transient`,
`vector` and `vector?`. The other 54 now stop later, mostly at `^:const`
definitions and missing vars such as `int?`, `bigdec` and `numerator`.

Of the new failures:

- 198 are assertions that throw "Unsupported numeric literal ...", as #333
  specifies until #335. The pinned ClojureScript reads `1/2` as the double 0.5
  and `1N` as 1, so its recordings pass. Most are in `/` (85) and the
  comparison operators.
- `test-compare`'s 32 assertions fail because the test exhausts the Wasm call
  stack inside the harness (#341). Each of its cases evaluates correctly on its
  own.
- `test-seq` decodes a value the test decoder can't read ("Unsupported ABI2
  value layout").

After #30's atoms, volatiles and delays (2026-11-03), the reviewed baseline
records 1,387 host-decided passes, 47 guest-judged observations, 23 failures and
4,397 assertions not executed because 168 namespaces fail to load. Newly loading
namespaces include `atom`, `add-watch`, `remove-watch`, `and`, `or`, `binding` and
`cycle`. Requiring `clojure.core` now names core, as in Clojure, which also lets
`empty?`, `find`, `fn?`, `last`, `not-empty`, `select-keys` and `set` load. The
one new failure is `atom/test-atom#6`, a sorted map the test decoder cannot read
yet. Patch 0004 selects the suite's Clojure assertions for atom options.

After #30's auto-resolved keywords, hierarchies, `doseq` and `->>` (2026-11-03),
the baseline records 1,630 host-decided passes, 53 guest-judged observations, 26
failures and 4,145 assertions not executed because 157 namespaces fail to load.
Newly loading namespaces include `derive`, `underive`, `parents`, `ancestors`,
`descendants`, `make-hierarchy`, `interleave`, `interpose`, `nthrest`, `doseq` and
`mapcat`.
The three new failures, `interpose#4` and `mapcat#3` and `#12`, are values the
test decoder cannot read yet; Suss judges each one a pass. Patch 0005 names a
core type where the hierarchy tests name a host class. The keyword predicate
namespaces now read their `::` keywords but stop at ratios in unselected branches.

The [2026-10-19 raw capture and independent delta review](../roadmap/evidence/m4-pr256-suite-calibration-2026-10-19.md)
records 1,144 host-decided passes, 25 guest-judged observations, two assertion
errors and 4,663 assertions not executed because 185 namespaces fail to load.
The comparator's 22 failures include the two errors and 20 existing oracle skip
mismatches. All previously passing/guest-judged observations remain unchanged.
The reviewed baseline keeps the newly reached `update/test-update#48` error
explicit; its actual exception message is `Wrong arity`, tracked in
[the public-core issue](https://github.com/bobby/suss/issues/28#issuecomment-6260403428).
These results do not establish full collection or core conformance.

### Historical PR231 checkpoint

PR231 at the integrated working head loads 15 suite namespaces: the original
13 (`bit-clear`, `bit-flip`, `bit-not`, `bit-shift-left`, `bit-shift-right`,
`bit-test`, `disj!`, `dissoc!`, `hash-set`, `identical?`, `name`, `namespace`,
`pr-str`) plus `fnil` and `get`. Their **150 assertions all pass** host-side
against the oracle, including the suite's two string-get assertions
(`test-get#13`, `#28`), which pass now that the genuine `String.charAt`
member implements the retained `get`'s string branch. The other **233
namespaces fail before their tests run, leaving 5,684 assertions not
executed**; the 20 failures are the oracle's 20 skips, which Suss does not
make. `group-by` remains blocked, with the missing dependency now `range`
rather than `group-by` itself, and `with-out-str` remains blocked on
`with-out-str` itself now that `str` resolves. There are no guest-judged
results and zero matching skips. The exact reviewed failure map is updated by
the [logged comparator projection](upstream-suite-baseline/README.md); this
does not make the failing namespaces pass. Namespace failures by stage:

| Namespaces | Stage | Blocker |
| --- | --- | --- |
| 86 | read | `#?@` splicing reader conditionals |
| 58 | read | ratio or precision-suffix literals (`1/2`, `1N`, `1.0M`), including in unselected branches |
| 28 | read | reader dispatch: `#(...)` and `#"..."` |
| 9 | read | auto-resolved keywords (`::k`) |
| 48 | namespace | missing `cljs.core` vars or macros (`range`, `take`, `constantly`, `volatile!`, `letfn`, `when-let`, `with-out-str`, printing, ...) and `clojure.string`/`clojure.core` namespaces |
| 4 | macro | compiled macro data limits and invalid macro data |

When the corpus was first adopted, the harness measured compiled-macro costs
(reported on #14): `defn` expansion grows quadratically with preceding
definitions; every macro expansion then materialized the complete `&env` analysis
graph, which grows with the enclosing form and namespace; unquote-splicing is
not expanded in ordinary functions of a macro namespace; and moderately sized
macro namespaces exceed the 65,536-node analysis graph bound. The harness avoids
`defn` and keeps syntax quote inside `defmacro` bodies for these reasons. The
later lazy-environment change on main 5830b31 now skips `&env` materialization
for macros and dependency helpers that cannot read it; these original timings
and graph-limit observations are historical, not current performance guarantees.

## Host interop and legacy overlap

[`clojure-test-suite-host-interop.json`](clojure-test-suite-host-interop.json)
classifies every `js/` reference in the vendored tests (26 references in 11
files) as `suss-branch` (a portable value or a `:suss` adaptation is possible),
`harness` or `host-specific`, with a rationale and alternative. The lock check
fails if a reference is unclassified or a classification is stale. The harness
replaces the portability `sleep` helper. Host-specific assertions remain in the
counts as failures or not executed; the classification explains them.

[`clojure-test-suite-legacy-overlap.json`](clojure-test-suite-legacy-overlap.json)
maps the 201 legacy cases to suite namespaces testing the functions they call:
171 call at least one function with a suite namespace; 30 exercise only
literals and special forms (`if`, `cond`, `do`, `let`, `fn`) that the suite does
not test, and 40 of the 171 also depend on `if`/`loop`/`let`/`recur`. Retiring
the legacy corpus therefore requires moving its special-form and literal cases to
a precision corpus, not only suite coverage of its functions.

Inventory reviews may cite suite evidence in `:tests` as
`clojure-test-suite:<namespace>/<test>` or `clojure-test-suite:<assertion-id>`;
`scripts/cljs_reviews.py` rejects references that do not exist in the reference.

```sh
scripts/test-clojure-test-suite.sh                       # acceptance command
python3 scripts/clojure_test_suite.py                    # lock and host-interop checks
python3 scripts/clojure_test_suite.py overlap            # legacy overlap is current
python3 scripts/clojure_test_suite.py oracle [--suite fixture] [--write]
cargo test --locked -p suss-compile --test pipeline clojure_test_suite::
```


Printing support transition (2026-10-07): the unchanged deterministic assertions
`clojure.core-test.pr-str/test-pr-str#1` and `#2` now execute and match the pinned
oracle's tagged UTF-16 operands. The only known-failure change removes this
namespace's previous unresolved `pr-str` load error. All other namespace/test/
assertion/skip failures, fixture baselines, oracle expectations and source inputs
are unchanged. This printing profile has 13 loaded namespaces, 101 host-decided
passes, 235 namespace failures, 5,733 assertions not executed and 20 unchanged
skip mismatches; no Suss skip or guest-judged assertion is counted as a pass.
These counts describe this bounded profile, not M3 or portable core completion.

## Scalar cast platform assertions

The six complete cast test bodies execute152 assertions with the primary
ordinal/count guards unchanged.140 have host-compared primary observations.
For the12 `instance?` assertions, clojure.test reports an actual Class value;
the primary encoder records it as opaque, so the main comparator retains its
explicit guest-judgment category. The focused regression additionally requires
all12 Suss results to decode independently as Boolean true. This does not turn
opaque JVM Class observations into host-value matches.

`results/m12-suite-platform` retains the initial124 count failures and28
unexecuted short assertions, the first focused test's incorrect all-host
assumption, and the corrected passing regression. The complete new capture
records4624 observations:4466 host matches,75 guest judgments,84 failures,2314
unexecuted assertions and83 failed namespaces. Only124 count-failure entries
and the short namespace load failure disappear; no previously passing
assertion regresses. The primary, vendored bytes, count/skip/comparison and
namespace-routing code remain unchanged; only one reviewed Suss source patch
is registered.26 Decimal-related source-form candidates still fail or remain
unexecuted; six of200 Decimal-operand assertions remain unexecuted.
