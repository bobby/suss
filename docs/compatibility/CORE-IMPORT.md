# Reproducible bootstrap core import

`scripts/core_import.py` selects reviewed declaration IDs from the pinned form
inventory, extracts exact UTF-8 byte ranges, and applies explicit hash-bound
whole-form patches. Edit the maintained selections in [core-groups](core-groups/)
and the patches they point to. The [schema 2 recipe](core-import.json) lists
each group in bootstrap order with its file SHA-256.

## Editing a family of forms

1. Find a declaration with `rg '"runtime:PersistentVector:' docs/compatibility/core-groups`.
   Follow its patch path to change an adaptation. To select a new form, review
   it in [reviews.edn](reviews.edn) and add its ID, upstream hash and patch
   path (or `null` for an unmodified form) to the appropriate group.
2. If the selection file changed, update its recipe digest using
   `sha256sum docs/compatibility/core-groups/persistent-vectors.json` for
   that example. A patch-only edit leaves this digest alone. Register any new
   family in both the recipe and `GROUP_ORDER` in the importer. This independent
   check catches accidental omissions, duplicates and reordering even during
   regeneration.
3. Run the regeneration and verification commands below. Inspect the packaged
   diff and execute the affected compiled cases. Never edit generated source.

Groups preserve source order within one namespace. Vector nodes precede
persistent vectors and transient vectors. Comparison, tree nodes and iterators
precede sorted collections. The forward declarations still run before the
selections, followed by standalone initializers and original Suss extensions.
Group boundaries emit no comments, whitespace or namespace resets. The manifest
binds the recipe hash and thereby each group hash, so the existing bootstrap
dependency check invalidates stale images. Changing the recipe schema does
not change the packaged manifest schema.

## Foundational adaptations

Identity retains its body through a single-arity `defn`
to `def`/`fn` adaptation. Not and boolean adapt their nil?/false?/cond macro tests
to the portable `if` branch test, preserving nil/false/internal undefined and
truthy zero/NaN/empty strings/objects. This also avoids reading redefined public
predicate vars where the upstream functions use compiled primitive macros.
Some? uses a private, typed compiler nil test. Fresh captured-function observations
and the pinned compiler boolean `not` optimization (`compiler.cljc`1205–1206,
1262–1263; generated core.js some_QMARK_ body) establish that both public
`nil?` and `not` redefinitions are ignored by the compiled upstream function.
The primitive distinguishes false from nil/internal undefined; it does not read
mutable predicate cells.
Original forms and docstrings remain in the extracted source. This is source adaptation, not a
claim that the upstream `defn` macro has been compiled or bootstrapped.

The generated [artifact directory](../../runtime/core-import/) contains original
form copies with upstream notices, the adapted `suss/core.sus` source, byte-preserved
upstream `LICENSE` and `epl-v10.html`, and a deterministic `manifest.json`. Ship
this directory together; generated ClojureScript-derived source remains under
EPL-1.0, separately from the repository's Rust license.

The manifest records the exact source commit/path/range/context, source-file and
form hashes, extracted and adapted hashes, patch path/hash, recipe/inventory/review
hashes, extraction/scanner/validator tool hashes and every generated file's hash.
No timestamp or local absolute path enters the output. Reader branches and enclosing executable containers are retained
as inventory context. Selected declarations must have empty context: the importer
rejects reader branches and lexical/dynamic containers until context-preserving
import is implemented; the extractor never removes forms
because they contain JS interop. Dependency annotations are retained for review.
The importer checks group order without inferring dependencies from individual
forms. Executing namespace tests separately verify the current artifact loads.

```sh
python3 scripts/core_import.py
python3 scripts/core_import.py --check
scripts/verify-core-import.sh
python3 scripts/oracle.py --check
```

The verifier recomputes artifacts from a clean pinned source and the validated
review overlay, and checks the complete licensed standalone sequence setup forms
with `provenance.py`. Independent loader stages are separated by a newline
so trailing comments cannot consume subsequent declarations. It rejects stale inventory/reviews/source hashes, unreviewed or
excluded selections, duplicate IDs/JSON keys, phase mismatch, unsupported declaration context, missing notices,
changed upstream license bytes, extra generated files and modified/missing outputs.
Patches must match the reviewed adaptation path, name the exact original hash,
state a rationale and replace exactly one declaration with the same name. This
checks provenance and shape; it does not prove semantic equivalence.

