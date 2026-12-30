# Why Suss?

Suss exists to bring **true Clojure semantics** to the **WebAssembly Component Model**: a single, portable, capability-sandboxed target that runs in Wasmtime, embeds cleanly into polyglot hosts via typed WIT contracts, and runs in browsers as an ES module.

## How Suss Compares to Other Clojure Dialects

| Dialect | Runtime / Target | Core Strength | Where Suss Differs |
| --- | --- | --- | --- |
| **Clojure (JVM)** | HotSpot JVM | Peak JIT throughput, mature Java ecosystem | Heavy startup & RAM, no capability sandboxing, no Wasm/WIT story |
| **ClojureScript** | JS engines (V8, etc.) | Ubiquitous browser & Node reach | Binary64-only numbers, JS-host coupling, not polyglot WIT |
| **ClojureNative (Jank)** | Native C++ / LLVM | Native speed, seamless C/C++ interop | OS/arch-bound native binaries, no capability sandbox, no Component Model or browser target |
| **Suss** | **WasmGC + Component Model (WASI 0.3.1)** | **Full Clojure semantics + sandboxed, portable, polyglot WIT components** | Ahead-of-time Cranelift/WasmGC (no speculative JIT); cooperative channels and go blocks, typed browser imports instead of JavaScript interop |

## What Suss Is Great For

1. **Sandboxed, polyglot business logic & plugin engines (WIT libraries).**
   Embed expressive, immutable, `BigDecimal`-accurate domain rules—pricing engines, policy evaluators, workflow transforms, or user-authored plugins—inside Rust hosts with strict fuel bounds and typed WIT contracts, without embedding a JVM or V8. Hosts in other languages need WasmGC and Component Model async first; see the [verified hosts](compatibility.md#current-limitations).
2. **WASI 0.3.1 serverless, edge, and HTTP components.**
   Fast-starting, capability-sandboxed HTTP handlers, middleware, and CLI tools where explicit grants (`--dir`, `--env`, `--allow-loopback`) enforce least privilege by default.
3. **Isomorphic Clojure logic without JS numeric drift.**
   Full Clojure numbers (`Long`, `Double`, `BigInt`, `Ratio`, `BigDecimal`) and persistent data structures compiled to one portable WasmGC representation.
4. **Safe agent & untrusted-code execution.**
   A live persistent compiled REPL and AOT runtime with deterministic fuel limits, epoch interruption, bounded memory, and zero ambient host authority.
