# CLI & Project Reference

## Global Options

Global options come **before** the subcommand:

| Flag | Description |
| --- | --- |
| `--build-dir DIR` | Select the persistent build cache directory |
| `--no-cache` | Bypass the persistent build cache |
| `--expansion-fuel N` | Set macro expansion computation budget |
| `-A:dev:test` | Select project aliases for a command |
| `-M:alias` | Run an alias's `:main-opts`, then pass the remaining arguments |
| `-X:alias [ns/fn]` | Call a function with EDN key/value arguments |
| `-T:alias [ns/fn]` | Call a tool, without the project's own paths and dependencies |
| `-P` | Download dependencies only |
| `--locked` | Require a matching `suss.lock.edn` |
| `--offline` | Use only downloaded dependencies |
| `-Sdeps EDN` | Add project data from a map or a file |
| `-Srepro` | Ignore user configuration (`~/.suss/deps.edn`) |
| `--clojure-user` | Also read `~/.clojure/deps.edn` |
| `--allow-build` | Let `suss deps prep` and build tasks run project code |
| `-Spath`, `-Stree`, `-Strace`, `-Sdescribe` | Show source paths, the dependency graph, how versions were chosen, or the whole configuration |
| `--config FILE` | Select a project manifest |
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

The REPL and source files have no default evaluation limit. Expressions run with `-e` default to
10,000,000 units per operation. Compilation has a limit of 1,000,000,000 units per
input, except in the REPL, where it has none. Use `--fuel` to set both the evaluation
and compilation limits, or `--compile-fuel` to set just the compilation limit.

```sh
suss -e '(count (reduce conj [] (range 10000)))' --fuel 100000000000
# => 10000
```

### Compiling Components (`suss compile`)

```sh
# Project mode (reads deps.edn)
suss compile [--build NAME | --world :NAME] [--tree-shake] [--optimize] [--compile-fuel N]

# Single-file WIT component
suss compile app.sus -w api.wit --wit-world api -o app.wasm [--optimize]

# Multi-file namespace WIT component
suss compile -n app.core --src src -w api.wit --wit-world api -o app.wasm [--optimize]

# WASI CLI command component (-main)
suss compile -m app.core --src src -o app.wasm

# Browser ES module package
suss compile --target browser -n app.core -w api.wit -o dist
```

Every mode except a project build also works without a manifest.

### Tree-shaking

| Flag | Effect |
| --- | --- |
| `--tree-shake` | Keep only definitions that exports and initializers can reach |
| `--no-tree-shake` | Keep everything, overriding the project |
| `--keep-var NS/VAR`, `--keep-ns NS` | Keep code that is only looked up by name (repeatable) |
| `--why-kept NS/VAR` | Print why a definition was kept, as JSON (repeatable) |
| `--link-report` | Print the size and origin of everything kept, as JSON |