Native `core_import` tests load the generated source into the canonical `suss.core`
namespace and execute independently decoded results. They cover aliases, old
captured function values, live redefinition, exact identity of scalars/functions/
nominal objects through GC, ordered once-only arguments and wrong-arity recovery.
`tests/oracle/core-import-cases.json` is recorded on JVM Clojure 1.12.6 by
`scripts/oracle.py` (#597), and `core_import` checks it in both phases. All 107
of its cases run on the JVM: scalars, truthiness, `inc`/`dec`, `some?` and callee
capture before an operand rebinds the var. One is a known failure: `ex-info`
accepts non-map data (#671). Eleven cases that made JavaScript objects,
`undefined` and cross-realm values through `ExceptionInfo` are deleted; that
surface goes with #437. `core_import` also checks
`tests/oracle/expression-core-cases.json`: all 66 cases (`abs`, `NaN?`, `subs`,
`integer?`, `max`/`min`, parity, `peek`/`pop` and `str` formatting) run on the
JVM. `NaN?` rejects non-numbers and checks only doubles for NaN. The JVM is
needed only to record, not for extraction, verification or Suss execution.

The [public collection functions](core-groups/public-collection-functions.json)
use dependencies installed by the preceding groups. `pop!` delegates to
the transient vector protocol. `subs` narrows indices to checked integers
and validates the half-open interval against the UTF-16 length. For example,
`(subs "a😀z" 1 3)` returns `"😀"` and `(subs "abc" 2 1)` throws.
See [comparing and sorting](comparators/) for the two sorting functions.

The private `suss.bootstrap/nil?`
syntax is a bounded compiler intrinsic, not a public core function or compiled
upstream macro: it requires one operand, normalizes that operand to an IR value,
and yields a Boolean. The namespace is reserved and the intrinsic cannot be read
as a first-class value. Complete upstream predicate macro expansion remains open. The manifest is byte provenance;
executing evidence remains separate. Future source/tool/review changes require
regeneration and renewed semantic review.


The inc/dec adaptations retain their original arithmetic bodies after explicit
fixed-arity defn patches. Pinned core.cljs1505–1507/2803–2805 and core.cljc
inc1192/dec1189 plus arithmetic macro expansions establish the source provenance.
Fresh captured-function cases and emitted core.js show `(x + 1)` and `(x - 1)`
without public arithmetic var lookups. Inc preserves string concatenation, dec
performs numeric coercion; nil/booleans, signed zero, infinities and binary64
rounding follow the pinned runtime. The original72 certified observations are
unchanged;45 new first-class cases extend the source import corpus to117.
Independent review adds callee capture before operand rebinding and thrown-operand
finally cleanup, with namespace-alias restoration and forced GC in native tests.
Object coercion and compiled inc/dec/defn macro bootstrap remain incomplete;
these two partial reviews do not establish complete collection/core acceptance.


The retained protocol family is ICloneable, ICounted, IEmptyableCollection,
ICollection, IIndexed, ASeq, ISeq, INext, IMeta, IWithMeta, IEquiv, IHash,
ISeqable, ISequential, IList, IStack, IReduce, IReversible, IIterable and IDrop. These whole forms use `patch: null` in the
recipe, retain their original source order and have individual hash-bound partial
reviews. The generated directory now contains 30 files. Method signatures belong
to these declarations; marker interfaces have no methods. The compiler's existing
bounded defprotocol adapter executes them; this does not establish compiled
upstream defprotocol macro or full protocol reflection compatibility.

`tests/oracle/core-interface-cases.json` holds 65 cases against an original
fixture; since #597 they are Suss-only, because they probe the protocol internals,
and `core_sequence_interfaces` checks them in both phases after GC. The
fixture implements all twenty imported protocols across original nominal adapters and checks
direct markers, method calls, both -nth arities, identity, and scalar results.
Native execution loads the generated core artifact and forces GC between calls.
The adapter is not a source List, EmptyList, Cons or IndexedSeq implementation;
its method bodies do not certify persistent collection behavior. The earlier
core-import corpus remains separate and must continue passing. See
[core interfaces](../runtime/core-interfaces.md) for evidence and limitations.

Sequential equality adds retained `=` and equiv-sequential with explicit defn
patches, original algorithms/arities/docstrings/metadata and EPL packaging. The
source setup verifier now checks four complete standalone statements, including
number/default IEquiv. The sequence corpus is recorded on JVM Clojure 1.12.6
(#597); see [equality evidence](../runtime/sequential-equality.md).
Remaining collection types, public hashing/reduction, full macros and release
acceptance stay open.

Retained IDeref/Reduced and ten reduction helpers keep all algorithms/methods,
source metadata/docstrings/arities and EPL packaging. The canonical artifact now
selects82 declarations and86 generated files with172 partial/893 unassessed
reviews. Source seq/array/string/iterator reduction and Reduced termination are
checked by the reduction corpus, recorded on JVM Clojure 1.12.6 (#597).
See [reduction scope and limitations](../runtime/sequence-reduction.md).

Retained complete IndexedSeqIterator/RSeq and patched reversible?/rseq bring
selection86/artifacts90/reviews176+889. Every upstream type method remains intact;
actual iteration/reverse views/equality/reduction are checked by the iteration
corpus, recorded on JVM Clojure 1.12.6 (#597), and1 historical named-length-write
boundary had typed native rejection.
Current Array length support supersedes that rejection; the unchanged pinned
shrink fixture is now checked as exact Booleanfalse after GC, with new native
validation pending.
See [iteration evidence and limits](../runtime/sequence-iteration.md).

## Reproduce the compatibility report

Run the commands from a checkout with the pinned submodule initialized.
The [published report](../../website/src/core-compatibility.md) lists the
alternatives for host exclusions. Edit [behavior notes](core-behavior.md),
the review data and the [migration guide](../runtime/core-migration.md).
Regenerate the website pages with `python3 scripts/cljs_reviews.py --write-pages`.
Keep the detailed JSON export outside the repository.

```sh
python3 scripts/cljs_reviews.py --report > /tmp/suss-public.json
jq '.public[] | select(.status == "excluded") | {id, rationale, alternative}' /tmp/suss-public.json
jq '.public[] | select(.name == "deref") | {id, upstream, arities, tests}' /tmp/suss-public.json
python3 scripts/provenance.py
python3 scripts/core_import.py --check
```

The JSON report joins the manual reviews to the pinned source. It includes
the source range and digest, phase, classification, caller arities, adaptation
path and test references. The `arity-evidence` field links each supported
signature to a test. The `jvm` array covers additional Clojure 1.12.6 names.
Look up a protocol or type to see its methods or
generated factory under `members`. An exclusion records the host dependency
and how to replace it. The generated [manifest](../../runtime/core-import/manifest.json)
identifies the source and output hashes of imported forms and loader stages.
The provenance check also verifies retained source and license notices.

## Run the compatibility gate

`scripts/verify-core-import.sh` checks source generation and runs the focused
import tests. Use `scripts/verify-core-import.sh --beta` for the review checks,
frozen oracle cases, upstream lock, reproducible bootstrap without Java or Node,
and the complete locked Rust workspace baseline with two test threads.
CI distributes the same workspace tests across jobs.

The core corpus resolves public runtime definitions, protocol methods and
constructors in value position in both stores. The review tests check that
this set matches the inventory. Separate cases exercise behavior and calling
conventions. The [migration guide](../runtime/core-migration.md) is checked
against the expression corpus. The assembled core is scanned for duplicate
implementations, including definitions introduced by loader stages.

The vendored suite compares actual observations with a reviewed baseline.
Inspect `tests/oracle/clojure-test-suite-known-failures.json` for the
remaining differences. Passing that comparison means the observations
match, including known failures, namespace diagnostics and guest judgments.
Use the counts from the executed pipeline test when reporting results.

The pipeline reports unexecuted assertions by failed namespace or test.
It also reports the observed and expected lengths of divergent tests.
A count mismatch fails the entire test because later ordinals can line up
with the wrong expressions. Do not add those counts to the number of
assertions blocked by failed loads.

For a baseline update, capture the run and review each changed observation.

```sh
capture=$(mktemp -d)
SUSS_CLOJURE_TEST_SUITE_CAPTURE="$capture" cargo test --locked -p suss-compile \
  --test pipeline clojure_test_suite_matches_reviewed_baseline -- --nocapture
python3 scripts/clojure_test_suite.py compare --suite suite \
  --observations "$capture/suite-observations.json"
```

After reviewing the diff, use the same comparison with `--write`. Assign
each remaining assertion, test or namespace to exactly one group in
[suite-differences.json](suite-differences.json) and cite its design
decision or issue. Run the comparison again without `--write`.
