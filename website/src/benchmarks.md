# Performance & WasmGC Benchmarks

We measured [seven whole programs](#whole-programs-vs-jvm-clojure-1126)
against JVM Clojure and [four shared workloads](#five-clojure-runtimes)
across Suss, ClojureNative, JVM Clojure, ClojureScript and babashka.
Separate WasmGC experiments isolate the costs of maps, calls and casts.
The results describe specific builds, machines and workloads.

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

## Whole Programs vs. JVM Clojure 1.12.6

### M15 measurements

A ratio of 2× means the Suss program took twice as long. The
[original run](https://github.com/bobby/suss/actions/runs/44821818562) measured
[`166ed66646a34a19bc44939a8a7f75804cc9ec60`](https://github.com/bobby/suss/commit/166ed66646a34a19bc44939a8a7f75804cc9ec60)
on an Ubuntu 24.04 runner with four x86-64 vCPUs (Intel Xeon Platinum 8573C).
It used a Rust release build with Wasmtime 51.0.0-rc.1,
Cranelift 0.138.0-rc.1 and Clojure 1.12.6 on Temurin 21.0.13+9 with a 512 MiB heap.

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

### Developer Preview measurements

The [December 20 comparison](https://github.com/bobby/suss/actions/runs/50670345842)
ran the same seven programs on an Ubuntu 24.04 runner with four x86-64
vCPUs (Intel Xeon 6975P-C), Wasmtime 51.0.0-rc.1,
Cranelift 0.138.0-rc.1 and Clojure
1.12.6 on Temurin 21.0.13.1+2 with a 512 MiB heap. Both checkouts were
clean and passed the idle check. The base was
[`33c79e09f8a43a9f7868d1db8aaef65fa51c7bf3`](https://github.com/bobby/suss/commit/33c79e09f8a43a9f7868d1db8aaef65fa51c7bf3)
and the candidate was
[`e93e19486c2193aeadc148dba582c5f4766fa1f1`](https://github.com/bobby/suss/commit/e93e19486c2193aeadc148dba582c5f4766fa1f1).

| Program | Base / JVM | Candidate / JVM |
| --- | ---: | ---: |
| `fib` | 3.40× | 3.79× |
| `word-frequencies` | 7.99× | 7.31× |
| `transduce` | 15.84× | 15.27× |
| `lazy-pipeline` | 9.34× | 9.52× |
| `into-vector` | 9.02× | 8.86× |
| `into-map` | 5.29× | 5.30× |
| `string-build` | 3.70× | 3.90× |

**Five programs exceeded the 5× target on both revisions.** The comparison
failed that check. All seven changes in Suss execution time were within
each pair’s combined timing spread, and `string-build` allocated about 57 KB per
run, below the 200 KB limit.

The preview measurements used a different CPU and newer compiler revisions than M15. For
example, `transduce` took about 37 µs in Suss and 8.7 µs on the JVM in
M15, compared with 100 µs and 6.5 µs on the candidate. These measurements
alone cannot isolate the effect of the compiler from that of the machine.

### After restoring hot paths

The [December 22 comparison](https://github.com/bobby/suss/actions/runs/50966378686)
ran the same harness and inputs on an Ubuntu 24.04 runner with four x86-64
vCPUs (Intel Xeon Platinum 8573C). Both checkouts were clean and passed the
idle check. The base was
[`21d344370b41fff2301bd12e765ec9e40d8de245`](https://github.com/bobby/suss/commit/21d344370b41fff2301bd12e765ec9e40d8de245)
and the candidate was
[`8740593ba3515476d97531ef7635dae69912de22`](https://github.com/bobby/suss/commit/8740593ba3515476d97531ef7635dae69912de22).
Times are microseconds per run.

| Program | Base | Candidate | JVM | Base / JVM | Candidate / JVM |
| --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | 310.1 | 119.3 | 88.53 | 3.50× | 1.35× |
| `word-frequencies` | 330.7 | 223.6 | 53.24 | 6.21× | 4.20× |
| `transduce` | 123.6 | 34.6 | 7.23 | 17.10× | 4.79× |
| `lazy-pipeline` | 142.0 | 66.1 | 13.64 | 10.41× | 4.85× |
| `into-vector` | 133.6 | 63.1 | 13.78 | 9.70× | 4.58× |
| `into-map` | 351.5 | 211.9 | 65.17 | 5.39× | 3.25× |
| `string-build` | 138.2 | 96.7 | 38.17 | 3.62× | 2.53× |

All seven programs were within the 5× target and none regressed.
`string-build` allocated about 57 KB per run.

**The ratio depends on the runner's CPU.** Earlier revisions of the same
work measured `word-frequencies` at
[4.88× on a Xeon Platinum 8370C](https://github.com/bobby/suss/actions/runs/50909928147),
[4.67× on a Xeon 6973P-C](https://github.com/bobby/suss/actions/runs/50864003213)
and
[5.46× on a Xeon 6975P-C](https://github.com/bobby/suss/actions/runs/50943504473).
The program closest to 5× also changes with the CPU. The comparison
therefore fails a required program only past 6× and reports every program
over 5× as short of the target. The check that no program regresses beyond
the two revisions' timing spreads is unchanged.

## Five Clojure Runtimes

How long does it take to process 1,024 event IDs once a program is running?
We ran [the same four functions](https://github.com/bobby/suss/blob/44e71b0b0d328e377e20fa9fe737b5a89a1bf580/experiments/runtime-comparison/workloads.cljc)
on five hosts. Each function consumes a vector with 64 distinct IDs.

- **Histogram** counts events by ID in a persistent map and computes a weighted total.
- **Pipeline** increments the IDs, keeps even results and sums them with a transducer.
- **Vector** increments into a new persistent vector and sums its elements.
- **Text** renders each ID followed by a comma and counts the characters in the resulting string.

Times are **microseconds per 1,024 IDs**. Lower is faster. Parentheses
give the range of three process medians.

| Runtime | Histogram | Pipeline | Vector | Text |
| --- | ---: | ---: | ---: | ---: |
| Suss | 479.7 (474.5–703.6) | 185.1 (181.3–244.1) | 252.5 (251.0–280.3) | 314.8 (314.7–373.7) |
| ClojureNative | 478.2 (476.0–545.1) | 96.3 (96.3–103.6) | 203.9 (203.5–234.8) | 924.8 (919.5–962.4) |
| JVM Clojure | 81.6 (77.9–82.3) | 12.2 (6.9–12.5) | 22.2 (18.6–23.5) | 102.5 (81.7–103.8) |
| ClojureScript | 164.0 (163.3–171.5) | 33.5 (33.2–34.3) | 42.6 (42.5–42.7) | 81.8 (80.3–83.0) |
| babashka | 178.2 (175.6–178.3) | 34.8 (33.9–34.8) | 46.8 (46.5–47.1) | 153.8 (150.4–153.9) |

JVM Clojure had the lowest median for the three collection workloads.
ClojureScript had the lowest median for text. Suss and ClojureNative
had nearly identical histogram medians. Their order changed with the
workload. ClojureNative took about half as long as Suss on the pipeline,
while Suss took about a third as long on text.

### How to read the comparison

Each process ran the cases in table order. Each case had 20 warm-up
batches, then 15 timed batches of 128 iterations. We took the median per
process, then the median across three fresh processes per runtime. The
driver varied the order of runtimes. It checked the accumulated result
of every batch against an independent calculation. For text, that check
covers the length. Timers exclude compilation, startup and output. JIT
compilation and garbage collection during the timed batches can affect
the results.

We used the [Suss preview binary](https://github.com/bobby/suss/commit/7540bbd97c2bee8ebe69c2bc3686333573f5c945)
with Wasmtime 51.0.0-rc.1, ClojureNative (jank 0.1-alpha compiled ahead
of time with `-O 3`), Clojure 1.12.6 on Java 21, ClojureScript 1.12.145
with advanced optimizations on Node.js 26.8.2, and babashka 1.13.232.
The [reproduction guide](https://github.com/bobby/suss/tree/44e71b0b0d328e377e20fa9fe737b5a89a1bf580/experiments/runtime-comparison)
identifies the rolling jank build by its binary version and archive digest.

This was a local Linux run on an Intel Core i7-1165G7. All hosts were
restricted to logical CPUs 2 and 3, which share a physical core. Other
tests were running on the machine. Treat small differences cautiously.
The seven-program comparison above uses different inputs, hardware and
timing rules. Its 5× target applies only to that suite.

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

On this machine, lookups took about 1.2× as long as on HotSpot and
updates about 1.9×. The indirect call added little to either operation.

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

## What the Measurements Leave Out

- **Host calls.** In the tested engines, reading a `funcref` from a GC
  struct goes through `wasmtime_builtin_get_interned_func_ref`. Casting
  to a non-final supertype goes through `wasmtime_builtin_is_subtype`.
  The table measures the entire operation above the loop cost. The time
  spent in each helper alone was not measured.
- **Microbenchmarks.** The 5× target applies to the seven whole programs.
  The vector lookup above took over 4× as long as on the JVM. Individual
  operations such as cold protocol dispatch can have wider gaps.
- **Heap size.** Wasmtime's copying collector grows the heap when a
  collection cannot satisfy a pending allocation. For workloads that
  keep more than 64 MiB live, try increasing `SUSS_GC_INITIAL_MIB`.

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

Both floor crates pin Wasmtime 49.0.1. The other two call measurements
require newer versions of the `wat` parser as well. Use temporary copies
so the checkout stays clean for the whole-program harness.

```sh
measure_calls() (
  set -e
  probe=$(mktemp -d)
  trap 'rm -rf "$probe"' EXIT
  cp -R experiments/call-floor/src "$probe/"
  sed -e "s/^wasmtime = .*/wasmtime = \"=$1\"/" \
      -e "s/^wat = .*/wat = \"=$2\"/" \
      experiments/call-floor/Cargo.toml > "$probe/Cargo.toml"
  cd "$probe"
  cargo run --release -- 50000000
)
measure_calls 50.0.1 1.261.0
measure_calls 51.0.0-rc.1 1.263.0
```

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
