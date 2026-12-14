# Source forward declarations

Retained core source declares IndexedSeq/prim-seq/array-seq before their bodies,
and later mutually dependent list, sequence and hash helpers. The bounded
bootstrap now accepts declare statements, preserving existing values and
allowing later function definitions to resolve earlier references. It lowers
to existing initializerless definitions and retains generated :declared true
source metadata. Qualified names must belong to the current namespace, under
the same checks as def. Aliases, exclusions and core qualification use the
existing phase resolver. Expansion consumes the configured compilation allowance
without a fixed256-operand cap.

A declared Var with no root reads as its cached `suss.core/VarUnbound` object.
Reading leaves the Var unbound. `defonce` initializes a fresh declaration,
preserves bound nil and false, and skips initializer effects for a bound Var.
Unresolved names produce located compile errors. Direct ABI `binding-get`
raises an unbound-cell language error. The initialization
flag and existing cell identity remain intact across GC and redefinition.

The reference is ClojureScript c4295f303100bbf5afac449242d30bca1126f1a1,
core.cljc's :cljs declare macro, and compiler.cljc855–892's def emission. A
hash-bound partial review documents original Rust lowering; no upstream form
is copied. Generated licensed source retains25 files with an updated review
manifest hash. Runtime Var metadata and compiled macro execution remain pending.

Twenty-four shared primary observations are independently decoded after actual
Wasm execution. Native execution first loads the generated canonical core source
for its boolean function, enters the reference fixture namespace and forces GC
between cases. Independent review adds bound false preservation, old-closure reads
before and after initialization, failed initializer recovery, lexical/runtime
macro shadowing, and source metadata/phase/order checks. Tests cover unbound
reads, existing values, mutual fixed
functions, old closures/live cells, defonce, qualified names and catchable calls.
Located malformed declarations, unknown names, aliases/exclusions and compile
atomicity have separate native checks. The original regression failed on
unresolved declare; a second probe exposed the prior source unbound-read error.

Since #597 `tests/oracle/forward-declaration-cases.json` is recorded on JVM
Clojure by `scripts/oracle.py`. The prelude's `unbound?` checks for the platform's
unbound value. A `def` inside a skipped `defonce` initializer binds
its var to nil in Suss, where JVM Clojure leaves it unbound (#661).

```sh
python3 scripts/oracle.py --check
```

Declaration expression results remain explicitly unsupported, following the
existing initializerless-def boundary. Complete Var metadata/compiled macros,
source EmptyList/List/Cons/IndexedSeq, hashing/reduction and persistent rest/apply
remain unfinished. This import prerequisite does not close a milestone or issue.
