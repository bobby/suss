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
object monitors. These forms currently produce unresolved-name diagnostics.
See the [migration guide](core-migration.md#measure-time-and-protect-shared-state)
for alternatives.

```clojure
(time (+ 1 2))
;; unresolved time
```

```clojure
(locking [] 1)
;; unresolved locking
```

## Planned features

The [browser beta](https://github.com/bobby/suss/milestone/9) covers ES modules
and DOM, fetch and Promise integration. The [CSP extension](https://github.com/bobby/suss/milestone/10)
covers channels, buffers and `go` blocks. See the
[roadmap](https://github.com/bobby/suss/blob/main/ROADMAP.md) and
[GitHub milestones](https://github.com/bobby/suss/milestones) for current scope.

## Current Limitations

- **`--optimize` restrictions:** Binaryen `--optimize` (requires Binaryen 133+ on `PATH` or `SUSS_WASM_OPT`) is not yet supported with `--main` command components, synchronous WIT imports/resources, or async WIT imports; async WIT exports currently run on the unoptimized continuation profile. `suss run -O` optimizes embedded core modules individually without cross-module merging.
- **Verified host ecosystem:** End-to-end WIT hosting is currently tested on **Rust with Wasmtime**. Other Component Model hosts (Go, Python, JavaScript) require host support for both WasmGC and Component Model async and have not yet been verified.
- **Optional WASI timezone:** The pinned Wasmtime host does not yet provide `wasi:clocks/timezone@0.3.1`; `suss doctor` reports this explicitly.
- **Wasmtime WasmGC maturity:** Suss pins Wasmtime `51.0.0-rc.1` with `Collector::Copying`; host-driven cancellation of individual concurrent tasks awaits upstream Wasmtime support (`wasmtime#11833`).