The last three rows turn tree-shaking on. The reports go to standard error and cannot
be combined with `--no-tree-shake`. Tree-shaking does not need Binaryen. See [Ship Less Code](projects.md#ship-less-code).

### Projects and Dependencies

```sh
suss new TEMPLATE GROUP/NAME                     # app, lib, portable, component or browser
suss deps list | check                           # Inspect or validate dependencies
suss deps outdated                               # Compare Git libraries with their default branch
suss --allow-build deps prep                     # Run the build steps libraries declare
suss deps why LIB                                # Show what requires a library
suss deps find NS                                # Show which library provides a namespace
suss deps lock | update | verify                 # Manage suss.lock.edn
suss basis [-n NS] [--format edn|json]           # Print the resolved project
suss compatibility -n NS [--test]                # Check whether a library runs on Suss
suss config migrate [--dry-run]                  # Convert deps.sus to deps.edn
suss config import FILE [--world NAME]           # Preview settings from another tool
```

### Tests

```sh
suss -A:test test [-n NS] [--var NS/NAME] [--include KEY] [--exclude KEY]
                  [--seed N] [--junit FILE] [--watch]
```

### Editing

```sh
suss watch --build NAME [--repl]                 # Rebuild on save
suss dev --build NAME [--port N]                 # Serve a browser build locally
suss nrepl [--port N] [--build NAME]             # Start an nREPL server on 127.0.0.1
suss lint --tool clj-kondo|clojure-lsp|cljfmt FILE
```

### WIT and Component Dependencies

```sh
suss wit inspect PATH [--world WORLD]            # Show a world's functions and types
suss wit bind PATH [--world WORLD] [--namespace NS] [-o FILE]
suss wit complete --world NAME [PREFIX]          # List names for editor completion
suss compose UNLINKED.wasm --build NAME (--plan | -o OUTPUT.wasm)
suss run --build NAME UNLINKED.wasm --invoke FUNCTION
suss repl --build NAME                           # Call the providers live (macOS and Linux)
```

`suss compile --build NAME` already embeds the providers, so use plain `suss run` for
its output. `compose` and `run --build` take a component that is not linked yet: one
from another tool, or from a build of the same world without `:providers`.

See [Use Components in Other Languages](projects.md#use-components-in-other-languages).

### Running Components (`suss run`)

```sh
# Run a WASI CLI command component
suss run [--dir HOST::/GUEST] [--dir-rw HOST::/GUEST] [--env NAME] [--allow-loopback] app.wasm [-- args...]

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

Browser packages with imports or async exports are optimized one module at a time.
Add `--merge-sources` to combine the application's modules first.

### Project Validation, Diagnostics, Cache & Analysis

```sh
suss check [--build NAME | --world :NAME]        # Compile and validate without writing outputs
suss doctor                                      # Verify WASI 0.3.1 worlds & Binaryen availability
suss cache info                                  # Show build cache path and size
suss cache clean                                 # Clear the persistent build cache
suss analyze [--emit forms|hir] [--pretty] FILE  # Emit reader forms or HIR as canonical EDN
```

## Project Configuration (`deps.edn`)

A project's `deps.edn` declares source paths and one or more WIT worlds:

```clojure
{:paths ["src"]
 :suss/worlds
 {:engine
  {:namespace pricing
   :wit "api.wit"
   :wit-world "engine"
   :exports {"suss:flagship/pricing#quote-order" pricing/quote-order
             "suss:flagship/pricing#quote-order-async" pricing/quote-order-async}
   :output "pricing.wasm"}}}
```

| Key | Purpose |
| --- | --- |
| `:paths`, `:deps`, `:aliases`, `:mvn/repos` | As in the Clojure CLI |
| `:suss/worlds` | Interfaces to compile |
| `:suss/builds` | Named outputs with their own target, optimization, tree-shaking and providers |
| `:suss/build` | The default build, often set in an alias |
| `:suss/wit`, `:suss/components` | WIT packages and components from files, Git or an OCI registry |
| `:suss/optimize`, `:suss/build-dir` | Project defaults for Binaryen and the build cache |

[Projects & Dependencies](projects.md) has worked examples. The older `deps.sus`
manifest uses `:src-paths` and unqualified keys, and still builds.

For a world that imports only WASI 0.3.1 interfaces, add `:imports :wasi`
to the world configuration. Suss derives bindings such as `client/send`,
`fields/make` and `response/new` from WIT. Host permissions still apply.
For custom names or other packages, use an explicit map such as
`:imports {"increment" host/increment}`.

Set `:suss/optimize` for the project, or `:optimize` inside a world or build. A world inherits
the project setting unless it supplies its own. Use `true` or `:release`
for O3, an explicit level (`:O2`, `:O3`, `:Os`), or a map such as
`{:level :O2 :closed-world true}`. Use `false` or `:none` to opt out.
Explicit CLI settings take precedence for the selected worlds, including
`suss compile --no-optimize`.
