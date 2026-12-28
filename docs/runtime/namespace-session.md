# Native namespace loading and reload

The compiled native REPL supplies `:load name`, `:reload name`, `:reload-all name`
and `:in-ns name`. These commands require exactly one namespace name. Loads and
reloads return nil to the command; initializer results are not displayed or
reevaluated. Load/reload preserves the caller's namespace and aliases; `:in-ns`
changes scope without claiming that a file has been loaded. Source roots use the
existing Session options (the command default is `src`).

In `suss repl` and `suss -e`, a top-level `require` loads a quoted namespace
or libspec and returns nil. It adds aliases and referrals to the current
namespace. Earlier aliases survive, and another require reuses the initialized
module. The same libspec options work in an `ns` declaration and here.

```clojure
(require '[clojure.string :as string])
(require '[clojure.set :refer [union]])
(string/join ", " (sort (union #{1 3} #{2})))  ; "1, 2, 3"
```

Both libraries ship as Suss source for the Runtime and Macro phases.
The [public signatures](../compatibility/library-publics.edn) correspond to
the [JVM cases](../../tests/oracle/expression-core-cases.json). String offsets
are UTF-16 units. Character literals are one-unit strings, so a literal string
replacement can mix characters and strings. Pattern replacements accept
numbered groups and functions over matches, using the Suss regex engine.

Interactive imports are resolved during compilation. Use quoted literal
specifications at top level. For changed source add `:reload` or `:reload-all`
to a `require` submitted as its own input, or use the commands above.
Computed library names and calls from inside functions are unsupported.
Use `:require` in the namespace declaration of a source module.

A successful top-level `ns` in an interactive submission provides that namespace
to subsequent `:require` clauses in the same session and phase. No backing file
is necessary. Inline declarations do not increment the loaded module count.
Multiple top-level namespace forms in one input switch the scope
of the following forms in source order. The compiler prepares the whole input
before running the first initializer. A compilation failure publishes none of
its namespaces. A namespace switch does not reset the evaluation fuel allowance.
An explicit reload still looks for source. Reloading an application graph
reuses the built-in `suss.wit` and `suss.result` libraries so that existing
values keep their types. Use `:reset` to reprovision those libraries.

```clojure
(ns provider)
(def f (fn [] 1))
(ns consumer (:require [provider :as p]))
(p/f) ; 1
```

`Session::load_namespace` initializes a module once. `reload_namespace(name,
false)` reads/compiles/initializes that module again while reusing already-loaded
dependencies. `reload_namespace(name, true)` recompiles its reachable dependency
graph in require order, including macro namespaces. Unrelated modules are not reinitialized. Both reuse live
binding cells. Global reads see new definitions, while captured old function
values retain their behavior and GC roots. `defonce` continues to skip already
initialized bindings during an explicit reload.

A reference to another user namespace's private Var fails during compilation,
before the call's arguments run. Qualified and unqualified reads within the
defining namespace remain valid. A new declaration with `^{:private false}`
makes subsequent reads public. The shipped core keeps its separate access
rules for helpers used by compiler-generated forms and macro expansions.

Graph preparation snapshots all sources, compiles every module and validates/links
every artifact before initialization. A compilation/link failure preserves the
previous loaded identities and bindings. Once reload execution begins, selected
identities are marked unloaded until their initialization succeeds. Earlier
arbitrary effects and successful dependencies are retained. A failing definition
initializer preserves its old binding, and a subsequent ordinary load retries
failed/unexecuted modules without replaying successful dependencies. The caller's
namespace scope is restored by staged preparation before initialization.

The supplied `suss.core`/`cljs.core` profile cannot be replaced by file reload;
`:reset` reprovisions it. This is an explicit host profile policy, not a claim
that source `^:reload` libspec metadata is implemented. That metadata remains an
unsupported diagnostic. Source-level macro imports, complete namespace/private
Var behavior, compiled macro caches and full M3 acceptance remain unfinished.
There is no new source/artifact cache: explicit reload reads a fresh immutable
snapshot rather than accepting stale compiled bytes. Full cache keys and macro
invalidation remain #14 work.

`cargo test -p suss-cli namespace_session --locked -- --test-threads=2` executes
four regressions: actual command once-only loading/reload and captures; changed
source, compile/initializer failure and retry; reachable dependency order with a
reverse-lexical effect trace and unrelated module preservation; deterministic
missing/mismatched namespace diagnostics and successful dependency reuse after
failed reload-all. Independent native Number decoding observes exact binary64
values, and existing command/session suites remain enabled.
