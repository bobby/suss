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
