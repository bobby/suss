# Performance & WasmGC Benchmarks

Suss compiles Clojure ahead-of-time to **WebAssembly GC (WasmGC)** and runs on **Wasmtime / Cranelift**—with **no speculative JIT** and **no JVM**. During Milestone 15, we profiled Suss end-to-end against JVM Clojure 1.12.6, redesigned the calling convention and dispatch paths, and measured the WasmGC platform floor directly.

## Architecture Behind the Numbers

1. **Clojure's numeric tower on WasmGC ([ADR-0003](https://github.com/bobby/suss/blob/main/docs/adr/0003-clojure-numeric-tower.md)):**
   Small 64-bit longs (−2³⁰ to 2³⁰−1) live unallocated in `i31ref` (with sentinels `nil`/`false`/`true`/`undefined` outside `i31`), larger longs and doubles are boxed `i64`/`f64` structs, and locals stay unboxed `i64`/`f64` wherever the compiler proves their type. Wasmtime runs with `Collector::Copying` and a 64 MiB initial GC heap (`SUSS_GC_INITIAL_MIB` overrides).
2. **Typed per-arity calling convention ([ADR-0004](https://github.com/bobby/suss/blob/main/docs/adr/0004-calling-convention.md)):**
   Replaced the universal `(env, args-array)` dispatcher with a shared `$closure` supertype and an immutable `$code` struct carrying typed entries `e0`..`e8` plus `spread`, called via `call_ref`. Wrong-arity entries point straight to shared `arity-error-k` helpers—shrinking call sites from 280–490 bytes to ~30 bytes and eliminating argument array allocation on every call.
3. **Direct linking & inline fast paths:**
   Shipped core and AOT user code direct-link static function entries (9 instructions per call on Wasmtime). Dynamic var reads check binding frames only for dynamic cells; keywords are interned so keyword `=` is pointer identity (**2.23 ns**); `nil?`, `identical?`, `=`, `hash` for `i31` longs, and monomorphic protocol/named-read/object-method sites use cached fast paths.
4. **Whole-component Binaryen optimization ([ADR-0005](https://github.com/bobby/suss/blob/main/docs/adr/0005-binaryen.md)):**
   `suss compile --optimize` merges runtime, bindings, fragments, and adapter via `wasm-merge` and optimizes with `wasm-opt -O3` (Binaryen ≥ 133), reducing shipped component size by ~29% and startup latency.
5. **Clean layer boundaries ([ADR-0006](https://github.com/bobby/suss/blob/main/docs/adr/0006-implementation-boundaries.md)):**
   Observable language policy lives in Suss; analysis, lowering, and WIT generation live in Rust; handwritten Wasm is restricted to narrow machine primitives and guarded fast paths.

## M15 Final Whole-Program Benchmarks vs. JVM Clojure 1.12.6

Measured on the final M15 quiet CI run ([run 44821818562](https://github.com/bobby/suss/actions/runs/44821818562), PR head commit `166ed666` / tree `cd0d199e5`, merged to `main` as `f92e886fd`; release build on `ubuntu-24.04`, Wasmtime/Cranelift vs. JVM Clojure 1.12.6):

| Whole-Program Benchmark | Suss / JVM Ratio | Gate (≤ 5.0× JVM) |
| --- | ---: | --- |
| `fib` | **0.94×** | Pass (faster than JVM) |
| `string-build` | **2.36×** | Pass (61 KB/run; 55.5× less allocation vs. M15-15) |
| `into-map` | **3.93×** | Pass |
| `into-vector` | **4.06×** | Pass |
| `transduce` | **4.29×** | Pass |
| `word-frequencies` | **4.35×** | Pass |
| `lazy-pipeline` | **4.78×** | Pass |

Cumulative M15 gains over the M15-02 baseline: **9.8×–83.6× fewer user-space instructions** across the seven programs; keyword `=` at **2.23 ns**; vector `nth` at **27.13 ns**.

## Platform Floor Experiments (WasmGC on Wasmtime)

To separate Suss's own overhead from Wasmtime's current WasmGC implementation, we built two standalone microbenchmark experiments:

### 1. HAMT Floor (`experiments/hamt-floor`)
A hand-written WasmGC persistent hash map (`PersistentHashMap` bitmap-indexed trie with `Murmur3.hashLong`) on Apple M3 Pro, Wasmtime 49.0.1 vs. JVM Clojure 1.12.6 (Java 21.0.2), 1,024 keys:

| Operation | JVM Clojure | WasmGC Floor (direct) | WasmGC Floor (`call_ref`) |
| --- | ---: | ---: | ---: |
| `get` | 18.9 ns | **23.2–23.4 ns** (1.2× JVM) | **22.4–22.6 ns** (1.2× JVM) |
| `assoc` | 64.6 ns | **119–120 ns** (1.9× JVM) | **118–121 ns** (1.9× JVM) |

**Takeaway:** WasmGC on Wasmtime is capable of running persistent hash map lookups within **1.2×** of HotSpot and updates within **1.9×**, even with indirect `call_ref` dispatch.

### 2. Call & Cast Floor (`experiments/call-floor`)
Measured on Apple M3 Pro across Wasmtime 49.0.1, 50.0.1, and 51.0.0-rc.1 (ns/op less control):

| Operation | Wasmtime 49.0.1 | Wasmtime 50.0.1 | Wasmtime 51.0.0-rc.1 |
| --- | ---: | ---: | ---: |
| `cast_final` (`ref.test` final struct) | 0.00 ns | 0.00 ns | 0.00 ns |
| `cast_super` (`ref.test` non-final supertype) | 3.27 ns | 3.59 ns | 3.50 ns |
| `callref_global` (`call_ref` from global) | 0.79 ns | 0.82 ns | 0.80 ns |
| `callref_struct` (`call_ref` from GC struct field) | 8.41 ns | 8.45 ns | 11.22 ns |
| `call_indirect` (table call) | 0.82 ns | 0.91 ns | 0.95 ns |

## Honest Caveats

- **Engine host calls remain on polymorphic calls:** In Wasmtime 49–51-rc1, reading a `funcref` from a GC struct calls `wasmtime_builtin_get_interned_func_ref` (~8.4–11.2 ns) and casting to a non-final supertype calls `wasmtime_builtin_is_subtype` (~3.3–3.6 ns). Per ADR-0004, Suss uses WasmGC as designed rather than contorting the ABI around one engine; as Wasmtime inlines these operations (and on V8/TurboFan today), Suss picks up the speedup automatically.
- **Standalone microbenchmarks vs. whole programs:** The ≤ 5× gate applies to the seven whole-program benchmarks above; individual polymorphic microbenchmarks (such as cold protocol dispatch or unspecialized map operations) can still show wider spreads until type-directed specialization and upstream Wasmtime inlining land.
- **Collector tuning:** Wasmtime's copying collector grows the heap only when a collection cannot satisfy the pending allocation; programs keeping large live heaps (> 64 MiB) should set `SUSS_GC_INITIAL_MIB` accordingly.

## Reproducing the Benchmarks

From a repository checkout:

```sh
# 1. Run the HAMT WasmGC floor experiment
(cd experiments/hamt-floor && cargo run --release -- copying 20000000 5)

# 2. Compare with JVM Clojure (requires Clojure CLI / JDK)
(cd experiments/hamt-floor && clojure -M jvm.clj 20000000 5)

# 3. Run the Wasmtime call/cast floor experiment
(cd experiments/call-floor && cargo run --release -- 50000000)

# 4. Run the Suss vs. JVM Clojure 1.12.6 whole-program benchmark harness
#    (requires Java 21 + Clojure CLI 1.12.6 on PATH, e.g. `clojure -M -e '(clojure-version)'`)
cargo build --release --locked -p suss-cli --bin suss
python3 scripts/performance_bench.py wait --output /tmp/suss-idle.json
python3 scripts/performance_bench.py run \
  --source . \
  --executable target/release/suss \
  --output /tmp/suss-bench \
  --idle /tmp/suss-idle.json
```

In CI, labeling a PR with `performance-programs` runs the full quiet comparison
harness (`.github/workflows/performance.yml`) on a dedicated `ubuntu-24.04`
runner against JVM Clojure `1.12.6.1673` on Temurin Java 21. Before cutting the
public Developer Preview tag, this table will be re-verified against the tagged
release commit.
