# Namespace-local compiled macros

Source modules prepare top-level `defmacro` declarations in the isolated compiled
Macro session. Following forms use the resulting transformer through the same
reader, analysis, IR and Wasm pipeline as imported macros and the compiled REPL.
Script and AOT batches share this declaration preparation path.

## Top-level `do` and macros that define macros

As in Clojure, the forms of a top-level `do` are top-level forms, and so is what
a top-level macro call expands to. Each is evaluated before the next is compiled,
so a later form can use a macro that an earlier one defined:

```clojure
(do (defmacro one [] 1)
    (one)) ;=> 1

(defmacro defconstant [name value]
  `(defmacro ~name [] ~value))

(defconstant two 2)
(two) ;=> 2
```

`ns`, `in-ns`, `require` and `use` work there too, in the REPL, in scripts and in
the files that `suss compile` is given. Their arguments must be quoted forms, not
computed ones, and `:reload` works only in a `require` that is its own input. A
file with a `-main` needs its `ns` form first, outside a `do`. A file that
another one requires can define macros in a `do`, but
must name its libraries in its `ns` form, and can't change its namespace later.

## Definitions a macro uses

A macro can call functions and read values that its namespace defines before it
is expanded, as in Clojure:

```clojure
(ns app)

(defn- double-form [x] `(* 2 ~x))

(defmacro doubled [x] (double-form x))

(doubled 21) ;=> 42
```

Macros run in a separate session. When a macro first uses a name of its
namespace, Suss compiles that definition again for the macro, with the
definitions it needs in turn. This works for `def`, `defn`, `defmulti` with its
methods, `defrecord`, `deftype` and `defprotocol` with their extensions, and
`declare`. A definition that no macro uses is never compiled for macros.

Each definition gets the values that names had where it stands, and later changes
follow in the order of the source, as in Clojure. After `(def n 1)`,
`(def m (inc n))` and `(def n 10)`, a macro that uses both sees 2 for `m` and 10
for `n`. At the REPL, a macro uses the newest definition, and one that macros
can't use affects only the macros that need it. If the input that defines a name
fails before it does so, macros keep the earlier value, as the program does.

These differences from Clojure follow from the separate session:

- A macro has its own copy of a namespace's values. If a macro changes an atom,
  the running program doesn't see it, and the reverse.
- An initializer with an effect runs again when a macro uses the definition. If
  the initializer needs something macros don't have, such as a file, the error
  names the definition: `app/config can't be used by a macro: …`.
- Initializers run for macros when they are needed, not in the order of the
  file. After `(def id1 (swap! counter inc))` and `(def id2 (swap! counter inc))`,
  a macro that uses `id2` first sees 1 for it.
- A macro sees only names that its code mentions, so `resolve` with a quoted or
  computed symbol doesn't find others. It also doesn't see methods that the
  namespace adds to another namespace's multimethod or protocol.
- A macro doesn't see other changes to a definition than new definitions,
  methods, protocol extensions, `derive`, `prefer-method` and the specs of
  `s/def` and `s/fdef`. For example, a
  top-level `(swap! registry assoc :k 1)` or `alter-var-root` changes only the
  running program. In a `do` or the expansion of a macro call, it does reach
  the macros that use something defined there, as when a macro defines a name and
  registers it. A library that another namespace's macros `require` is the
  exception: macros load its whole file, and again when it is reloaded.
- A macro doesn't see what `eval` defined, nor methods that a function adds when
  it is called, as in `(register! :key handler)`.
- When an input fails, Suss knows which definitions it reached, but not always
  which methods, extensions and other effects. After
  `(do (check!) (defmethod area :sq [_] 1))` fails in `check!`, macros have the
  method although the program doesn't. A definition that was not evaluated, also
  one in a condition that was false, counts as the place where the input
  stopped: macros don't have the methods of the same `do`, or what a reloaded
  file did after it.
- If a namespace is reloaded several times before a macro uses it, macros run
  only its last text. This shows if the file changes something that a reload
  keeps, such as a `defonce` atom.
- When a macro's code needs a definition that is not there yet, Suss prepares the
  code again after it supplies the definition. A macro that the code calls can
  then expand more than once, which shows if it counts its calls.

A definition that a macro uses is compiled twice and counts twice against the
[compilation limit](compilation-fuel.md).

## How it works

The transformer sees the relevant namespace declaration's imports in Macro
phase. Ordinary required functions and referred macros load under the existing
phase rules. Runtime initializers remain staged in Runtime and execute in their
original order. Multiple namespace declarations in a script retain their own
import scopes. Original forms, source origins, UTF-16 locations, metadata and
source filenames reach the transformer without printing or rereading its forms.
Reader rewrites retain their original input identity; unrelated source files with
matching byte ranges cannot select another module's declaration context.

Declaration journals retain previous compiled function bindings, macro exports,
compiler-catalog policy and provenance. Preparation failures restore those records.
Native module loading also retains the journal through artifact verification and
actual instantiation, so a linking failure cannot publish replacements. Installed
state remains after an initializer failure, following the existing session contract.
Successfully initialized Macro dependencies and arbitrary expansion-time effects
retain their established behavior; generated code may remain resident until reset.
Cache keys retain the loaded helper sources and each declaration's provenance;
incomplete helper initialization disables emission reuse. Native preparation and
source identity work use the configured compilation allowance.

The executing regressions are in `inline_module_macros`, the source metadata and
native frontend suites, and `portable::session::tests::namespace_local_macros_roll_back_on_real_link_failure`.
`results/m12-reader-followup/inline-source-origin-and-cache-work` records the 67
focused passing tests and exact inputs. The [archived execution notes][execution-archive] and GitHub issues retain the
full-suite, workspace, CI and review evidence and remaining limitations.

[execution-archive]: https://github.com/bobby/suss/blob/915be2fb1b8892b99a830d15bdf8a405e479c5f6/docs/roadmap/handoff.md
