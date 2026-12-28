# Four workloads on five Clojure runtimes

[The benchmark guide](../../website/src/benchmarks.md#five-clojure-runtimes)
reports the results. This experiment measures the time to process a batch
once the program is running. It excludes startup, source compilation,
component instantiation and printing. The separate seven-program JVM
comparison uses a different harness and remains the performance check.

## Run on Linux

Put the following tools on `PATH`. The versions below identify the measured
builds. The Clojure CLI downloads the dependencies pinned in
[deps.edn](deps.edn) on first use.

| Tool | Measured configuration |
| --- | --- |
| `suss` | [Linux x86-64 release build](https://github.com/bobby/suss/actions/runs/50676770787) at `7540bbd97c2bee8ebe69c2bc3686333573f5c945`, Wasmtime 51.0.0-rc.1, default compilation |
| `jank` | [ClojureNative](https://jank-lang.org/blog/2026-12-11-clojurenative/) 0.1-alpha, Linux x86-64, native executable built with `-O 3` |
| `clojure`, `java` | CLI 1.12.6.1673, Clojure 1.12.6 on Temurin 21.0.13+9, 512 MiB maximum JVM heap |
| `node` | Node.js 26.8.2 running ClojureScript 1.12.145 with advanced optimizations |
| `bb` | [babashka 1.13.232](https://github.com/babashka/babashka/releases/tag/v1.13.232), Linux x86-64 static build |
| `python3` | Standard library only, tested with Python 3.14.8 |

The [jank packages](https://book.jank-lang.org/getting-started/01-installation.html)
are rolling builds. The Arch archive used here had SHA-256
`6b7ee108c56c30259724e42e4d543781d548a2bf6ffea2061e5966242d7483c0`.
Check `jank print-binary-version` against
`x86_64-unknown-linux-gnu-6b03df0a2c7b9ed136bffd5db5f9cbcf06c498636d67f1a06c270137e212100b`
before comparing runs. Later versions may use a different command name.

From the repository root, with CPU IDs adjusted for your machine, run

```sh
results=$(mktemp -d)
RAYON_NUM_THREADS=2 taskset -c 2,3 python3 experiments/runtime-comparison/compare.py \
  --output "$results/samples"
```

The driver compiles in a temporary directory, records tool versions and
writes one file per process in the output directory. Each file contains
semicolon-separated pairs of elapsed nanoseconds and checksum, in workload
order. Keep these files outside the repository.

## Measurement

The driver wraps the same [workloads.cljc](workloads.cljc) in small host
adapters. Each process builds one input vector of 1,024 IDs,
`(mod (* 17 i) 64)` for `i` from 0 through 1,023. It then runs each case
in order. Each batch processes that vector 128 times, accumulating the
results. Python checks every batch against an independent calculation.

| Case | Work per iteration | Expected result |
| --- | --- | ---: |
| Histogram | Count IDs with persistent map updates, then weight each count by one plus the square of its ID | 1,366,528 |
| Pipeline | Transduce increment, even filter and sum | 16,896 |
| Build vector | Increment into a persistent vector and sum its elements | 33,280 |
| Render | Convert each ID to decimal followed by a comma, concatenate and count characters | 2,912 |

Suss reads the WASI monotonic clock. ClojureNative uses the clock behind
`time`. Clojure and babashka use `System/nanoTime`, and Node uses
`performance.now()`. Each timer brackets a complete batch, including the
loop, calls and collection work. A garbage collection during a batch counts.

The first twenty batches per workload warm the runtime. The driver takes
the median of the next fifteen, divides by 128 and converts to microseconds.
It launches each host three times, serially in the table order, reverse
order and a rotation by two. The reported value is the median of those
three process medians. No samples are removed based on speed.

## Component size and cold execution

Put the native Suss executable under test on PATH. Use a fresh output directory
and the repository's pinned Binaryen tools for the size variant.

```sh
python3 experiments/runtime-comparison/compare.py --artifacts full core linked size --output target/artifacts
```

Each row uses a new compiler process with the build cache disabled. Startup
includes launching a new CLI, component compilation by Wasmtime, instantiation,
execution and process exit. The harness checks the returned value before
recording bytes. Timings include OS cache effects and process overhead. Use
multiple runs on the same idle machine for timing comparisons.

The full variant disables pruning, core uses only the legacy bootstrap pass,
linked enables whole-program pruning, and size adds Binaryen Os. Compare empty,
unused and stdlib with noop to isolate the cost of selecting a library from the
cost of retaining a function. The module sizes count embedded module payloads.
Component overhead includes section framing, types, wiring and provenance.
Merged modules are reported together because their input boundaries are lost.
Gzip uses level 9 and zero mtime. The JSON receipt includes tool identities.

For a smaller run, append `--fixtures noop empty unused stdlib`. The available
fixtures are noop, arithmetic, string, map, empty, unused, called, stdlib, async
and command.

Use `--artifacts linked --fixtures noop empty unused --check-budgets` for
a focused size check. The linked no-op limits are 2,320,000 raw bytes and
545,000 bytes with gzip level 9. Adding an unused function must leave the
runtime, bindings, bootstrap and required library module lengths unchanged
and must not increase the raw component size. Source fingerprints can change
compressed lengths. The driver writes the receipt even if a limit fails.

For the separate browser measurements, set `SUSS_TREE_SHAKE=1` or
`SUSS_TREE_SHAKE=0` to choose an explicit Suss policy across the package and
counter builds. Leave it unset to measure the browser default.

For a smaller browser comparison using the existing counter package, install
the test dependencies with `npm ci` and use the browser test environment.

```sh
SUSS_BROWSERS=chromium node --test --test-name-pattern='explicit tree shaking' tests/browser/package.test.mjs
```

Set `SUSS_CLI` to the executable under test (default `target/debug/suss`).
This case measures two cold package builds with explicit policies. It sums
the raw and individually gzip-compressed Wasm files listed in each package
manifest, excluding JavaScript and declarations. Browser startup runs from
ES module import through the first successful tick over local HTTP. It also
checks fresh-instance isolation and the string and integer exports.
