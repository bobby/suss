# 5-Minute Quickstart

Once `suss` is on your `PATH` (see [Installation](installation.md)), you can evaluate expressions, use the persistent compiled REPL, compile a WIT library, create a project, and run a WASI 0.3.1 HTTP component.

## 1. Evaluate an Expression

```sh
suss -e '(+ 1 2 3)'
# => 6

suss -e '(= (+ 0.1M 0.2M) 0.3M)'
# => true

suss -e '(+ 1/3 2/3)'
# => 1N
```

## 2. Use the Persistent Compiled REPL

Start the REPL with `suss repl` (or just `suss`). Every form compiles to WasmGC and shares one long-lived runtime store:

```clojure
(def cart [{:sku "WIDGET-A" :unit-price 19.99M :qty 3}
           {:sku "CABLE-B"  :unit-price 0.10M  :qty 2}])

(defn subtotal [items]
  (reduce (fn [acc {:keys [unit-price qty]}]
            (+ acc (* unit-price (bigdec qty))))
          0M
          items))

(subtotal cart)
;; => 60.17M
```

The usual helpers work at the prompt: `(doc map)`, `(source my.ns/f)`, `(apropos "split")`,
`(dir clojure.string)`, and `*1` and `*e` for the last result and error. Press Ctrl-C
to stop a running expression.

## 3. Compile a WIT Library

Create `math.wit`:

```wit
package demo:math;

world api {
  export add: func(a: s64, b: s64) -> s64;
}
```

Create `math.sus`:

```clojure
(ns math)

(defn ^:export add [a b]
  (+ a b))
```

Compile and invoke it:

```sh
suss compile math.sus -w math.wit --wit-world api -o math.wasm
suss run math.wasm --invoke add 40 2
# => 42
```

Add `--optimize` (with Binaryen 133+ installed) to merge and optimize the component with `wasm-opt -O3`.

## 4. Create a Project

`suss new` creates a project with a `deps.edn`, shared `.cljc` source and a test.

```sh
suss new app demo/hello
cd hello
suss -M:run
# => 42
suss -A:test test
```

Continue with [Projects & Dependencies](projects.md) to add libraries, build
components and connect your editor, or [Browser Packages](browser.md) to build for the web.

## 5. Run the Full Flagship Demo

The repository includes a complete end-to-end flagship demo in `examples/flagship/` covering:
1. A persistent compiled REPL session (`repl-demo.sus`).
2. A Suss WIT pricing engine (`pricing/`) using records (`defrecord`), variants, options, nominal `Result`s, exact `BigDecimal` math, and both sync and async WIT exports—invoked from a Rust Wasmtime host (`host/`).
3. A WASI 0.3.1 HTTP service (`http-service/`) serving `/health`, `/quote`, and 404 responses via `suss run --http`.

From a repository checkout:

```sh
./examples/flagship/verify.sh
```
