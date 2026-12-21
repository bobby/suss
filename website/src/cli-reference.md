# CLI & Project Reference

## Global Options

Global options come **before** the subcommand:

| Flag | Description |
| --- | --- |
| `--build-dir DIR` | Select the persistent build cache directory |
| `--no-cache` | Bypass the persistent build cache |
| `--expansion-fuel N` | Set macro expansion computation budget |
| `-h`, `--help` | Show CLI help |
| `-V`, `--version` | Show Suss version |

## Subcommands

### Evaluation & REPL

```sh
suss                             # Start the persistent compiled REPL
suss repl [--fuel N] [--compile-fuel N]
suss -e '(+ 1 2 3)'              # Evaluate an expression and print the result
suss script.sus                  # Run a Suss source file
suss -m app.core arg1 arg2       # Run app.core/-main with arguments
```

The REPL has no default fuel limit. Expressions run with `-e` default to
10,000,000 units per operation. Use `--fuel` to raise both evaluation and
compilation limits, or `--compile-fuel` to override just the compilation limit.

```sh
suss -e '(count (reduce conj [] (range 10000)))' --fuel 100000000000
# => 10000
```

### Compiling Components (`suss compile`)

```sh
# Project mode (reads deps.sus)
suss compile [--config deps.sus] [--world NAME] [--optimize]

# Single-file WIT component
suss compile app.sus -w api.wit --wit-world api -o app.wasm [--optimize]

# Multi-file namespace WIT component
suss compile -n app.core --src src -w api.wit --wit-world api -o app.wasm [--optimize]

# WASI CLI command component (-main)
suss compile -m app.core --src src -o app.wasm
```

### Running Components (`suss run`)

```sh
# Run a WASI CLI command component
suss run [--dir HOST::/GUEST] [--env NAME] [--allow-loopback] app.wasm [-- args...]

# Invoke an exported WIT function with typed CLI arguments
suss run library.wasm --invoke func-name arg1 arg2

# Invoke a WASI 0.3.1 HTTP service or middleware component
suss run --http /path [--next downstream.wasm] service.wasm
```

### Binaryen optimization

Optimization is off by default. Install [Binaryen 133 or later](installation.md)
and check both tools with `suss doctor`. With the [quickstart](quickstart.md)
math example, try the two paths separately.

```sh
suss compile math.sus -w math.wit --wit-world api --opt-level Os -o small.wasm
suss run small.wasm --invoke add 40 2
suss run --opt-level O2 math.wasm --invoke add 40 2
```

Both invocations return 42. Use `-O` or `--optimize` for O3, or select
`O2`, `O3` or `Os` with `--opt-level`. The compiler merges the core modules
before optimizing supported WIT exports. Only merged builds accept
`--closed-world`, which enables extra passes that assume all relevant
types and functions are known. See [compatibility](compatibility.md) for
restrictions on command components, imports and async calls.

For an existing component, place the flag before the path. The runner
optimizes top-level core modules individually, leaves nested components
intact and caches the result separately. It leaves the input file unchanged.
This mode does not support `--http` or `--closed-world`.

### Project Validation, Diagnostics, Cache & Analysis

```sh
suss check [--config deps.sus] [--world NAME]   # Validate project worlds & compile without writing outputs
suss doctor                                      # Verify WASI 0.3.1 worlds & Binaryen availability
suss cache info                                  # Show build cache path and size
suss cache clean                                 # Clear the persistent build cache
suss analyze [--emit forms|hir] [--pretty] FILE  # Emit reader forms or HIR as canonical EDN
```

## Project Configuration (`deps.sus`)

A project's `deps.sus` is an EDN map declaring source paths and one or more WIT worlds:

```clojure
{:src-paths ["src"]
 :worlds
 {:engine
  {:namespace pricing
   :wit "api.wit"
   :wit-world "engine"
   :exports {"suss:flagship/pricing#quote-order" pricing/quote-order
             "suss:flagship/pricing#quote-order-async" pricing/quote-order-async}
   :output "pricing.wasm"}}}
```

For a world that imports only WASI 0.3.1 interfaces, add `:imports :wasi`
to the world configuration. Suss derives bindings such as `client/send`,
`fields/make` and `response/new` from WIT. Host permissions still apply.
For custom names or other packages, use an explicit map such as
`:imports {"increment" host/increment}`.

Set `:optimize` at the project level or inside a world. A world inherits
the project setting unless it supplies its own. Use `true` or `:release`
for O3, an explicit level (`:O2`, `:O3`, `:Os`), or a map such as
`{:level :O2 :closed-world true}`. Use `false` or `:none` to opt out.
Explicit CLI settings take precedence for the selected worlds, including
`suss compile --no-optimize`.
