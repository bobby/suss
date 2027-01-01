# Compatibility and known limitations

Start with the [migration guide](core-migration.md) for changes to source
code. Use the [compatibility report](core-compatibility.md) to look up a
specific exclusion, adaptation or remaining difference.

Suss follows Clojure semantics with a portable WebAssembly runtime. The test
suite compares results with Clojure 1.12.6 and the vendored
[jank Clojure test suite](https://github.com/jank-lang/clojure-test-suite).
The compatibility report distinguishes passing assertions from known failures
and assertions that could not run.

## Try portable core functions

Run these examples in order in `suss repl`. The website verifier runs the
same forms against the CLI.

```clojure
(ns user (:require [clojure.string :as string] [clojure.set :as sets]))
;; => nil
```

```clojure
(string/join ", " (sort (sets/union #{"tea" "coffee"} #{"tea" "water"})))
;; => "coffee, tea, water"
```

```clojure
[(vec (for [x [1 2]] (inc x))) (let [a (atom 0)] (dotimes [_ 3] (swap! a inc)) @a) (condp = 3 3 :yes :no) (some-> "abcd" (subs 1 3))]
;; => [[2 3] 3 :yes "bc"]
```

```clojure
[(vec (sort-by count ["aa" "b"])) (vec (keep identity [nil 1])) (vec (distinct [1 1 2])) (frequencies [:a :a]) (nthnext [1 2] 1) (persistent! (pop! (transient [1 2])))]
;; => [["b" "aa"] [1] [1 2] {:a 2} (2) [1]]
```

```clojure
[(with-out-str (print "ok")) ((memoize inc) 1) (re-find #"b+" "abbc") (re-matches #"b+" "bb") (format "%05.2f" 3.14159)]
;; => ["ok" 2 "bb" "bb" "03.14"]
```

## Two excluded macros

The portable runtime cannot assume access to a monotonic clock, output or
object monitors. These forms are compile errors that name an alternative.
See the [migration guide](core-migration.md#measure-time-and-protect-shared-state)
for alternatives.

```clojure
(time (+ 1 2))
;; Unresolved Runtime name time. Suss leaves out time because ...
```

```clojure
(locking [] 1)
;; Unresolved Runtime name locking. Suss leaves out locking because ...
```

## Libraries Known to Work

CI runs these libraries' own tests against the unmodified artifacts from Maven
Central and Clojars. Add one to `deps.edn` with its `:mvn/version`.

| Library | Namespaces | Tests |
| --- | --- | --- |
| `org.clojure/data.zip` 1.1.1 | `clojure.data.zip`, `clojure.data.zip.xml` | All 9 pass |
| `org.clojure/tools.namespace` 1.5.1 | `clojure.tools.namespace.dependency` only | 7 of 9 pass (1) |
| `com.stuartsierra/dependency` 1.0.0 | `com.stuartsierra.dependency` | 7 of 9 pass (1) |
| `weavejester/dependency` 0.2.1 | `weavejester.dependency` | 8 of 11 pass (1) |
| `mvxcvi/arrangement` 2.1.0 | `arrangement.core` | All 8 pass |
| `dorothy/dorothy` 0.0.7 | `dorothy.core` | All 14 pass |

1. `topo-comparator` does not work. The libraries define its largest number only
   for the JVM and JavaScript. The tests left out are `t-topo-comparator-1`,
   `t-topo-comparator-2` and, for `weavejester/dependency`,
   `t-topo-comparator-3`.

Two test files needed a change. The one for `dorothy` chooses test code only for
the JVM and JavaScript. The one for `data.zip` requires `cljs.test` and prints
through JavaScript, so its `ns` form and its last lines were replaced. All of its
tests are kept. The other tests of `tools.namespace` are for namespaces that need
the JVM, so they don't run. The [list](https://github.com/bobby/suss/blob/main/tests/libraries/published.json)
records each change and the revision of every test file.

## Current Limitations

- **Libraries need portable source:** Suss reads `.cljc` and `.sus` files, not `.clj` or `.cljs`, and selects `:suss` or `:default` reader branches. It has no Java or JavaScript interop. Many libraries have only `:clj` and `:cljs` branches, so they do not load. See the [libraries that are known to work](#libraries-known-to-work), or check one with `suss compatibility -n NAMESPACE`.
- **`clojure.spec` has no generators:** `clojure.spec.alpha` works, but `s/gen`, `s/exercise` and `clojure.spec.test.alpha` need `test.check`, which Suss does not have. See [clojure.spec](https://github.com/bobby/suss/blob/main/docs/runtime/spec.md).
- **core.async has a Suss name:** channels and `go` blocks are in `suss.core.async`, not `clojure.core.async`:

  ```clojure
  (require '[suss.core.async :as async :refer [chan go <! >!]])
  ;; => nil
  ```

  ```clojure
  (let [c (chan 1)]
    (go (>! c (inc (<! c))))
    (async/offer! c 41))
  ;; => true
  ```

- **Tree-shaking is opt-in for components:** without `--tree-shake`, a component includes all of Clojure's core. Some unused definitions are still kept with it. See [Ship Less Code](projects.md#ship-less-code).
- **`--optimize` restrictions:** for components, Binaryen `--optimize` (requires Binaryen 133+ on `PATH` or `SUSS_WASM_OPT`) does not support `--main`, WIT imports or resources. Async exports work with it only when they return without suspending. Browser packages with imports or async exports are optimized one module at a time. `suss run -O` also optimizes embedded core modules individually, without merging.
- **Async components and providers:** native builds with async imports or exports cannot use `:providers`, `:host-imports` or `:required-imports` ([#921](https://github.com/bobby/suss/issues/921)).
- **Browser boundary:** exports accept and return scalars, strings and byte lists. See the [browser limits](browser.md#limits).
- **Verified host ecosystem:** End-to-end WIT hosting is currently tested on **Rust with Wasmtime**. Browsers are supported through [Suss's own ES module packages](browser.md). Other Component Model hosts (Go, Python, JavaScript) require host support for both WasmGC and Component Model async and have not yet been verified.
- **Optional WASI timezone:** The pinned Wasmtime host does not yet provide `wasi:clocks/timezone@0.3.1`; `suss doctor` reports this explicitly.
- **Wasmtime WasmGC maturity:** Suss pins Wasmtime `52.0.1` with `Collector::Copying`; host-driven cancellation of individual concurrent tasks awaits upstream Wasmtime support (`wasmtime#11833`).
