# Performance & WasmGC Benchmarks

How much time does a Suss program spend in generated code, and how much
comes from Wasmtime's implementation of WebAssembly GC? We measured seven
Clojure programs on both runtimes, then isolated map operations, calls and
casts in small WasmGC modules. The results below describe the recorded builds.
Hardware, engine version and workload all affect the ratios.

## Architecture Behind the Numbers

1. [Numeric tower](https://github.com/bobby/suss/blob/main/docs/adr/0003-clojure-numeric-tower.md).
   Longs from −2³⁰ to 2³⁰−1 fit in an `i31ref`. Larger longs and doubles
   use boxed values. When the compiler proves a local's type, it can keep
   the number in an `i64` or `f64` local.
2. [Calling convention](https://github.com/bobby/suss/blob/main/docs/adr/0004-calling-convention.md).
   A closure has typed entries for zero through eight arguments. A fixed-arity
   call in that range can pass the arguments directly. Larger calls build an
   argument array and use the `spread` entry.
3. Direct linking. Where a function is known at compile time, the compiler
   can call its entry directly. For dynamic calls, monomorphic call sites can
   reuse a cached protocol or method lookup.
4. [Binaryen](https://github.com/bobby/suss/blob/main/docs/adr/0005-binaryen.md).
   For supported WIT exports, `suss compile --optimize` merges the component's
   core modules with `wasm-merge` and runs `wasm-opt -O3`. The comparison
   below uses the default compilation path. It does not require Binaryen.
5. [Implementation boundaries](https://github.com/bobby/suss/blob/main/docs/adr/0006-implementation-boundaries.md).
   Suss defines language behavior. Rust handles analysis, lowering and WIT
   bindings. Direct Wasm emission covers low-level primitives and ABI glue.

## M15 Final Whole-Program Benchmarks vs. JVM Clojure 1.12.6

A ratio of 2× means the Suss program took twice as long. The
[original run](https://github.com/bobby/suss/actions/runs/44821818562) measured
[`166ed66646a34a19bc44939a8a7f75804cc9ec60`](https://github.com/bobby/suss/commit/166ed66646a34a19bc44939a8a7f75804cc9ec60)
on an Ubuntu 24.04 runner with four x86-64 vCPUs (Intel Xeon Platinum 8573C).
It used a Rust release build with Wasmtime/Cranelift 51.0.0-rc.1 and
Clojure 1.12.6 on Temurin 21.0.13+9 with a 512 MiB heap.

The harness starts after one minute with load at or below 0.75. It measures
each Suss case at two loop counts and divides the difference between best
times by the extra iterations. This discounts process startup. It uses three
runs per count and increases the count until the difference is at least
0.5 seconds. JVM times use the best of seven runs after warm-up.
The comparison measures execution, excluding source compilation.

| Whole-Program Benchmark | Suss / JVM Ratio | Gate (≤ 5.0× JVM) |
| --- | ---: | --- |
| `fib` | **0.94×** | Pass (faster than JVM) |
| `string-build` | **2.36×** | Pass (about 61 KB allocated per run) |
| `into-map` | **3.93×** | Pass |
| `into-vector` | **4.06×** | Pass |
| `transduce` | **4.29×** | Pass |
| `word-frequencies` | **4.35×** | Pass |
| `lazy-pipeline` | **4.78×** | Pass |

The same run measured keyword equality at 2.2 ns in Suss and 5.35 ns on
the JVM. Vector `nth` took 27.1 ns and 6.54 ns respectively. The relative
cost depends on which operations dominate a workload.

## Platform Floor Experiments (WasmGC on Wasmtime)

To separate Suss's own overhead from Wasmtime's current WasmGC implementation, we built two standalone microbenchmark experiments:

### 1. HAMT Floor (`experiments/hamt-floor`)

The [recorded experiment](https://github.com/bobby/suss/blob/c614090fb0d2f59a4229b0718142eddabe15460f/experiments/hamt-floor/results/run_m3pro.txt)
used `ebda997f10f49c02779d95017d454b6f16f8f70d` plus the experiment
published in `c614090fb0d2f59a4229b0718142eddabe15460f`. It ran 20 million
iterations, best of five, with the copying collector and a 64 MiB initial
heap on macOS 26.5. Other sessions were active and run times varied by up
to 50%. Treat the ratios as approximate.

The map is a hand-written WasmGC bitmap-indexed trie with 1,024 keys.
The table shows the three repeated Wasmtime 49.0.1 runs at the end of the
recording, after subtracting the control loop. The JVM column uses Clojure
1.12.6 on Java 21.0.2, also less control. Both ran on an Apple M3 Pro.

| Operation | JVM Clojure | WasmGC Floor (direct) | WasmGC Floor (`call_ref`) |
| --- | ---: | ---: | ---: |
| `get` | 18.9 ns | **23.2–23.4 ns** (1.2× JVM) | **22.4–22.6 ns** (1.2× JVM) |
| `assoc` | 64.6 ns | **119–120 ns** (1.9× JVM) | **118–121 ns** (1.9× JVM) |

**Takeaway:** WasmGC on Wasmtime is capable of running persistent hash map lookups within **1.2×** of HotSpot and updates within **1.9×**, even with indirect `call_ref` dispatch.

### 2. Call & Cast Floor (`experiments/call-floor`)

The [call experiment](https://github.com/bobby/suss/blob/3e2741fad4d61e260b470acbc451d44531191315/experiments/call-floor/results/run_m3pro.txt)
in `3e2741fad4d61e260b470acbc451d44531191315` ran on macOS 26.5.
Each number is the best of five runs at 50 million iterations, less the
control loop. Zero means no measurable extra cost at this precision.

Measured on Apple M3 Pro across Wasmtime 49.0.1, 50.0.1, and 51.0.0-rc.1 (ns/op less control):

| Operation | Wasmtime 49.0.1 | Wasmtime 50.0.1 | Wasmtime 51.0.0-rc.1 |
| --- | ---: | ---: | ---: |
| `cast_final` (`ref.test` final struct) | 0.00 ns | 0.00 ns | 0.00 ns |
| `cast_super` (`ref.test` non-final supertype) | 3.27 ns | 3.59 ns | 3.50 ns |
| `callref_global` (`call_ref` from global) | 0.79 ns | 0.82 ns | 0.80 ns |
| `callref_struct` (`call_ref` from GC struct field) | 8.41 ns | 8.45 ns | 11.22 ns |
| `call_indirect` (table call) | 0.82 ns | 0.91 ns | 0.95 ns |

## Honest Caveats

- **Engine host calls remain on polymorphic calls:** In Wasmtime 49–51-rc1, reading a `funcref` from a GC struct calls `wasmtime_builtin_get_interned_func_ref` (~8.4–11.2 ns) and casting to a non-final supertype calls `wasmtime_builtin_is_subtype` (~3.3–3.6 ns). Per ADR-0004, Suss uses WasmGC as designed rather than contorting the ABI around one engine; the measured costs may change in newer engines.
- **Standalone microbenchmarks vs. whole programs:** The ≤ 5× gate applies to the seven whole-program benchmarks above; individual polymorphic microbenchmarks (such as cold protocol dispatch or unspecialized map operations) can still show wider spreads until type-directed specialization and upstream Wasmtime inlining land.
- **Collector tuning:** Wasmtime's copying collector grows the heap only when a collection cannot satisfy the pending allocation; programs keeping large live heaps (> 64 MiB) should set `SUSS_GC_INITIAL_MIB` accordingly.

## Reproducing the Benchmarks

Use a clean Linux checkout with Rust 1.99, Python 3, Java 21 and
[mise](https://mise.jdx.dev/) on `PATH`. The harness reads `/proc/cpuinfo`.
Java and Clojure are needed only for the JVM comparison. Run these commands
from the repository root in one shell. Keep the machine quiet while measuring.

```sh
export MISE_CLOJURE_VERSION=1.12.6.1673
mise install clojure@1.12.6.1673
mise exec -- clojure -M -e '(assert (= "1.12.6" (clojure-version)))'
(cd experiments/hamt-floor && cargo run --release -- copying 20000000 5)
(cd experiments/hamt-floor && mise exec -- clojure -M jvm.clj 20000000 5)
(cd experiments/call-floor && cargo run --release -- 50000000)
```

Both floor crates pin Wasmtime 49.0.1. To reproduce the two other call
columns, change the exact Wasmtime pin in a separate copy of
`experiments/call-floor/Cargo.toml` to `=50.0.1` or `=51.0.0-rc.1` and rerun
the call experiment there. Keep the main checkout clean.

For the whole-program comparison, record the checkout revision, use a fresh
output directory and start the run immediately after the idle check passes.

```sh
git rev-parse HEAD
export JAVA_TOOL_OPTIONS=-Xmx512m
export SUSS_FUNCTION_NAMES=1
cargo build --release --locked -p suss-cli --bin suss
results=$(mktemp -d)
python3 scripts/performance_bench.py wait --output "$results/idle.json" && \
python3 scripts/performance_bench.py run \
  --source . \
  --executable "${CARGO_TARGET_DIR:-target}/release/suss" \
  --output "$results/bench" \
  --idle "$results/idle.json"
```

The harness prints the comparison and records the source revision, machine,
tool versions and completion flag in `$results/bench/receipt.json`. Inspect
`jvm.json` and `suss.json` in that directory for individual measurements.
In CI, the `performance-programs` label runs the same harness on both the PR
base and head, then checks the seven ratios and timing and allocation regressions.
