# Reactivated original compiled support tests

Based on 677340c. The PR231 integration2 failure is retained: the obsolete
unsupported comp diagnostic failed after full comp was imported. Exactly seven
original tests are reactivated with unchanged sources and result assertions:
comp/debug-comp (12), partial (15), fn keys (30), defn keys (10), fn map alias
(12), multi-arity map (20). Their corresponding unsupported rows alone are
removed; all 30 other diagnostic rows and ignored tests remain unchanged.

A ten-case corpus, `tests/oracle/compiled-support-reactivation-cases.json`,
confirms each original expression, plus ordered composition/partial effects and
captures, eager parameter defaults and zero/map arities. It was first recorded
on pinned ClojureScript under Node; since #597 `scripts/oracle.py` records it on
JVM Clojure, and the duplicate debug-comp case is gone. `compile_expr.rs` checks
that every case prints as JVM Clojure's in both session phases after GC, and
through the compiled-expression caller. This is not evidence of let/loop
destructuring, lazy-seq, range, missing macros or M4 completion.

The historical raw evidence and freeze receipt are in evidence/; the receipt's
hashes name the ClojureScript runner, since deleted.

Author checks: 272 Python tests passed (22.486s); core-import --check verifies
360 files; Rustfmt parsed the full Rust test without rewriting old formatting;
diff check passed. Updating comp/partial review references requires regenerating
the import manifest's review hash/semantic-test metadata. The generated core
source and all extracted whole forms are unchanged. Four committed bootstrap
artifacts are unchanged and stale against this manifest; the parent must
regenerate before frozen native validation. Initial verification rejected the
external submodule symlink (escaping repository); corrected with a local exact-pin
clone. A later check correctly rejected stale review metadata, then regeneration
and check passed. Neither failure is a passing gate.
