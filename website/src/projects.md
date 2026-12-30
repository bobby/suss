# Projects & Dependencies

Suss reads the same `deps.edn` as the Clojure CLI. It resolves local, Git and
Maven libraries itself, so a project needs no JVM. Suss settings use `:suss/…`
keys, which other Clojure tools ignore.

## Create a Project

```sh
suss new app demo/hello
cd hello
suss -M:run
# => 42
suss -A:test test
```

`suss new` offers five templates.

| Template | What you get |
| --- | --- |
| `app` | A program with `-main` |
| `lib` | A source library |
| `portable` | A library tested on Suss, the JVM and ClojureScript |
| `component` | A WIT world compiled to a WebAssembly component |
| `browser` | A WIT world compiled to an ES module, with an HTML page |

Each one has a shared `.cljc` source file and a `clojure.test` suite.

## Aliases and Tests

Aliases work as they do in the Clojure CLI. Select them with `-A`, run
`:main-opts` with `-M`, call a function with `-X`, or run a tool with `-T`.
Use `-Srepro` to ignore user configuration, which Suss reads from
`~/.suss/deps.edn`. Add `--clojure-user` to include `~/.clojure/deps.edn`.
Tools installed by name with the Clojure CLI are not available.

```sh
suss -A:test test --watch                    # Rerun affected tests after an edit
suss -A:test test -n demo.hello-test         # One namespace
suss -A:test test --junit report.xml         # Write a report for CI
```

## Add Libraries

```clojure
{:paths ["src"]
 :deps {com.stuartsierra/dependency {:mvn/version "1.0.0"}
        example/shared {:local/root "../shared"}
        io.github.example/tools {:git/url "https://github.com/example/tools.git"
                                 :git/sha "0123456789abcdef0123456789abcdef01234567"}}}
```

Replace the example local and Git libraries with your own. Then fetch and lock
the graph, and build without network access.

```sh
suss -Srepro -P                              # Download dependencies
suss -Srepro deps lock                       # Write suss.lock.edn
suss -Srepro -Stree                          # Show the graph
suss -Srepro --offline --locked compile      # Build from the verified copies
```

A lockfile records the selected aliases. To use `--locked` with `-A:test`, create
the lock with `-A:test` too.

**Suss code can only require portable source.** Other dependencies still
resolve, so the project can share its `deps.edn` with the JVM. `suss deps list`
marks those without portable source. Suss reads `.cljc`, `.cljs` and `.sus`
files, picks `:suss` or `:default` reader branches, and never runs Java class
files. Many libraries only have `:clj` and `:cljs` branches, so check first:

```sh
suss compatibility -n com.stuartsierra.dependency
```

That library, from Clojars, runs unmodified. No unmodified library from Maven
Central has been verified yet ([#917](https://github.com/bobby/suss/issues/917)).

## Named Builds

A world describes a component's interface. A build selects a target and an
output for it, so one project can produce several artifacts.

```clojure
{:paths ["src"]
 :suss/worlds {:api {:namespace demo.answer :wit "api.wit" :wit-world "api"
                     :exports {"answer" demo.answer/answer}}}
 :suss/builds {:native {:world :api :target :wasi :output "target/app.wasm"}
               :web {:world :api :target :browser :output "dist"}}}
```

```sh
suss check --build native                    # Validate without writing files
suss compile --build native
suss compile                                 # Every named build
```

Use `--build` in a project with named builds. Set `:suss/build` in the project or an alias to choose a default. For a
browser build, continue with [Browser Packages](browser.md).

## Ship Less Code

By default a component includes all of Clojure's core. `--tree-shake` keeps only the
definitions your exports and initializers can reach.

```sh
suss compile --build native --tree-shake
suss compile --build native --tree-shake --why-kept demo.answer/answer
```

The `component` template shrinks from 5.1 MB to 2.3 MB. Tree-shaking is opt-in for
components. Asking `--why-kept` also turns it on. Set `:tree-shake true` on a build to make it permanent. Use
`:keep-vars` and `:keep-namespaces` for code that is only looked up by name at
run time. It works without Binaryen.
Add `--optimize` to use both, except in components with WIT imports, resources or `-main`.

## Use Components in Other Languages

An application can import functions from any WebAssembly component, whatever
language it was written in. The WIT file is the contract. Suppose `api.wit`
contains:

```wit
package demo:app;

world app {
  import answer: func() -> u32;
  export run: func() -> u32;
}
```

Name a namespace for the generated bindings and the component that provides
each import.

```clojure
{:paths ["src"]
 :suss/components {demo/answer {:local/root "../answer/target/app.wasm"}}
 :suss/builds
 {:app {:wit "api.wit" :bindings demo.host :namespace demo.app
        :exports {"run" demo.app/run}
        :providers {"answer" {:component demo/answer}}
        :output "target/app.wasm"}}}
```

```clojure
(ns demo.app
  (:require [demo.host :as host]))

(defn run [] (inc (host/answer)))
```

`suss compile` type-checks the connection and embeds the provider, so
`target/app.wasm` runs alone. Components and WIT packages can also come from a
pinned Git commit or an OCI registry. In the REPL, `suss repl --build app` calls
the same provider live. See the
[C and Rust example](https://github.com/bobby/suss/tree/main/examples/interchange).

Native builds with **async** imports or exports
[cannot use `:providers`, `:host-imports` or `:required-imports`](https://github.com/bobby/suss/issues/921).

## Edit with a Live Session

```sh
suss repl                                    # Project namespaces on the path
suss watch --build native --repl             # Rebuild on save
suss nrepl                                   # Connect an editor
```

`suss watch` updates the output file. In its REPL, require the namespace first, then
reload it to see an edit: `(require 'demo.answer :reload)`.

`suss nrepl` listens on the local machine only and writes `.nrepl-port`.
Anyone who can reach that port can run code, so do not forward it. It has been
tested with CIDER, Conjure and Calva. Features that need `cider-nrepl`, such as the
debugger, are unavailable. See
[client support](https://github.com/bobby/suss/blob/main/docs/runtime/compiled-repl.md#local-nrepl).

## If a Build Runs Out of Fuel

Compilation has a computation limit, so that a macro cannot run forever. The
default is one billion units for each input, which is enough for a file with
hundreds of functions. If a very large file reaches it, raise it for that command:

```sh
suss compile --build native --compile-fuel 10000000000
```

## Move from `deps.sus`

Projects with the older `deps.sus` manifest still build. When both files exist,
`deps.edn` wins.

```sh
suss config migrate --dry-run                # Preview
suss config migrate                          # Write deps.edn, keep deps.sus
```

`suss config import FILE` previews settings from `shadow-cljs.edn`, `build.edn`,
`bb.edn` or `project.clj`.

The [project reference](https://github.com/bobby/suss/blob/main/docs/runtime/compiled-aot-projects.md)
covers every setting, including build tasks, private repositories and composition plans.
